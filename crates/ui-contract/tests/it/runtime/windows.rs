//! `runtime::windows`: the input hook per viewport, window info per viewport, the press release after an OS resize
//! (H4), the raise of a modal's window and the keyboard it takes from a window it blocks, the mount of a full-window
//! container (in a window of its own, or in a full-screen or Wayland-maximized main window), the size of a
//! content-sized window, the app id of child windows, a palette's level under a modal and its visibility while the main
//! window is minimized, injected keys across a focus loss, non-finite injected points, a repeated injected press, the
//! window that has the keys, a wheel with no known pointer, the wheel over a container's body in a window of its own,
//! what a layer in a popup window keeps while it is open, that the wheel scrolls it, that it closes after its timeout,
//! the placement of a minimized window, the placement in zoom-1 points through changes of zoom and starts and without a
//! position, the root frame decided again, a held close, `act`, a hosted window's Control-click and window-input
//! policy, the shown windows under a desktop point, and a menu of the main window shown above a palette, with its
//! input.

use craft_behavior::placement::Placement;
use craft_behavior::{Cursor, CursorIcon, PartKey, PointerButton, ScrollPos, Sense};
use craft_host::target::{Backend, Caps, Os, ShellInfo, WindowChrome, WindowInfo, WindowKind};
use craft_keymap::{Key, Mods};
use craft_ui::contract::overlay::{Dismiss, Outside};
use craft_ui::contract::{
    Bind, BindMut, Common, Component, Container, ContainerProps, Cx, MemoView, Mount, Overlay, Props as _, Role, Scroll, Show as _,
    ShowContainer as _, Sizing, THUMB,
};
use craft_ui::runtime::InstallSpec;
use craft_ui::runtime::env::{Direction, RootEnv, Scale, with_env};
use craft_ui::runtime::focus::FocusPolicy;
use craft_ui::runtime::overlay::CloseReason;
use craft_ui::runtime::windows::{WindowAction, WindowHost, WindowLevel, WindowSpec};
use craft_ui::style::StyleCx;
use craft_ui::testing::input::key_press;
use craft_ui::testing::pointer::{moved, part_rect_of_node, press, release, trackpad, wheel};
use craft_ui::testing::style::os_activation_count;
use craft_ui::testing::windows::{FakeSystem, NoWindows, corrected_window_order, own_windows_on_x11, set_native_window};
use craft_ui::testing::{Fixture, Frames, MemoRun, forget_measurements, last_frame_memo_runs, trial};
use craft_ui_test_kit::body::Slab;
use craft_ui_test_kit::contract::{PlainStyle, Probe, Seen};
use craft_ui_test_kit::windows::{FilesOver, Out, Windows};
use craft_window::policy::{Decision, Desktop, DesktopKind, Frame, MacInset, Runtime, TitleBarPref};
use craft_window::restore::Store;
use egui::{Event, Pos2, Rect, Response, UserAttentionType, Vec2, ViewportBuilder, ViewportCommand, ViewportEvent, ViewportId, ViewportInfo};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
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

impl Container for Modal {
    fn header(&mut self, ui: &mut egui::Ui, _: &mut craft_ui::contract::BodyCx<'_>) {
        ui.label("Title");
    }
}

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

#[trial]
fn a_resize_repair_release_leaves_the_next_physical_origin_queued() {
    use craft_behavior::PointerKind;
    use craft_ui::runtime::pen::PenSource;
    use craft_ui::runtime::pointer::with_pass_pointer;

    let os = Os::Windows;
    let shell = ShellInfo::default().os(os).caps(Caps::native(os)).window(WindowInfo::new(WindowKind::Main).chrome(WindowChrome::Integrated));
    let source = PenSource::default();
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(NoWindows)).pen(source.clone()));
    let sized = |width: f32| ViewportInfo { inner_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 600.0))), ..ViewportInfo::default() };
    let at = Pos2::new(20.0, 20.0);
    windows.root_info(sized(800.0));
    windows.frame(vec![moved(at)], vec![], |_| {});
    windows.frame(vec![press(at)], vec![], |_| {});

    source.set_with_verified_kind(None, Some(PointerKind::Mouse));
    windows.root_info(sized(812.0));
    windows.frame(vec![], vec![], |ui| {
        assert!(!ui.ctx().input(|input| input.pointer.any_down()));
        with_pass_pointer(ui.ctx(), |pass| assert_eq!(pass.frame.as_ref().unwrap().verified_kind, None));
    });
    windows.frame(vec![moved(Pos2::new(30.0, 20.0))], vec![], |ui| {
        with_pass_pointer(ui.ctx(), |pass| assert_eq!(pass.frame.as_ref().unwrap().verified_kind, Some(PointerKind::Mouse)));
    });
}

/// A synthesized resize release retires the lifted contact it reads without asserting a device.
#[trial]
fn a_resize_repair_retires_lifted_pen_pressure_before_the_next_mouse_move() {
    use craft_behavior::{PointerKind, PointerSample};
    use craft_ui::runtime::pen::PenSource;
    use craft_ui::runtime::pointer::with_pass_pointer;

    let os = Os::Windows;
    let shell = ShellInfo::default().os(os).caps(Caps::native(os)).window(WindowInfo::new(WindowKind::Main).chrome(WindowChrome::Integrated));
    let source = PenSource::default();
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(NoWindows)).pen(source.clone()));
    let sized = |width: f32| ViewportInfo { inner_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 600.0))), ..ViewportInfo::default() };
    let at = Pos2::new(20.0, 20.0);
    windows.root_info(sized(800.0));
    windows.frame(vec![moved(at)], vec![], |_| {});
    windows.frame(vec![press(at)], vec![], |_| {});
    source.set(Some(PointerSample::new(0.7)));
    source.set(None);
    windows.root_info(sized(812.0));
    windows.frame(vec![], vec![], |ui| {
        assert!(!ui.ctx().input(|input| input.pointer.any_down()));
        with_pass_pointer(ui.ctx(), |pass| {
            let frame = pass.frame.as_ref().unwrap();
            assert_eq!(frame.verified_kind, None);
            assert_eq!(frame.sample.map(|sample| sample.pressure), Some(0.7));
        });
    });
    windows.frame(vec![moved(Pos2::new(30.0, 20.0))], vec![], |ui| {
        with_pass_pointer(ui.ctx(), |pass| {
            let frame = pass.frame.as_ref().unwrap();
            assert_eq!(frame.kind, PointerKind::Mouse);
            assert_eq!(frame.sample, None, "the repair retired the lifted contact");
            assert_eq!(frame.verified_kind, None, "absence of a sample is not proof of Mouse");
        });
    });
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

/// What turns the view under the pointer: a wheel, a pinch, a rotation, and a touchpad's pinch as it comes on Windows
/// and Linux, a part of a wheel line with Ctrl held.
fn turns() -> [Event; 4] {
    let touchpad = Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: Vec2::new(0.0, 0.4),
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers { ctrl: true, command: true, ..egui::Modifiers::NONE },
        source: egui::MouseWheelSource::Wheel,
    };
    [wheel(-30.0), Event::Zoom(1.2), Event::Rotate(0.2), touchpad]
}

/// #1518: after the user switches back to a window, the platform sends no pointer move until the mouse moves, so the
/// first wheel turn found no pointer and scrolled nothing. The pass that receives the wheel, a pinch or a rotation gets a
/// move to the system pointer, mapped into the window, before it; a rerun pass of that frame gets neither again, and the
/// next turn, with the pointer known, gets no move.
#[trial]
fn a_wheel_after_the_window_regains_focus_lands_under_the_system_pointer() {
    for turn in turns() {
        let system = Arc::new(FakeSystem::new());
        let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
        let window_at = Pos2::new(100.0, 50.0);
        windows.root_info(ViewportInfo { inner_rect: Some(Rect::from_min_size(window_at, Vec2::new(800.0, 600.0))), ..ViewportInfo::default() });
        // Each pass: the pointer moves its input carries, and whether it carries the turn.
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
                    (moves, input.events.iter().any(|event| matches!(event, Event::MouseWheel { .. } | Event::Zoom(_) | Event::Rotate(_))))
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

        frame(vec![turn.clone()], true);
        {
            let passes = passes.borrow();
            assert_eq!(passes.len(), 2, "{turn:?}: its frame reruns");
            assert_eq!(passes[0], (vec![under], true), "{turn:?}: its pass moves the pointer to the system pointer first");
            assert_eq!(passes[1], (Vec::new(), false), "{turn:?}: the rerun pass carries neither the move nor the turn again");
        }
        frame(vec![turn.clone()], false);
        assert_eq!(passes.borrow()[0], (Vec::new(), true), "{turn:?}: with the pointer known, the next one gets no move");
    }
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

/// A root window that lies over the desktop is placed by the app: its size over the screen is not saved as the window's
/// placement, no action moves or resizes it, and no room is kept for frame buttons. As a window again, it answers
/// those actions and records where it is.
#[trial]
fn a_root_over_the_desktop_keeps_its_window_placement_and_refuses_to_move() {
    let store = Arc::new(Mutex::new(Store::in_memory()));
    let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
    let decision = Decision { frame: Frame::Inset(MacInset::default()), overridden: None, desktop };
    let shell = ShellInfo::default().os(Os::Mac).caps(Caps::native(Os::Mac));
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())).frame(decision).placement(store.clone()));
    let at = |min: Pos2, size: Vec2| ViewportInfo {
        inner_rect: Some(Rect::from_min_size(min, size)),
        outer_rect: Some(Rect::from_min_size(min, size)),
        native_pixels_per_point: Some(1.0),
        ..ViewportInfo::default()
    };
    let saved = || main_entry(&store).map(|placement| (placement.normal.size, placement.normal.pos));
    let placing = [
        WindowAction::StartMove,
        WindowAction::StartResize(craft_ui::runtime::windows::ResizeEdge::Right),
        WindowAction::ToggleMaximize,
        WindowAction::SetMaximized(true),
        WindowAction::ToggleFullscreen,
        WindowAction::SetFullscreen(true),
        WindowAction::SetOuterPosition(Pos2::new(5.0, 5.0)),
        WindowAction::SetInnerSize(Vec2::new(300.0, 200.0)),
        WindowAction::SetMinInnerSize(Vec2::new(2000.0, 1200.0)),
    ];
    // What a frame saw: whether the root lies over the desktop, whether room is kept for the frame buttons, and which
    // of the actions went out.
    let frame = |ask: &[WindowAction]| {
        let seen = Cell::new((false, false));
        let sent = RefCell::new(Vec::new());
        windows.frame(vec![], vec![], |ui| {
            let host = WindowHost::of(ui.ctx());
            seen.set((host.over_desktop(), host.lights_room().is_some()));
            for action in ask {
                if host.act(ViewportId::ROOT, action.clone()) {
                    sent.borrow_mut().push(action.clone());
                }
            }
        });
        (seen.get(), sent.into_inner())
    };
    windows.root_info(at(Pos2::new(120.0, 80.0), Vec2::new(900.0, 700.0)));
    frame(&[]);
    assert_eq!(frame(&[]).0, (false, true), "a window keeps the room of its frame buttons");
    assert_eq!(saved(), Some(([900.0, 700.0], [120.0, 80.0])), "the window's placement is kept");

    WindowHost::of(&windows.ctx).set_root_over_desktop(true);
    windows.root_info(at(Pos2::new(0.0, 25.0), Vec2::new(1920.0, 1055.0)));
    frame(&[]);
    let (seen, sent) = frame(&placing);
    assert_eq!(seen, (true, false), "over the desktop, no room is kept for frame buttons");
    assert!(sent.is_empty(), "nothing moves or resizes it: {sent:?}");
    assert_eq!(saved(), Some(([900.0, 700.0], [120.0, 80.0])), "the placement stays the window's");

    // Minimized, the window reports no place, also in the passes around the switch back.
    windows.root_info(ViewportInfo { minimized: Some(true), native_pixels_per_point: Some(1.0), ..ViewportInfo::default() });
    frame(&[]);
    WindowHost::of(&windows.ctx).set_root_over_desktop(false);
    frame(&[]);
    windows.root_info(at(Pos2::new(0.0, 25.0), Vec2::new(1920.0, 1055.0)));
    frame(&[]);
    assert_eq!(saved(), Some(([900.0, 700.0], [120.0, 80.0])), "the OS has not reported the window's own place yet");
    windows.root_info(at(Pos2::new(200.0, 100.0), Vec2::new(1000.0, 720.0)));
    frame(&[]);
    assert_eq!(saved(), Some(([1000.0, 720.0], [200.0, 100.0])), "a window again, it records its placement");
    let (seen, sent) = frame(&placing[..1]);
    assert_eq!(seen, (false, true), "the frame buttons have their room again");
    assert_eq!(sent.len(), 1, "a window again, it can be moved");
}

/// A root that went from full screen to over the desktop is saved as a window, and its size over the screen is never
/// the normal size a restart from full screen gets.
#[trial]
fn a_root_that_left_full_screen_for_the_desktop_restarts_as_a_window() {
    let store = Arc::new(Mutex::new(Store::in_memory()));
    let shell = ShellInfo::default().os(Os::Mac).caps(Caps::native(Os::Mac));
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())).placement(store.clone()));
    let host = WindowHost::of(&windows.ctx);
    let frame = || windows.frame(vec![], vec![], |_| {});
    let window = Rect::from_min_size(Pos2::new(120.0, 80.0), Vec2::new(900.0, 700.0));
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1920.0, 1080.0));
    let work = Rect::from_min_size(Pos2::new(0.0, 25.0), Vec2::new(1920.0, 1055.0));
    let saved_full = || main_entry(&store).expect("the window's placement is saved").fullscreen;
    let enter = || {
        windows.frame(vec![], vec![], |_| assert!(host.act(ViewportId::ROOT, WindowAction::SetFullscreen(true))));
        windows.root_info(reported_root(screen, false, true));
        frame();
    };
    windows.root_info(reported_root(window, false, false));
    frame();
    enter();
    assert!(saved_full(), "the window is in full screen");
    windows.ctx.on_exit();
    let normal = host.standard_for_graceful_restart().and_then(|standard| standard.placement).expect("the window's normal size");

    windows.root_info(reported_root(window, false, false));
    host.set_root_over_desktop(true);
    frame();
    windows.root_info(reported_root(work, false, false));
    frame();
    assert!(!saved_full(), "it left full screen");
    assert!(host.standard_for_graceful_restart().is_none(), "nothing is left of the full screen");

    // Full screen is asked for before the OS reports the window's own place.
    host.set_root_over_desktop(false);
    enter();
    let standard = host.standard_for_graceful_restart().and_then(|standard| standard.placement).expect("the window's normal size");
    assert_eq!((standard.normal.size, standard.normal.pos), (normal.normal.size, normal.normal.pos));
    assert!(saved_full(), "the same full screen is recorded again");
}

/// A root that lay over the whole display reports the same rect in full screen. The full screen is recorded, the
/// placement stays the window's, and the place it had over the desktop is not recorded when it leaves full screen.
#[trial]
fn full_screen_where_the_root_lay_over_the_desktop_is_recorded() {
    let store = Arc::new(Mutex::new(Store::in_memory()));
    let shell = ShellInfo::default().os(Os::Mac).caps(Caps::native(Os::Mac));
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())).placement(store.clone()));
    let host = WindowHost::of(&windows.ctx);
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1920.0, 1080.0));
    let at = |rect: Rect, fullscreen: bool| {
        windows.root_info(reported_root(rect, false, fullscreen));
        windows.frame(vec![], vec![], |_| {});
        let saved = main_entry(&store).expect("the window's placement is saved");
        (saved.fullscreen, saved.normal.size, saved.normal.pos)
    };
    let window = Rect::from_min_size(Pos2::new(120.0, 80.0), Vec2::new(900.0, 700.0));
    assert_eq!(at(window, false), (false, [900.0, 700.0], [120.0, 80.0]));
    host.set_root_over_desktop(true);
    at(screen, false);
    host.set_root_over_desktop(false);
    windows.frame(vec![], vec![], |_| assert!(host.act(ViewportId::ROOT, WindowAction::SetFullscreen(true))));
    assert_eq!(at(screen, true), (true, [900.0, 700.0], [120.0, 80.0]), "in full screen");
    assert_eq!(at(screen, false), (false, [900.0, 700.0], [120.0, 80.0]), "back where it lay over the desktop");
    let moved = Rect::from_min_size(Pos2::new(200.0, 100.0), Vec2::new(1000.0, 720.0));
    assert_eq!(at(moved, false), (false, [1000.0, 720.0], [200.0, 100.0]), "at a place of its own again");
}

/// The app turns the layer off in the pass that first reports a new place over the desktop. That place is not recorded
/// as the window's.
#[trial]
fn a_new_place_over_the_desktop_is_not_recorded_when_the_layer_ends_in_its_pass() {
    let store = Arc::new(Mutex::new(Store::in_memory()));
    let shell = ShellInfo::default().os(Os::Mac).caps(Caps::native(Os::Mac));
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())).placement(store.clone()));
    let host = WindowHost::of(&windows.ctx);
    let at = |rect: Rect, over: bool| {
        windows.root_info(reported_root(rect, false, false));
        windows.frame(vec![], vec![], |_| host.set_root_over_desktop(over));
        main_entry(&store).map(|saved| (saved.normal.size, saved.normal.pos))
    };
    let own = Some(([900.0, 700.0], [120.0, 80.0]));
    let window = Rect::from_min_size(Pos2::new(120.0, 80.0), Vec2::new(900.0, 700.0));
    assert_eq!(at(window, false), own);
    at(Rect::from_min_size(Pos2::new(0.0, 25.0), Vec2::new(1920.0, 1055.0)), true);
    let other = Rect::from_min_size(Pos2::new(1920.0, 25.0), Vec2::new(2560.0, 1415.0));
    assert_eq!(at(other, false), own, "the pass that turns it off");
    assert_eq!(at(other, false), own, "the OS has not reported the window's own place yet");
    let moved = Rect::from_min_size(Pos2::new(200.0, 100.0), Vec2::new(1000.0, 720.0));
    let moved_saved = Some(([1000.0, 720.0], [200.0, 100.0]));
    assert_eq!(at(moved, false), moved_saved, "a window again, it records its placement");
    // The app can also turn it off in the pass that reports the window back at its own place.
    at(other, true);
    assert_eq!(at(moved, false), moved_saved, "back at its own place");
    assert_eq!(at(window, false), own, "moved from there, it records its placement");
}

/// A root that starts over the desktop has no placement as a window to keep, so the pass that turns the layer off records
/// where it is.
#[trial]
fn a_root_that_starts_over_the_desktop_records_its_first_place_as_a_window() {
    let store = Arc::new(Mutex::new(Store::in_memory()));
    let shell = ShellInfo::default().os(Os::Mac).caps(Caps::native(Os::Mac));
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())).placement(store.clone()));
    let host = WindowHost::of(&windows.ctx);
    let at = |rect: Rect, over: bool| {
        windows.root_info(reported_root(rect, false, false));
        windows.frame(vec![], vec![], |_| host.set_root_over_desktop(over));
        main_entry(&store).map(|saved| (saved.normal.size, saved.normal.pos))
    };
    assert_eq!(at(Rect::from_min_size(Pos2::new(0.0, 25.0), Vec2::new(1920.0, 1055.0)), true), None, "over the desktop");
    let window = Rect::from_min_size(Pos2::new(120.0, 80.0), Vec2::new(900.0, 700.0));
    assert_eq!(at(window, false), Some(([900.0, 700.0], [120.0, 80.0])), "a window from this pass on");
}

/// The app turns the layer off in the pass that first reports the root in full screen. The place the root had over the
/// desktop is still not recorded when it returns there from full screen.
#[trial]
fn full_screen_as_the_layer_ends_does_not_record_where_the_root_lay_over_the_desktop() {
    let store = Arc::new(Mutex::new(Store::in_memory()));
    let shell = ShellInfo::default().os(Os::Mac).caps(Caps::native(Os::Mac));
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())).placement(store.clone()));
    let host = WindowHost::of(&windows.ctx);
    let at = |rect: Rect, fullscreen: bool, over: bool| {
        windows.root_info(reported_root(rect, false, fullscreen));
        windows.frame(vec![], vec![], |_| host.set_root_over_desktop(over));
        let saved = main_entry(&store).expect("the window's placement is saved");
        (saved.fullscreen, saved.normal.size, saved.normal.pos)
    };
    let window = Rect::from_min_size(Pos2::new(120.0, 80.0), Vec2::new(900.0, 700.0));
    let work = Rect::from_min_size(Pos2::new(0.0, 25.0), Vec2::new(1920.0, 1055.0));
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1920.0, 1080.0));
    assert_eq!(at(window, false, false), (false, [900.0, 700.0], [120.0, 80.0]));
    at(work, false, true);
    assert_eq!(at(screen, true, false), (true, [900.0, 700.0], [120.0, 80.0]), "in full screen");
    assert_eq!(at(work, false, false), (false, [900.0, 700.0], [120.0, 80.0]), "back where it lay over the desktop");
}

/// The same place on the desktop is another rect in egui points after a change of the interface zoom: the size a root
/// had over the desktop is still not recorded as the window's.
#[trial]
fn a_change_of_zoom_does_not_record_where_the_root_lay_over_the_desktop() {
    let store = Arc::new(Mutex::new(Store::in_memory()));
    let shell = ShellInfo::default().os(Os::Mac).caps(Caps::native(Os::Mac));
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())).placement(store.clone()));
    let host = WindowHost::of(&windows.ctx);
    // Shows a frame that sets `zoom`, with the window at `rect` in points at zoom 1, reported at the zoom before.
    let measured_at = Cell::new(1.0);
    let at = |rect: Rect, zoom: f32| {
        windows.root_env(RootEnv::default().scale(Scale::new(zoom)));
        windows.root_info(reported_root(rect / measured_at.replace(zoom), false, false));
        windows.frame(vec![], vec![], |_| {});
        main_entry(&store).map(|saved| (saved.normal.size, saved.normal.pos))
    };
    let window = Rect::from_min_size(Pos2::new(120.0, 80.0), Vec2::new(900.0, 700.0));
    let work = Rect::from_min_size(Pos2::new(0.0, 25.0), Vec2::new(1920.0, 1055.0));
    let own = Some(([900.0, 700.0], [120.0, 80.0]));
    at(window, 1.0);
    assert_eq!(at(window, 1.0), own);
    host.set_root_over_desktop(true);
    at(work, 1.0);
    at(work, 1.5);
    host.set_root_over_desktop(false);
    assert_eq!(at(work, 1.5), own, "the OS has not reported the window's own place yet");
    assert_eq!(at(work, 1.5), own, "at the new zoom it is still where it lay over the desktop");
}

/// A palette can send the root to full screen in its own pass. The place the root had over the desktop is not the
/// window a restart from that full screen gets.
#[trial]
fn full_screen_sent_from_a_palette_keeps_the_roots_own_window() {
    let shell = ShellInfo::default().os(Os::Mac).caps(Caps::native(Os::Mac));
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
    let host = WindowHost::of(&windows.ctx);
    let palette = Rect::from_min_size(Pos2::new(200.0, 100.0), Vec2::new(300.0, 200.0));
    windows.child_info(reported_root(palette, false, false));
    let frame = |send: bool| {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| {
                ui.allocate_exact_size(palette.size(), egui::Sense::hover());
                if send && ui.ctx().viewport_id() != ViewportId::ROOT {
                    assert!(host.act(ViewportId::ROOT, WindowAction::SetFullscreen(true)));
                }
            });
        });
    };
    windows.root_info(reported_root(Rect::from_min_size(Pos2::new(120.0, 80.0), Vec2::new(900.0, 700.0)), false, false));
    frame(false);
    host.set_root_over_desktop(true);
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1920.0, 1080.0));
    windows.root_info(reported_root(screen, false, false));
    frame(false);
    host.set_root_over_desktop(false);
    frame(true);
    windows.root_info(reported_root(screen, false, true));
    frame(false);
    windows.ctx.on_exit();
    let standard = host.standard_for_graceful_restart().and_then(|standard| standard.placement).expect("the window's normal size");
    assert_eq!((standard.normal.size, standard.normal.pos), ([900.0, 700.0], [120.0, 80.0]));
}

/// Only a native root on macOS goes over the desktop. A browser on a Mac reports the same OS, and has no OS window.
#[trial]
fn only_a_native_mac_root_goes_over_the_desktop() {
    let native = |os: Os| ShellInfo::default().os(os).runtime(Runtime::Native).caps(Caps::native(os));
    let web = ShellInfo::default().os(Os::Mac).runtime(Runtime::Web).caps(Caps::web());
    let shells = [("mac", native(Os::Mac), true), ("web", web, false), ("windows", native(Os::Windows), false), ("linux", native(Os::Linux), false)];
    for (name, shell, goes) in shells {
        let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
        let host = WindowHost::of(&windows.ctx);
        for over in [true, false] {
            host.set_root_over_desktop(over);
            let seen = Cell::new(false);
            windows.frame(vec![], vec![], |_| seen.set(host.over_desktop()));
            assert_eq!(seen.get(), over && goes, "{name}, asked for {over}");
        }
    }
}

/// Over the desktop the root is see-through: a point over another window is that window's even while the root has the
/// focus, and a modal in the root dims nothing.
#[trial]
fn a_root_over_the_desktop_gives_way_to_other_windows_and_its_modal_dims_nothing() {
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Mac), Arc::new(FakeSystem::new())));
    let main = Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 800.0));
    let placed = Rect::from_min_size(Pos2::new(200.0, 100.0), Vec2::new(300.0, 200.0));
    windows.root_info(ViewportInfo { inner_rect: Some(main), outer_rect: Some(main), focused: Some(true), ..ViewportInfo::default() });
    let room = Cell::new(Rect::NOTHING);
    let frame = |modal: bool| {
        windows.frame(vec![], vec![], |ui| {
            room.set(ui.ctx().content_rect());
            if modal {
                let props = ContainerProps::new().mount(Mount::Layer(Overlay::dialog()));
                Modal { common: Common::new(), props }.id_salt("modal").show(ui, |_, _| {});
            } else {
                // A tool window would lie above the focused root by its level.
                Palette::new("document", Some(WindowSpec::document())).show(ui, |ui, _| {
                    ui.allocate_exact_size(placed.size(), egui::Sense::hover());
                });
            }
        })
    };
    frame(false);
    windows.child_info(ViewportInfo { inner_rect: Some(placed), outer_rect: Some(placed), focused: Some(false), ..ViewportInfo::default() });
    let host = WindowHost::of(&windows.ctx);
    let under = || {
        frame(false);
        frame(false);
        host.viewport_at(placed.center())
    };
    // Whether a fill covers the whole root while its modal shows.
    let dims = || {
        for _ in 0..3 {
            frame(true);
        }
        let out = frame(true);
        let root = out.shapes.iter().filter(|(viewport, _)| *viewport == ViewportId::ROOT).flat_map(|(_, shapes)| shapes);
        let mut covering =
            root.filter(|shape| matches!(shape, egui::Shape::Rect(part) if part.fill.a() > 0 && part.rect.expand(1.0).contains_rect(room.get())));
        covering.next().is_some()
    };
    assert_eq!(under(), Some(ViewportId::ROOT), "a focused window is the one under its points");
    assert!(dims(), "a window's modal dims it");
    host.set_root_over_desktop(true);
    let found = under();
    assert!(found.is_some() && found != Some(ViewportId::ROOT), "the other window shows through the root: {found:?}");
    assert!(!dims(), "over the desktop nothing is dimmed");
}

/// A memoized view that shows a modal runs when the root goes over the desktop or comes back, also where the window's
/// frame was native all along, so the dimming it replays is never the one of before.
#[trial]
fn a_memoized_modal_follows_the_root_over_the_desktop_and_back() {
    fn view(_: &mut (), ui: &mut egui::Ui) {
        let props = ContainerProps::new().mount(Mount::Layer(Overlay::dialog()));
        Modal { common: Common::new(), props }.id_salt("modal").show(ui, |_, _| {});
    }
    for chrome in [WindowChrome::Native, WindowChrome::Integrated] {
        let window = WindowInfo::new(WindowKind::Main).chrome(chrome);
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Mac).window(window), Arc::new(NoWindows)));
        // Whether a fill covers the whole root, and whether the view replayed in the frame.
        let settled = || {
            let room = Cell::new(Rect::NOTHING);
            let frame = || {
                windows.frame(vec![], vec![], |ui| {
                    room.set(ui.ctx().content_rect());
                    MemoView::new("held", (), view).show(ui);
                })
            };
            for _ in 0..30 {
                frame();
            }
            let out = frame();
            let replayed = last_frame_memo_runs(&windows.ctx).iter().any(|(_, _, run)| *run == MemoRun::Replayed);
            let mut root = out.shapes.iter().filter(|(viewport, _)| *viewport == ViewportId::ROOT).flat_map(|(_, shapes)| shapes);
            let covers =
                root.any(|shape| matches!(shape, egui::Shape::Rect(part) if part.fill.a() > 0 && part.rect.expand(1.0).contains_rect(room.get())));
            (covers, replayed)
        };
        assert_eq!(settled(), (true, true), "{chrome:?}: a window's modal dims it");
        WindowHost::of(&windows.ctx).set_root_over_desktop(true);
        assert_eq!(settled(), (false, true), "{chrome:?}: over the desktop nothing is dimmed");
        WindowHost::of(&windows.ctx).set_root_over_desktop(false);
        assert_eq!(settled(), (true, true), "{chrome:?}: a window again, it is dimmed");
    }
}

/// A memoized view that reads only the window's frame runs when the root goes over the desktop, where the frame is
/// native, and when it comes back.
#[trial]
fn a_memoized_view_follows_the_frame_of_a_root_over_the_desktop() {
    fn view(_: &mut (), ui: &mut egui::Ui) {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(20.0), egui::Sense::hover());
        if WindowHost::of(ui.ctx()).frame() != Frame::Native {
            ui.painter().circle_filled(rect.center(), 5.0, egui::Color32::WHITE);
        }
    }
    let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
    let decision = Decision { frame: Frame::Inset(MacInset::default()), overridden: None, desktop };
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Mac), Arc::new(FakeSystem::new())).frame(decision));
    // Whether the view shows a frame of its own, and whether it replayed in the frame.
    let settled = || {
        let frame = || {
            windows.frame(vec![], vec![], |ui| {
                MemoView::new("held", (), view).show(ui);
            })
        };
        for _ in 0..30 {
            frame();
        }
        let out = frame();
        let replayed = last_frame_memo_runs(&windows.ctx).iter().any(|(_, _, run)| *run == MemoRun::Replayed);
        let framed = out.shapes.iter().flat_map(|(_, shapes)| shapes).any(|shape| matches!(shape, egui::Shape::Circle(_)));
        (framed, replayed)
    };
    assert_eq!(settled(), (true, true), "a window's frame");
    WindowHost::of(&windows.ctx).set_root_over_desktop(true);
    assert_eq!(settled(), (false, true), "over the desktop the frame is native");
    WindowHost::of(&windows.ctx).set_root_over_desktop(false);
    assert_eq!(settled(), (true, true), "a window again, its frame is back");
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

fn reported_root(rect: Rect, maximized: bool, fullscreen: bool) -> ViewportInfo {
    ViewportInfo {
        inner_rect: Some(rect),
        outer_rect: Some(rect),
        native_pixels_per_point: Some(2.0),
        maximized: Some(maximized),
        fullscreen: Some(fullscreen),
        ..ViewportInfo::default()
    }
}

fn windows_for_standard_restart() -> Windows {
    let shell = ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows));
    Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())))
}

#[trial]
fn graceful_restart_keeps_the_current_normal_rect_even_while_fullscreen_facts_lag() {
    let windows = windows_for_standard_restart();
    let host = WindowHost::of(&windows.ctx);
    windows.root_env(RootEnv::default().scale(Scale::new(1.25)));
    let first = Rect::from_min_size(Pos2::new(100.0, 80.0), Vec2::new(640.0, 480.0));
    windows.root_info(reported_root(first, false, false));
    windows.frame(vec![], vec![], |_| {});
    let moved = Rect::from_min_size(Pos2::new(120.0, 60.0), Vec2::new(800.0, 520.0));
    windows.root_info(reported_root(moved, false, false));

    let out = windows.frame(vec![], vec![], |_| {
        assert!((windows.ctx.zoom_factor() - 1.25).abs() < f32::EPSILON, "the action runs at the supplied interface zoom");
        let current = windows.ctx.input(|input| input.raw.viewports.get(&ViewportId::ROOT).map(|info| (info.inner_rect, info.outer_rect)));
        assert_eq!(current, Some((Some(moved), Some(moved))), "the action sees the moved and resized window in the current input");
        assert!(host.act(ViewportId::ROOT, WindowAction::SetFullscreen(true)));
    });
    assert!(out.commands.contains(&(ViewportId::ROOT, ViewportCommand::Fullscreen(true))));
    assert!(host.standard_for_graceful_restart().is_none(), "ordinary autosave has no restart placement");
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1536.0, 864.0));
    windows.root_info(reported_root(screen, false, false));
    windows.frame(vec![], vec![], |_| {});
    windows.root_info(reported_root(screen, false, true));
    windows.frame(vec![], vec![], |_| {});

    windows.ctx.on_exit();
    let standard = host.standard_for_graceful_restart().expect("the final save sees Standard geometry");
    assert!(!standard.maximized);
    let placement = standard.placement.expect("normal geometry");
    assert_eq!(placement.normal.size, [1000.0, 650.0]);
    assert_eq!(placement.position_px, Some([300, 150]));
    assert!((placement.scale - 2.0).abs() < f32::EPSILON);
    assert!((placement.zoom - 1.25).abs() < f32::EPSILON);
    assert!(!placement.maximized && !placement.fullscreen);
}

#[trial]
fn graceful_restart_keeps_the_unmaximized_rect_and_the_pre_fullscreen_maximize_intent() {
    let windows = windows_for_standard_restart();
    let host = WindowHost::of(&windows.ctx);
    let normal = Rect::from_min_size(Pos2::new(100.0, 60.0), Vec2::new(800.0, 510.0));
    windows.root_info(reported_root(normal, false, false));
    windows.frame(vec![], vec![], |_| {});
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1536.0, 864.0));
    windows.root_info(reported_root(screen, true, false));
    let out = windows.frame(vec![], vec![], |_| {
        assert!(host.act(ViewportId::ROOT, WindowAction::SetMaximized(false)));
        assert!(host.act(ViewportId::ROOT, WindowAction::SetFullscreen(true)));
    });
    let commands: Vec<_> = out
        .commands
        .iter()
        .filter(|(id, command)| *id == ViewportId::ROOT && matches!(command, ViewportCommand::Maximized(_) | ViewportCommand::Fullscreen(_)))
        .map(|(_, command)| command.clone())
        .collect();
    assert_eq!(commands, [ViewportCommand::Maximized(false), ViewportCommand::Fullscreen(true)]);

    windows.root_info(reported_root(screen, false, true));
    windows.frame(vec![], vec![], |_| {});
    windows.ctx.on_exit();
    let standard = host.standard_for_graceful_restart().expect("the maximized entry keeps its normal geometry");
    assert!(standard.maximized);
    let placement = standard.placement.expect("previous unmaximized geometry");
    assert_eq!(placement.normal.size, [800.0, 510.0]);
    assert_eq!(placement.position_px, Some([200, 120]));
    assert!(!placement.maximized && !placement.fullscreen);
}

#[trial]
fn graceful_restart_names_the_monitor_showing_most_of_the_normal_window() {
    use craft_behavior::{Monitor, MonitorKey};
    let system = Arc::new(FakeSystem::new());
    let first = Monitor::new(MonitorKey::new("first", [1920, 1080]), [0, 0], [1920, 1080], 1.0);
    let second = Monitor::new(MonitorKey::new("second", [2880, 1800]), [1920, 0], [2880, 1800], 2.0);
    system.set_monitors(vec![first, second.clone()]);
    let shell = ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows));
    let windows = Windows::with(InstallSpec::new(shell, system));
    let host = WindowHost::of(&windows.ctx);
    // At a scale of 2, 1200 points is 2400 pixels: inside the second monitor.
    let normal = Rect::from_min_size(Pos2::new(1200.0, 100.0), Vec2::new(400.0, 300.0));
    windows.root_info(reported_root(normal, false, false));
    windows.frame(vec![], vec![], |_| {});
    windows.frame(vec![], vec![], |_| {
        assert!(host.act(ViewportId::ROOT, WindowAction::SetFullscreen(true)));
    });
    let screen = Rect::from_min_size(Pos2::new(960.0, 0.0), Vec2::new(1440.0, 900.0));
    windows.root_info(reported_root(screen, false, true));
    windows.frame(vec![], vec![], |_| {});

    windows.ctx.on_exit();
    let standard = host.standard_for_graceful_restart().expect("the final save sees Standard geometry");
    let placement = standard.placement.expect("normal geometry");
    assert_eq!(placement.monitor, Some(second.key.clone()), "the capture keeps the monitor key the ordinary record keeps");
}

#[trial]
fn graceful_restart_keeps_maximize_intent_without_inventing_geometry_for_a_maximized_start() {
    let windows = windows_for_standard_restart();
    let host = WindowHost::of(&windows.ctx);
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1536.0, 864.0));
    windows.root_info(reported_root(screen, true, false));
    windows.frame(vec![], vec![], |_| {
        assert!(host.act(ViewportId::ROOT, WindowAction::SetMaximized(false)));
        assert!(host.act(ViewportId::ROOT, WindowAction::SetFullscreen(true)));
    });
    windows.root_info(reported_root(screen, false, true));
    windows.frame(vec![], vec![], |_| {});

    windows.ctx.on_exit();
    let standard = host.standard_for_graceful_restart().expect("the preexisting maximize intent is known");
    assert!(standard.maximized);
    assert!(standard.placement.is_none(), "the maximized rect cannot stand in for normal geometry");
}

#[trial]
fn a_later_root_toggle_uses_its_own_placement_after_leaving_fullscreen() {
    let windows = windows_for_standard_restart();
    let host = WindowHost::of(&windows.ctx);
    let first = Rect::from_min_size(Pos2::new(100.0, 80.0), Vec2::new(640.0, 480.0));
    windows.root_info(reported_root(first, false, false));
    windows.frame(vec![], vec![], |_| {
        assert!(host.act(ViewportId::ROOT, WindowAction::SetFullscreen(true)));
    });
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1536.0, 864.0));
    windows.root_info(reported_root(screen, false, true));
    windows.frame(vec![], vec![], |_| {
        assert!(host.act(ViewportId::ROOT, WindowAction::SetFullscreen(false)));
    });
    windows.frame(vec![], vec![], |_| {}); // The fullscreen exit has reached neither the OS nor its facts yet.

    let next = Rect::from_min_size(Pos2::new(240.0, 140.0), Vec2::new(920.0, 570.0));
    windows.root_info(ViewportInfo { outer_rect: None, ..reported_root(next, false, false) });
    let out = windows.frame(vec![], vec![], |_| {
        assert!(host.act(ViewportId::ROOT, WindowAction::ToggleFullscreen));
    });
    assert!(out.commands.contains(&(ViewportId::ROOT, ViewportCommand::Fullscreen(true))));
    windows.ctx.on_exit();
    let standard = host.standard_for_graceful_restart().expect("the second command captures the newly reported normal size");
    let placement = standard.placement.expect("normal geometry");
    assert_eq!(placement.normal.size, [920.0, 570.0]);
    assert_eq!(placement.position_px, None, "there is no invented position when the backend does not report it");
}

/// On macOS the minimized flag stays set after a restore from the Dock, while the rects are reported again.
#[trial]
fn graceful_restart_is_captured_when_a_stale_minimized_flag_comes_with_reported_rects() {
    let windows = windows_for_standard_restart();
    let host = WindowHost::of(&windows.ctx);
    let normal = Rect::from_min_size(Pos2::new(100.0, 80.0), Vec2::new(640.0, 480.0));
    windows.root_info(ViewportInfo { minimized: Some(true), ..reported_root(normal, false, false) });
    windows.frame(vec![], vec![], |_| {
        assert!(host.act(ViewportId::ROOT, WindowAction::SetFullscreen(true)));
    });
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1536.0, 864.0));
    windows.root_info(ViewportInfo { minimized: Some(true), ..reported_root(screen, false, true) });
    windows.frame(vec![], vec![], |_| {});
    windows.ctx.on_exit();
    let standard = host.standard_for_graceful_restart().expect("the restored window's Standard placement is captured");
    assert!(!standard.maximized);
    assert_eq!(standard.placement.expect("normal geometry").normal.size, [640.0, 480.0]);
}

/// A window that is really minimized reports no rects, so no capture is made from it.
#[trial]
fn graceful_restart_is_not_captured_from_a_minimized_report_without_rects() {
    let windows = windows_for_standard_restart();
    let host = WindowHost::of(&windows.ctx);
    windows.root_info(ViewportInfo { minimized: Some(true), maximized: Some(false), fullscreen: Some(false), ..ViewportInfo::default() });
    windows.frame(vec![], vec![], |_| {
        assert!(host.act(ViewportId::ROOT, WindowAction::SetFullscreen(true)));
    });
    windows.ctx.on_exit();
    assert!(host.standard_for_graceful_restart().is_none());
}

#[trial]
fn a_child_entry_and_a_completed_root_exit_leave_no_graceful_restart_capture() {
    let windows = windows_for_standard_restart();
    let host = WindowHost::of(&windows.ctx);
    let normal = Rect::from_min_size(Pos2::new(100.0, 80.0), Vec2::new(640.0, 480.0));
    windows.root_info(reported_root(normal, false, false));
    windows.frame(vec![], vec![], |_| {
        assert!(host.act(ViewportId::ROOT, WindowAction::SetFullscreen(true)));
    });
    windows.root_info(reported_root(normal, false, true));
    windows.frame(vec![], vec![], |_| {});
    windows.root_info(reported_root(normal, false, false));
    let out = windows.frame(vec![], vec![], |ui| {
        ui.ctx().show_viewport_immediate(child(), ViewportBuilder::default(), |_, _| {
            assert!(host.act(child(), WindowAction::SetFullscreen(true)));
        });
    });
    assert!(out.commands.contains(&(child(), ViewportCommand::Fullscreen(true))));
    windows.ctx.on_exit();
    assert!(host.standard_for_graceful_restart().is_none());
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

/// The interface zoom does not scale the macOS traffic lights: an inset frame, the lights' room and the window's insets
/// give them the same number of screen points at every zoom, in the main window and in one the app opened.
#[trial]
fn the_traffic_lights_keep_their_size_on_screen_at_every_interface_zoom() {
    let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
    let decision = Decision { frame: Frame::Inset(MacInset::default()), overridden: None, desktop };
    for in_child in [false, true] {
        for zoom in [0.75, 1.0, 2.0] {
            let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Mac), Arc::new(FakeSystem::new())).frame(decision.clone()));
            windows.root_env(RootEnv::default().scale(Scale::new(zoom)));
            windows.root_info(ViewportInfo { native_pixels_per_point: Some(1.0), ..ViewportInfo::default() });
            let seen = Cell::new(None);
            let look = |ctx: &egui::Context| {
                let host = WindowHost::of(ctx);
                let Frame::Inset(inset) = host.frame() else { return };
                seen.set(Some((inset, host.lights_room(), host.shell().window.insets.left)));
            };
            for _ in 0..3 {
                windows.frame(vec![], vec![], |ui| {
                    if !in_child {
                        return look(ui.ctx());
                    }
                    let mount = Mount::viewport_with(Overlay::floating(), WindowSpec::document());
                    Palette { common: Common::new(), props: ContainerProps::new().mount(mount) }
                        .label("Document")
                        .id_salt("Document")
                        .show(ui, |ui, _| look(ui.ctx()));
                });
            }
            let (inset, room, reserved) = seen.get().expect("the window has an inset frame");
            let room = room.expect("the lights are over the content").size() * zoom;
            let near = |a: f32, b: f32| (a - b).abs() < 0.01;
            let at = format!("child window: {in_child}, zoom {zoom}");
            assert!(near(inset.leading * zoom, 78.0) && near(inset.centre_from_top * zoom, 14.0), "{at}: {inset:?}");
            assert!(near(room.x, 78.0) && near(room.y, 28.0), "{at}: the room is {room:?} on screen");
            if !in_child {
                let expected = craft_window::mac::os_default().leading;
                assert!(near(reserved * zoom, expected), "{at}: the window reserves {} on screen", reserved * zoom);
            }
        }
    }
}

/// L-37: the app holds the main window's close to ask about unsaved changes, and the question must reach the user: the
/// held close keeps the window open and brings it forward from behind the user's other windows, restoring it first;
/// on Wayland, where no client may focus a window, it asks for attention. A frame with no close request sends nothing.
#[trial]
fn a_held_close_brings_the_root_window_forward() {
    let attention = ViewportCommand::RequestUserAttention(UserAttentionType::Informational);
    for (backend, raise) in [(Backend::X11, ViewportCommand::Focus), (Backend::Wayland, attention.clone())] {
        let windows = Windows::with(InstallSpec::new(linux_on(backend), Arc::new(FakeSystem::new())));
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
        let windows = Windows::with(InstallSpec::new(linux_on(backend), Arc::new(FakeSystem::new())));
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

/// The shell of a native Linux window on `backend`, on whatever platform the trials run.
fn linux_on(backend: Backend) -> ShellInfo {
    ShellInfo::default().os(Os::Linux).backend(backend).caps(Caps::native(Os::Linux))
}

fn on_mac() -> Windows {
    let shell = ShellInfo::default().os(Os::Mac).runtime(Runtime::Native).caps(Caps::native(Os::Mac));
    Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())))
}

fn on_x11() -> Windows {
    Windows::with(InstallSpec::new(linux_on(Backend::X11), Arc::new(FakeSystem::new())))
}

const EVERY_OS: [Os; 3] = [Os::Windows, Os::Linux, Os::Mac];

/// Windows of a native build on `os`, on whatever platform the trials run.
fn windows_on(os: Os) -> Windows {
    Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())))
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
/// dialog that opened with the modal took it, or the modal's window has it) or the modal closed meanwhile. On Windows
/// the modal hides a palette that its window owns: the palette shows again as the modal closes, and gives the focus it
/// takes then back to the main window.
#[trial]
fn an_app_modal_takes_the_keyboard_from_a_window_it_blocks() {
    // The frames after the modal opens in which the main window, which shows it, got a focus request, with the main
    // window and a child window focused as given and `before` run before each frame.
    let requests_on = |os: Os, root: bool, float: bool, before: &dyn Fn(&Windows, usize)| -> Vec<usize> {
        let shell = ShellInfo::default().os(os).backend(Backend::X11).caps(Caps::native(os));
        let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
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
    for os in [Os::Windows, Os::Linux] {
        let requests = |root, float, before: &dyn Fn(&Windows, usize)| requests_on(os, root, float, before);
        let sent = requests(false, true, &|_, _| {});
        let &[handed] = sent.as_slice() else { panic!("{os:?}: the main window takes the keyboard from the float once: {sent:?}") };
        assert!(handed > 1, "{os:?}: not before an OS dialog that opens with the modal could take it: frame {handed}");
        let closes = |windows: &Windows, at| {
            if at == handed {
                windows.app_modal(None);
            }
        };
        let given_back = if os == Os::Windows { vec![handed + 1] } else { vec![] };
        assert_eq!(requests(false, true, &closes), given_back, "{os:?}: the modal closed meanwhile");
        let os_dialog = |windows: &Windows, at| {
            if at == 1 {
                windows.child_info(focus(false));
            }
        };
        assert_eq!(requests(false, true, &os_dialog), none, "{os:?}: an OS dialog took the focus");
        assert_eq!(requests(false, false, &|_, _| {}), none, "{os:?}: no window of the app has the focus");
        assert_eq!(requests(true, false, &|_, _| {}), none, "{os:?}: the modal's window has the focus");
    }

    let woken = Arc::new(Mutex::new(false));
    let settled = |windows: &Windows, at| {
        if at == 2 {
            let woken = woken.clone();
            windows.ctx.set_request_repaint_callback(move |info| *woken.lock().unwrap() |= !info.delay.is_zero());
        }
    };
    requests_on(Os::Linux, false, true, &settled);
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

/// A native dialog opens with a modal while the window the modal blocks still reports the focus. The modal's window does
/// not come over the dialog. Once the dialog is closed it takes the keyboard, if the blocked window has it.
#[trial]
fn a_modal_takes_the_keyboard_only_once_a_native_dialog_is_closed() {
    for (still_focused, asked) in [(true, 1), (false, 0)] {
        let windows = on_x11();
        windows.root_info(focus(true));
        windows.child_info(focus(false));
        windows.external_modal(true);
        let requests = || (0..PAST_THE_WAIT).map(|_| focus_requests(&modal_frame(&windows), child())).sum::<usize>();
        assert_eq!(requests(), 0, "the dialog is open");
        windows.root_info(focus(still_focused));
        windows.external_modal(false);
        assert_eq!(requests(), asked, "the dialog is closed, and the blocked window has the focus: {still_focused}");
    }
}

/// An app modal in the main window takes the keyboard from a blocked window the app opened with egui itself. If that
/// window takes the focus while a native dialog is open, the main window asks for it once the dialog closes.
#[trial]
fn an_app_modal_takes_the_keyboard_from_an_egui_window() {
    for dialog in [false, true] {
        let windows = on_x11();
        windows.root_info(focus(false));
        windows.child_info(focus(!dialog));
        let frame = || {
            windows.frame(vec![], vec![], |ui| {
                ui.ctx().show_viewport_immediate(child(), ViewportBuilder::default(), |_, _| {});
            })
        };
        let requests = || (0..PAST_THE_WAIT).map(|_| focus_requests(&frame(), ViewportId::ROOT)).sum::<usize>();
        frame();
        windows.app_modal(Some(ViewportId::ROOT));
        if dialog {
            windows.external_modal(true);
            assert_eq!(focus_requests(&frame(), ViewportId::ROOT), 0, "the modal and the native dialog open");
            windows.focus(child());
            assert_eq!(requests(), 0, "the blocked window took the focus while the native dialog is open");
            windows.external_modal(false);
        }
        assert_eq!(requests(), 1, "the main window takes the focus once, native dialog opened: {dialog}");
    }
}

/// A blocked window that the app opens with egui itself in the frame in which a native dialog closes has the focus from its
/// first pass on, before the root's input lists it. The main window, which shows the app's modal, still asks for the focus
/// once.
#[trial]
fn an_app_modal_takes_the_keyboard_from_an_egui_window_opened_as_a_native_dialog_closes() {
    let windows = on_x11();
    windows.root_info(focus(false));
    windows.child_info(focus(true));
    let requests = |opened: bool| {
        let out = windows.frame(vec![], vec![], |ui| {
            if opened {
                ui.ctx().show_viewport_immediate(child(), ViewportBuilder::default(), |_, _| {});
            }
        });
        focus_requests(&out, ViewportId::ROOT)
    };
    windows.app_modal(Some(ViewportId::ROOT));
    windows.external_modal(true);
    assert_eq!((0..PAST_THE_WAIT).map(|_| requests(false)).sum::<usize>(), 0, "the native dialog is open");
    windows.external_modal(false);
    assert_eq!((0..PAST_THE_WAIT).map(|_| requests(true)).sum::<usize>(), 1, "the main window takes the focus once");
}

/// A blocked window still reports the focus. The modal's window takes the keyboard once if the system reports the app
/// active, and waits while the system reports it inactive.
#[trial]
fn a_modal_takes_the_keyboard_only_once_the_system_reports_the_app_active() {
    for active in [false, true] {
        let system = Arc::new(FakeSystem::new());
        let windows = Windows::with(InstallSpec::new(linux_on(Backend::X11), system.clone()));
        windows.root_info(focus(true));
        windows.child_info(focus(false));
        system.set_app_active(Some(active));
        let requests = || (0..PAST_THE_WAIT).map(|_| focus_requests(&modal_frame(&windows), child())).sum::<usize>();
        assert_eq!(requests(), usize::from(active), "the blocked window reports the focus while the app is active: {active}");
        let polls = modal_frame(&windows).root_repaint < std::time::Duration::MAX;
        assert_eq!(polls, !active, "the system is asked again while the modal waits");
        system.set_app_active(Some(true));
        assert_eq!(requests(), usize::from(!active), "the modal takes the keyboard once");
    }
}

/// While the system reports the app inactive, only a window the app opened with egui itself still reports the focus, and
/// the main window's input lists that window without it. The system is asked again as long as the modal waits.
#[trial]
fn a_waiting_modal_asks_the_system_again_while_an_egui_windows_listing_lags() {
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(linux_on(Backend::X11), system.clone()));
    windows.root_info(focus(false));
    windows.child_info(focus(true));
    windows.child_listed(Some(focus(false)));
    let frame = || {
        windows.frame(vec![], vec![], |ui| {
            ui.ctx().show_viewport_immediate(child(), ViewportBuilder::default(), |_, _| {});
        })
    };
    frame();
    system.set_app_active(Some(false));
    windows.app_modal(Some(ViewportId::ROOT));
    let waiting: Vec<Out> = (0..PAST_THE_WAIT).map(|_| frame()).collect();
    assert_eq!(waiting.iter().map(|out| focus_requests(out, ViewportId::ROOT)).sum::<usize>(), 0, "the app is inactive");
    let idle = waiting.last().unwrap().root_repaint;
    assert!(idle < std::time::Duration::MAX, "the system is asked again while the modal waits: {idle:?}");
    system.set_app_active(Some(true));
    let sent: usize = (0..PAST_THE_WAIT).map(|_| focus_requests(&frame(), ViewportId::ROOT)).sum();
    assert_eq!(sent, 1, "the main window takes the keyboard once the app is active");
}

/// A window that a modal blocks gets the focus, a press or a request to close. A native dialog or an inactive app report
/// keeps the modal's window from coming forward. When the dialog closes or the app becomes active, the modal's window
/// takes the keyboard if the blocked window still reports focus.
#[trial]
fn a_blocked_window_defers_modal_focus_while_input_is_elsewhere() {
    let at = Pos2::new(10.0, 10.0);
    let close = || ViewportInfo { events: vec![ViewportEvent::Close], ..focus(false) };
    let turns = [
        ("the focus", focus(true), vec![], 1),
        ("a press", focus(false), vec![moved(at), press(at), release(at)], 0),
        ("a close", close(), vec![], 0),
    ];
    for (turn, info, events, after) in turns {
        for (dialog, inactive) in [(false, false), (true, false), (false, true)] {
            let case = format!("{turn}, native dialog: {dialog}, inactive app: {inactive}");
            let system = Arc::new(FakeSystem::new());
            let windows = Windows::with(InstallSpec::new(linux_on(Backend::X11), system.clone()));
            let frame = |events: Vec<Event>| {
                windows.frame(events, vec![], |ui| {
                    ui.ctx().show_viewport_immediate(child(), ViewportBuilder::default(), |cui, _| {
                        let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                        Modal { common: Common::new(), props }.id_salt("modal").show(cui, |_, _| {});
                    });
                })
            };
            windows.root_info(focus(false));
            windows.child_info(focus(true));
            after_frames(PAST_THE_WAIT, || frame(vec![]));
            windows.external_modal(dialog);
            if inactive {
                system.set_app_active(Some(false));
            }
            windows.child_info(focus(false));
            frame(vec![]);
            let requests = |out: &Out| focus_requests(out, child());
            windows.root_info(info.clone());
            let mut asked = requests(&frame(events.clone()));
            craft_ui::runtime::windows::logic(&windows.ctx);
            windows.root_info(ViewportInfo { events: vec![], ..info.clone() });
            asked += (0..3).map(|_| requests(&frame(vec![]))).sum::<usize>();
            let waits = dialog || inactive;
            assert_eq!(asked > 0, !waits, "{case}: whether the modal's window comes forward");
            windows.external_modal(false);
            if inactive {
                system.set_app_active(Some(true));
            }
            let resumed: usize = (0..3).map(|_| requests(&frame(vec![]))).sum();
            assert_eq!(resumed, if waits { after } else { 0 }, "{case}: the focus requests once the app can take focus");
        }
    }
}

/// A blocked window activates the app while its pass still sees an inactive report. It requests a root pass, which
/// reads the updated activity and focus reports and focuses the modal's window once.
#[trial]
fn a_blocked_deferred_window_hands_focus_to_the_modal_on_the_next_root_pass() {
    use craft_ui::runtime::frame::{FrameInput, set_input};

    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(linux_on(Backend::X11), system.clone()));
    let root = ViewportId::ROOT;
    let ctx = &windows.ctx;
    let root_pass = |time, child_focused| {
        set_input(ctx, FrameInput::new(RootEnv::default()).app_modal(Some(root)));
        let info = ViewportInfo { parent: Some(root), ..focus(child_focused) };
        let viewports = [(root, focus(false)), (child(), info)].into_iter().collect();
        let input = egui::RawInput { viewports, focused: false, time: Some(time), ..Default::default() };
        ctx.run_ui(input, |ui| ui.ctx().show_viewport_deferred(child(), ViewportBuilder::default(), |_, _| {}))
    };
    system.set_app_active(Some(true));
    root_pass(0.0, false).drop_without_applying_deltas();
    root_pass(1.0, false).drop_without_applying_deltas();
    system.set_app_active(Some(false));
    root_pass(2.0, false).drop_without_applying_deltas();

    let child_pass = |time, focused| {
        let info = ViewportInfo { parent: Some(root), ..focus(focused) };
        let input = egui::RawInput {
            viewport_id: child(),
            viewports: [(root, focus(false)), (child(), info)].into_iter().collect(),
            focused,
            time: Some(time),
            ..Default::default()
        };
        ctx.run_ui(input, |_| {})
    };
    child_pass(3.0, false).drop_without_applying_deltas();

    let requested = Arc::new(Mutex::new(false));
    ctx.set_repaint_observer({
        let requested = requested.clone();
        move |info| *requested.lock().unwrap() |= info.viewport_id == root && info.delay.is_zero()
    });
    system.set_app_active(Some(true));
    let out = child_pass(4.0, true);
    assert!(
        out.viewport_output.get(&root).is_none_or(|root| !root.commands.contains(&ViewportCommand::Focus)),
        "the child defers focus while the activity report is stale"
    );
    assert!(*requested.lock().unwrap(), "the child asks the root to read the system again immediately");
    out.drop_without_applying_deltas();

    let out = root_pass(5.0, true);
    let root_output = out.viewport_output.get(&root);
    let requests = root_output.map_or(0, |root| root.commands.iter().filter(|command| **command == ViewportCommand::Focus).count());
    assert_eq!(requests, 1, "the root pass focuses the modal once");
    out.drop_without_applying_deltas();
}

/// A blocked deferred window that loses the focus and takes it again between two of its own passes hands it to the modal's
/// window again: the root's input listed it with the focus and then without, or its own input has the loss. A listing
/// without the focus that is older than the window's own pass counts for no loss.
#[trial]
fn a_blocked_deferred_window_hands_on_a_focus_it_took_again_between_its_passes() {
    use craft_ui::runtime::frame::{FrameInput, set_input};

    let windows = Windows::with(InstallSpec::new(linux_on(Backend::X11), Arc::new(FakeSystem::new())));
    let root = ViewportId::ROOT;
    let time = Cell::new(0.0);
    let input = |viewport_id: ViewportId, child_focused: bool| {
        set_input(&windows.ctx, FrameInput::new(RootEnv::default()).app_modal(Some(root)));
        time.set(time.get() + 1.0);
        let info = ViewportInfo { parent: Some(root), ..focus(child_focused) };
        let viewports = [(root, focus(false)), (child(), info)].into_iter().collect();
        egui::RawInput { viewport_id, viewports, focused: child_focused && viewport_id != root, time: Some(time.get()), ..Default::default() }
    };
    let root_pass = |child_listed: bool| {
        let open = |ui: &mut egui::Ui| ui.ctx().show_viewport_deferred(child(), ViewportBuilder::default(), |_, _| {});
        windows.ctx.run_ui(input(root, child_listed), open).drop_without_applying_deltas();
    };
    // How often the child's own pass asks for the focus of the modal's window.
    let child_pass_with = |focused: bool, events: Vec<Event>| {
        let out = windows.ctx.run_ui(egui::RawInput { events, ..input(child(), focused) }, |_| {});
        let commands = out.viewport_output.get(&root).map(|root| root.commands.clone()).unwrap_or_default();
        out.drop_without_applying_deltas();
        commands.iter().filter(|command| **command == ViewportCommand::Focus).count()
    };
    let child_pass = |focused: bool| child_pass_with(focused, vec![]);
    root_pass(false);
    root_pass(false);
    assert_eq!(child_pass(false), 0, "without the focus");
    assert_eq!(child_pass(true), 1, "as it takes the focus");
    assert_eq!(child_pass(true), 0, "with the focus it kept, under the listing from before it took it");
    root_pass(false);
    assert_eq!(child_pass(true), 0, "with the focus it kept, under a late listing");
    root_pass(true);
    assert_eq!(child_pass(true), 0, "with the focus it kept, which the listing shows");
    root_pass(false);
    assert_eq!(child_pass(true), 1, "as it has the focus again after a listing without it");
    assert_eq!(child_pass(true), 0, "with the focus it kept since");
    root_pass(true);
    let lost_and_taken = vec![Event::WindowFocused(false), Event::WindowFocused(true)];
    assert_eq!(child_pass_with(true, lost_and_taken), 1, "as its own input has the loss and the gain, with the focus in every listing");
    assert_eq!(child_pass(true), 0, "with the focus it kept after that");
}

/// Asks egui to discard a pass of the main window in its body, or in the end hook of a plugin that runs after the
/// runtime's.
struct Discards {
    late: Option<Arc<AtomicBool>>,
}

impl Discards {
    fn on(windows: &Windows, late: bool) -> Self {
        let late = late.then(|| {
            let due = Arc::new(AtomicBool::new(false));
            windows.ctx.add_plugin(DiscardsLate(Arc::clone(&due)));
            due
        });
        Discards { late }
    }

    fn ask(&self, ctx: &egui::Context) {
        match &self.late {
            Some(due) => due.store(true, Ordering::Relaxed),
            None => craft_ui::runtime::frame::discard_pass(ctx, "the trial leaves a window out of this pass only"),
        }
    }
}

/// The plugin of [`Discards`]: it asks for the discard once it is due.
struct DiscardsLate(Arc<AtomicBool>);

impl egui::Plugin for DiscardsLate {
    fn debug_name(&self) -> &'static str {
        "late discard"
    }

    fn on_end_pass(&mut self, ui: &mut egui::Ui) {
        if ui.ctx().viewport_id() == ViewportId::ROOT && self.0.swap(false, Ordering::Relaxed) {
            ui.ctx().request_discard("a plugin changed state");
        }
    }
}

/// A modal's window that is left out of a discarded pass in the frame its focus is due, whose commands egui drops with it,
/// gets the focus in the pass that shows it: in its own mount's window and in one opened with egui itself, also when a
/// plugin that runs after the runtime asks for the discard.
#[trial]
fn a_modals_window_left_out_of_a_discarded_pass_still_takes_the_keyboard() {
    for (mounted, late) in [(true, false), (false, false), (true, true), (false, true)] {
        // The frames in which the modal's window got a focus request, with it left out of the first pass of frame `left_out`.
        let requests = |left_out: Option<usize>| -> Vec<usize> {
            let windows = on_x11();
            let discards = Discards::on(&windows, late);
            windows.root_info(focus(true));
            windows.child_info(focus(false));
            (0..PAST_THE_WAIT)
                .flat_map(|at| {
                    let leaves_out = Cell::new(left_out == Some(at));
                    let out = windows.frame(vec![], vec![], |ui| {
                        if leaves_out.take() {
                            discards.ask(ui.ctx());
                        } else if mounted {
                            let props = ContainerProps::new().mount(Mount::viewport_with(Overlay::modal(), WindowSpec::dialog()));
                            Modal { common: Common::new(), props }.label("modal").id_salt("modal").show(ui, |_, _| {});
                        } else {
                            ui.ctx().show_viewport_immediate(child(), ViewportBuilder::default().with_title("modal"), |ui, _| {
                                let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                                Modal { common: Common::new(), props }.id_salt("modal").show(ui, |_, _| {});
                            });
                        }
                    });
                    vec![at; focus_requests(&out, builder_titled(&out, "modal").0)]
                })
                .collect()
        };
        let sent = requests(None);
        let &[due] = sent.as_slice() else { panic!("mounted {mounted}: the modal's window takes the keyboard once: {sent:?}") };
        assert_eq!(requests(Some(due)), sent, "mounted {mounted}, late {late}: the frame whose first pass left the modal out");
    }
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

/// A newer modal's window asks for focus while its older popup holds focus and stays open beneath the modal.
#[trial]
fn a_newer_modals_window_asks_for_focus_while_its_older_popup_has_it() {
    let windows = on_x11();
    windows.root_info(focus(false));
    windows.child_info(focus(true));
    let frame = |popup, newer_modal| {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| {
                if popup {
                    let overlay = layer_at_the_menu(Overlay::menu().dismiss(Dismiss::new().modal(false)));
                    let props = ContainerProps::new().mount(Mount::Layer(overlay));
                    Modal { common: Common::new(), props }.id_salt("popup").show(ui, |ui, _| {
                        ui.label("Palette menu");
                    });
                }
                if newer_modal {
                    let props = ContainerProps::new().mount(Mount::FullWindow);
                    Modal { common: Common::new(), props }.id_salt("newer modal").show(ui, |_, _| {});
                }
            });
        })
    };
    let palette = builder_titled(&frame(false, false), "tool").0;
    windows.app_modal(Some(palette));
    frame(false, false);
    let popup = (0..4).find_map(|_| popup_window(&frame(true, false), palette)).expect("the menu has its own window");
    windows.focus(popup);
    for _ in 0..PAST_THE_WAIT {
        frame(true, false);
    }
    let outs: Vec<_> = (0..PAST_THE_WAIT).map(|_| frame(true, true)).collect();
    let requests: Vec<_> = outs.iter().enumerate().flat_map(|(at, out)| vec![at; focus_requests(out, palette)]).collect();
    assert!(
        matches!(requests.as_slice(), [at] if *at > 1) && outs.iter().all(|out| popup_window(out, palette) == Some(popup)),
        "the opener asks for focus once after the wait while the popup stays open: {requests:?}"
    );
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
    let windows = Windows::with(InstallSpec::new(linux_on(Backend::X11), system));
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

/// The popup window of a centered layer opened in a palette keeps its top edge on the desktop when the layer's content
/// grows.
#[trial]
fn a_centered_popup_window_keeps_its_top_as_its_content_grows() {
    use craft_behavior::{Monitor, MonitorKey};
    let system = Arc::new(FakeSystem::new());
    system.set_monitors(vec![Monitor::new(MonitorKey::new("screen", [1920, 1080]), [0, 0], [1920, 1080], 1.0)]);
    let windows = Windows::with(InstallSpec::new(linux_on(Backend::X11), system));
    windows.root_info(focus(false));
    let placed = Rect::from_min_size(Pos2::new(400.0, 400.0), Vec2::new(300.0, 100.0));
    windows.child_info(ViewportInfo {
        focused: Some(true),
        inner_rect: Some(placed),
        outer_rect: Some(placed),
        native_pixels_per_point: Some(1.0),
        ..ViewportInfo::default()
    });
    let seen = RefCell::new(Seen::default());
    let frames = |height: f32| -> Vec<Out> {
        (0..6)
            .map(|_| {
                windows.frame(vec![], vec![], |ui| {
                    Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| {
                        // The frames carry no input that measures the layer again at its new height.
                        forget_measurements(ui.ctx());
                        let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal())).sizing(Sizing::Content);
                        Modal { common: Common::new(), props }.id_salt("popup").show(ui, |ui, _| {
                            Probe::new(&seen).size(Vec2::new(120.0, height)).show(ui);
                        });
                    });
                })
            })
            .collect()
    };
    let opening = frames(100.0);
    let palette = builder_titled(&opening[0], "tool").0;
    let popup = opening.iter().find_map(|out| popup_window(out, palette)).expect("the layer shows in a popup window");
    let built = opening.iter().flat_map(|out| out.builders.iter()).filter(|(id, _)| *id == popup).map(|(_, builder)| builder);
    let placed = built.filter_map(|builder| builder.position.zip(builder.inner_size)).next_back();
    let (corner, size) = placed.expect("the popup window was placed");
    let sent: Vec<ViewportCommand> =
        frames(200.0).into_iter().flat_map(|out| out.commands).filter(|(id, _)| *id == popup).map(|(_, command)| command).collect();
    let taller = |command: &ViewportCommand| matches!(command, ViewportCommand::InnerSize(to) if to.y > size.y);
    assert!(sent.iter().any(taller), "the window grows with its content from {size:?}: {sent:?}");
    let off_top = |command: &&ViewportCommand| matches!(command, ViewportCommand::OuterPosition(to) if (to.y - corner.y).abs() > 1.0);
    assert_eq!(sent.iter().find(off_top), None, "its top stays at {corner:?}");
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

/// The wheel over a layer in a popup window scrolls it. The layer's container reads its share of the wheel in the
/// palette's pass, and the share is routed in the popup window's pass, where the layer's body registers for it.
#[trial]
fn a_layer_in_a_popup_window_scrolls_by_the_wheel_over_it() {
    let windows = on_x11();
    windows.root_info(focus(true));
    windows.child_info(focus(true));
    let (open, top) = (Cell::new(false), Cell::new(0.0));
    let tall = RefCell::new(Seen::default());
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
    let popup = popup_window(&settled(), palette).expect("the layer opened in the palette shows in a popup window");
    let start = top.get();
    windows.send(popup, vec![moved(Pos2::new(20.0, 20.0))]);
    settled();
    assert!((top.get() - start).abs() < 0.5, "the pointer alone leaves the layer at the top: {}, {start} unscrolled", top.get());
    windows.send(popup, vec![wheel(-30.0)]);
    settled();
    assert!(top.get() < start - 1.0, "the wheel scrolls the layer: its content starts at {}, {start} unscrolled", top.get());
}

/// The wheel over a container in a window of its own scrolls the container's body. The container reads its share of
/// the wheel in the main window's pass, and the share is routed in its own window's pass, where its body registers for
/// it. A swipe back on the next frame finds the room that the first swipe left the body, and a discard that repeats the
/// window's pass after the split keeps the share for the main window's next pass.
#[trial]
fn a_container_in_a_window_of_its_own_scrolls_its_body_by_the_wheel() {
    let windows = on_x11();
    windows.root_info(focus(true));
    windows.child_info(focus(true));
    let (top, discard, repeated) = (Cell::new(0.0), Cell::new(false), Cell::new(false));
    let tall = RefCell::new(Seen::default());
    let frame = |child: Vec<Event>| {
        windows.frame(vec![], child, |ui| {
            let props = ContainerProps::new().mount(Mount::viewport_with(Overlay::floating(), WindowSpec::tool())).scroll(Scroll::vertical());
            Palette { common: Common::new(), props }.label("tool").id_salt("tool").show(ui, |ui, _| {
                if !craft_ui::testing::is_measuring(ui.ctx()) {
                    top.set(ui.next_widget_position().y);
                    if ui.ctx().current_pass_index() > 0 {
                        repeated.set(true);
                    }
                    if discard.take() {
                        craft_ui::runtime::frame::discard_pass(ui.ctx(), "the trial repeats the pass that routed the wheel");
                    }
                }
                Probe::new(&tall).id_salt("tall").size(Vec2::new(100.0, 2000.0)).show(ui);
            });
        })
    };
    let settle = || {
        for _ in 0..4 {
            frame(vec![]);
        }
    };
    for _ in 0..PAST_THE_WAIT {
        frame(vec![]);
    }
    let (start, at) = (top.get(), Pos2::new(20.0, 20.0));
    for _ in 0..4 {
        frame(vec![moved(at)]);
    }
    assert!((top.get() - start).abs() < 0.5, "the pointer alone leaves the body at the top: {}, {start} unscrolled", top.get());
    // The fingers lift in the frame of the swipe's last motion, and the swipe back on the next frame is a new gesture,
    // which the window's split routes before the body registers again.
    let lift = Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: Vec2::ZERO,
        phase: egui::TouchPhase::End,
        modifiers: egui::Modifiers::NONE,
        source: egui::MouseWheelSource::Trackpad,
    };
    frame(vec![trackpad(-30.0), lift]);
    frame(vec![trackpad(30.0)]);
    let scrolled = top.get();
    assert!(scrolled < start - 1.0, "the swipe scrolls the body: its content starts at {scrolled}, {start} unscrolled");
    settle();
    assert!((top.get() - start).abs() < 0.5, "the swipe back scrolls the body to the top: {} after {scrolled}, {start} unscrolled", top.get());
    // The swipe back ends at the gap.
    for _ in 0..PAST_THE_WAIT {
        frame(vec![]);
    }
    repeated.set(false);
    discard.set(true);
    frame(vec![wheel(-30.0)]);
    assert!(repeated.get(), "a discard repeated the window's pass that routed the wheel");
    settle();
    assert!(top.get() < start - 1.0, "the wheel scrolls the body through the repeated pass: its content starts at {}, {start} unscrolled", top.get());
}

/// A container in a window of its own routes the wheel by the room its offset leaves once its read applied a swipe.
/// When the app moves the bound offset from near the end to the top before that read, the window's next split still
/// routes a second swipe in the same direction to the body.
#[trial]
fn a_window_body_routes_a_second_swipe_after_its_bound_offset_moves() {
    let windows = on_x11();
    windows.root_info(focus(true));
    windows.child_info(focus(true));
    let offset = Cell::new(ScrollPos::default());
    let tall = RefCell::new(Seen::default());
    let frame = |child: Vec<Event>| {
        let mut pos = offset.get();
        windows.frame(vec![], child, |ui| {
            let props = ContainerProps::new().mount(Mount::viewport_with(Overlay::floating(), WindowSpec::tool())).scroll(Scroll::vertical());
            ScrollPalette { common: Common::new(), props, scroll: Bind::bound(&mut pos) }.label("tool").id_salt("tool").show(ui, |ui, _| {
                Probe::new(&tall).id_salt("tall").size(Vec2::new(100.0, 2000.0)).show(ui);
            });
        });
        offset.set(pos);
    };
    for _ in 0..PAST_THE_WAIT {
        frame(vec![]);
    }
    // Let the body's clamp find the end, then leave less room than the first swipe asks for.
    offset.set(ScrollPos { x: 0.0, y: 10_000.0 });
    frame(vec![]);
    let end = offset.get().y;
    assert!(end > 30.0, "the body has enough content for a swipe from the top");
    offset.set(ScrollPos { x: 0.0, y: end - 10.0 });
    for _ in 0..4 {
        frame(vec![moved(Pos2::new(20.0, 20.0))]);
    }
    let lift = Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: Vec2::ZERO,
        phase: egui::TouchPhase::End,
        modifiers: egui::Modifiers::NONE,
        source: egui::MouseWheelSource::Trackpad,
    };
    frame(vec![trackpad(-30.0), lift.clone()]);
    offset.set(ScrollPos::default());
    frame(vec![trackpad(-30.0), lift]);
    let first = offset.get().y;
    assert!(first > 0.0, "the first swipe scrolls from the new bound offset");
    frame(vec![]);
    assert!(offset.get().y > first, "the second swipe scrolls farther than the first: {} after {first}", offset.get().y);
}

/// When the app moves a window body's bound offset from the end to the top, a fresh swipe in that frame finds the
/// room at the top, with no wheel share pending.
#[trial]
fn a_window_body_routes_a_fresh_swipe_after_leaving_the_end() {
    let windows = on_x11();
    windows.root_info(focus(true));
    windows.child_info(focus(true));
    let offset = Cell::new(ScrollPos { x: 0.0, y: 10_000.0 });
    let tall = RefCell::new(Seen::default());
    let frame = |child: Vec<Event>| {
        let mut pos = offset.get();
        windows.frame(vec![], child, |ui| {
            let props = ContainerProps::new().mount(Mount::viewport_with(Overlay::floating(), WindowSpec::tool())).scroll(Scroll::vertical());
            ScrollPalette { common: Common::new(), props, scroll: Bind::bound(&mut pos) }.label("tool").id_salt("tool").show(ui, |ui, _| {
                Probe::new(&tall).id_salt("tall").size(Vec2::new(100.0, 2000.0)).show(ui);
            });
        });
        offset.set(pos);
    };
    for _ in 0..PAST_THE_WAIT {
        offset.set(ScrollPos { x: 0.0, y: 10_000.0 });
        frame(vec![moved(Pos2::new(20.0, 20.0))]);
    }
    assert!(offset.get().y > 0.0, "the body rests at its scrollable end");
    let top = ScrollPos::default();
    offset.set(top);
    frame(vec![trackpad(-30.0)]);
    frame(vec![]);
    assert!(offset.get().y > top.y, "the fresh swipe scrolls down from the new bound offset");
}

/// Under a right-to-left interface, a horizontal wheel over a window body whose axis keeps its left-to-right order
/// scrolls it into the content at its right.
#[trial]
fn a_window_body_with_a_kept_axis_scrolls_sideways_under_a_right_to_left_interface() {
    scroll_window_opened_from_a_kept_axis(true, -30.0);
}

#[trial]
fn a_window_body_opened_from_a_kept_axis_scrolls_in_the_interface_direction() {
    scroll_window_opened_from_a_kept_axis(false, 30.0);
}

fn scroll_window_opened_from_a_kept_axis(kept: bool, forward: f32) {
    let windows = on_x11();
    windows.root_info(focus(true));
    windows.child_info(focus(true));
    let offset = Cell::new(ScrollPos::default());
    let wide = RefCell::new(Seen::default());
    let first_thumb = Cell::new(None);
    let frame = |child: Vec<Event>| {
        let mut pos = offset.get();
        windows.frame(vec![], child, |ui| {
            with_env(
                ui,
                |o| o.direction = Some(Direction::Rtl),
                |ui| {
                    let opener = Slab::new(ContainerProps::new().sizing(Sizing::Fill)).ltr_axis().id_salt("opener");
                    opener.show(ui, |ui, _| {
                        let mount = Mount::viewport_with(Overlay::floating(), WindowSpec::tool());
                        let props = ContainerProps::new().mount(mount).scroll(Scroll::horizontal());
                        let palette = ScrollPalette { common: Common::new(), props, scroll: Bind::bound(&mut pos) };
                        let palette = if kept { palette.ltr_axis() } else { palette };
                        palette.label("tool").id_salt("tool").show(ui, |ui, body| {
                            if first_thumb.get().is_none() && !craft_ui::testing::is_measuring(ui.ctx()) {
                                let bar = PartKey::new("body_scroll_x");
                                let node = body.resolved.id.accesskit_id();
                                let track = part_rect_of_node(ui.ctx(), node, bar).expect("the first frame registers the track");
                                let thumb = part_rect_of_node(ui.ctx(), node, bar.at(THUMB)).expect("the first frame registers the thumb");
                                first_thumb.set(Some((track, thumb)));
                            }
                            Probe::new(&wide).id_salt("wide").size(Vec2::new(2000.0, 100.0)).show(ui);
                        });
                    });
                },
            );
        });
        offset.set(pos);
    };
    for _ in 0..PAST_THE_WAIT {
        frame(vec![moved(Pos2::new(20.0, 20.0))]);
        if first_thumb.get().is_some() {
            break;
        }
    }
    let (track, thumb) = first_thumb.get().expect("the window shows");
    assert!((thumb.center().x - track.center().x) * forward > 0.0, "the first thumb rests at the start of the track: {thumb:?} in {track:?}");
    let start = wide.borrow().rect;
    frame(vec![Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: Vec2::new(forward, 0.0),
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
        source: egui::MouseWheelSource::Wheel,
    }]);
    frame(vec![]);
    assert!(offset.get().x > 0.0, "the wheel scrolls into the window body's content");
    let after = wide.borrow().rect;
    assert!((after.left() - start.left()) * forward > 0.0, "the wheel moves the content from {start:?} to {after:?}");
}

/// A swipe that scrolls the main window's body to its end leaves the room of a body with the same explicit id in a tool
/// window as that body's own offset leaves it: a swipe there still scrolls it.
#[trial]
fn same_id_window_bodies_keep_their_own_wheel_room() {
    let mut frames = Frames::new();
    let (mut main, mut tool) = (ScrollPos::default(), ScrollPos::default());
    let (main_tall, tool_tall) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
    let id = egui::Id::unique("shared scroll body");
    let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(120.0, 60.0));
    let show = |ui: &mut egui::Ui, pos: &mut ScrollPos, tall: &RefCell<Seen>| {
        let props = ContainerProps::new().scroll(Scroll::vertical());
        ScrollPalette { common: Common::new(), props, scroll: Bind::bound(pos) }.id(id).show_at(ui, rect, |ui, _| {
            Probe::new(tall).id_salt("tall").size(Vec2::new(100.0, 2000.0)).show(ui);
        });
    };
    let at = Pos2::new(20.0, 20.0);
    for _ in 0..4 {
        frames.frame(vec![moved(at)], |ui| show(ui, &mut main, &main_tall));
        frames.frame_in_viewport(child(), vec![moved(at)], |ui| show(ui, &mut tool, &tool_tall));
    }
    main.y = 10_000.0;
    frames.frame(vec![], |ui| show(ui, &mut main, &main_tall));
    let end = main.y;
    assert!(end > 30.0, "the main body has enough content to scroll");
    main.y = end - 10.0;
    frames.frame(vec![], |ui| show(ui, &mut main, &main_tall));
    let (main_before, tool_before) = (main.y, tool.y);
    frames.frame(vec![trackpad(-30.0)], |ui| show(ui, &mut main, &main_tall));
    frames.frame_in_viewport(child(), vec![trackpad(-30.0)], |ui| show(ui, &mut tool, &tool_tall));
    assert!(main.y > main_before, "the main window's swipe scrolls its body to the end");
    assert!(tool.y > tool_before, "the tool window's swipe scrolls its body by its own room");
}

/// A scrolling body first shown in a tool window, with the explicit id of a body in the main window, leaves the wheel
/// share that the main window routed to its own body for that body's read later in the main window's pass.
#[trial]
fn a_new_window_body_leaves_the_main_window_its_wheel_share() {
    let windows = on_x11();
    windows.root_info(focus(true));
    windows.child_info(focus(true));
    let (mut main, mut tool) = (ScrollPos::default(), ScrollPos::default());
    let tool_start = tool.y;
    let (main_tall, tool_tall) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
    let id = egui::Id::unique("shared scroll body");
    let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(120.0, 60.0));
    let show = |ui: &mut egui::Ui, pos: &mut ScrollPos, tall: &RefCell<Seen>| {
        let props = ContainerProps::new().scroll(Scroll::vertical());
        ScrollPalette { common: Common::new(), props, scroll: Bind::bound(pos) }.id(id).show_at(ui, rect, |ui, _| {
            Probe::new(tall).id_salt("tall").size(Vec2::new(100.0, 2000.0)).show(ui);
        });
    };
    let mut frame = |events, show_tool: bool| {
        windows.frame(events, vec![], |ui| {
            let props = ContainerProps::new().mount(Mount::viewport_with(Overlay::floating(), WindowSpec::tool()));
            Palette { common: Common::new(), props }.label("tool").id_salt("tool").show(ui, |ui, _| {
                if show_tool {
                    show(ui, &mut tool, &tool_tall);
                }
            });
            show(ui, &mut main, &main_tall);
        });
    };
    for _ in 0..4 {
        frame(vec![moved(Pos2::new(20.0, 20.0))], false);
    }
    frame(vec![trackpad(-30.0)], true);
    assert_eq!(tool.y, tool_start, "the new tool body leaves the main window's share alone");
    assert!(main.y > 0.0, "the main body scrolls by its share");
}

/// When discards repeat the window's pass that routed the wheel, the share waits for the main window's next pass, and
/// the window asks the main window for that pass.
#[trial]
fn a_window_body_wakes_its_opener_when_discards_keep_a_wheel_share() {
    let windows = on_x11();
    windows.root_info(focus(true));
    windows.child_info(focus(true));
    windows.ctx.options_mut(|options| options.max_passes = std::num::NonZeroUsize::MIN.saturating_add(2));
    let (discards, last_pass) = (Cell::new(0), Cell::new(0));
    let tall = RefCell::new(Seen::default());
    let frame = |child: Vec<Event>| {
        windows.frame(vec![], child, |ui| {
            let props = ContainerProps::new().mount(Mount::viewport_with(Overlay::floating(), WindowSpec::tool())).scroll(Scroll::vertical());
            Palette { common: Common::new(), props }.label("tool").id_salt("tool").show(ui, |ui, _| {
                if !craft_ui::testing::is_measuring(ui.ctx()) {
                    last_pass.set(ui.ctx().current_pass_index());
                    let left = discards.get();
                    if left > 0 {
                        discards.set(left - 1);
                        craft_ui::runtime::frame::discard_pass(ui.ctx(), "the trial repeats the pass that routed the wheel");
                    }
                }
                Probe::new(&tall).id_salt("tall").size(Vec2::new(100.0, 2000.0)).show(ui);
            });
        })
    };
    for _ in 0..4 {
        frame(vec![moved(Pos2::new(20.0, 20.0))]);
    }
    for _ in 0..PAST_THE_WAIT {
        frame(vec![]);
    }
    assert!(!frame(vec![]).root_repaint.is_zero(), "the main window has settled");
    discards.set(2);
    let out = frame(vec![trackpad(-30.0)]);
    assert!(last_pass.get() >= 2, "the window's pass repeated twice after the wheel was routed");
    assert!(out.root_repaint.is_zero(), "the retained wheel share asks the main window for a pass");
}

/// Resetting a window body after a discard kept its wheel share drops that share before the main window reads it.
/// The body returns to its starting position on the next frame.
#[trial]
fn resetting_a_window_body_drops_its_retained_wheel_share() {
    let windows = on_x11();
    windows.root_info(focus(true));
    windows.child_info(focus(true));
    let id = egui::Id::unique("reset window body");
    let (top, discard, repeated) = (Cell::new(0.0), Cell::new(false), Cell::new(false));
    let tall = RefCell::new(Seen::default());
    let frame = |child: Vec<Event>| {
        windows.frame(vec![], child, |ui| {
            let props = ContainerProps::new().mount(Mount::viewport_with(Overlay::floating(), WindowSpec::tool())).scroll(Scroll::vertical());
            Palette { common: Common::new(), props }.label("tool").id(id).show(ui, |ui, _| {
                if !craft_ui::testing::is_measuring(ui.ctx()) {
                    top.set(ui.next_widget_position().y);
                    if ui.ctx().current_pass_index() > 0 {
                        repeated.set(true);
                    }
                    if discard.take() {
                        craft_ui::runtime::frame::discard_pass(ui.ctx(), "the trial repeats the pass that routed the wheel");
                    }
                }
                Probe::new(&tall).id_salt("tall").size(Vec2::new(100.0, 2000.0)).show(ui);
            });
        })
    };
    for _ in 0..4 {
        frame(vec![moved(Pos2::new(20.0, 20.0))]);
    }
    let start = top.get();
    frame(vec![trackpad(-30.0)]);
    for _ in 0..PAST_THE_WAIT {
        frame(vec![]);
    }
    let scrolled = top.get();
    assert!(scrolled < start - 1.0, "the body scrolls before the reset");
    assert!(!frame(vec![]).root_repaint.is_zero(), "the main window has settled");
    repeated.set(false);
    discard.set(true);
    let out = frame(vec![trackpad(-30.0)]);
    assert!(repeated.get(), "a discard repeated the window's pass that routed the wheel");
    assert!(out.root_repaint.is_zero(), "the retained share asks the main window for a pass");
    assert!((top.get() - scrolled).abs() < 0.5, "the share waits for the main window's next read");
    craft_ui::contract::reset_scroll(&windows.ctx, id);
    frame(vec![]);
    assert!((top.get() - start).abs() < 0.5, "the reset returns the body to its start: {}, {start} unscrolled", top.get());
}

/// A share for a body that reads in the window's own pass is not kept for the main window: when a discard repeats the
/// pass that routed it before the body read it, the window does not ask the main window for a pass.
#[trial]
fn a_share_for_a_body_read_in_its_window_leaves_the_opener_asleep() {
    let windows = on_x11();
    windows.root_info(focus(true));
    windows.child_info(focus(true));
    let (discard, routed) = (Cell::new(false), Cell::new(false));
    let (room, tall) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
    let mut offset = ScrollPos::default();
    let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(120.0, 60.0));
    let mut frame = |child: Vec<Event>| {
        let out = windows.frame(vec![], child, |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| {
                // The window takes its size from the content in its flow, and `show_at` adds none.
                Probe::new(&room).id_salt("room").size(rect.size()).show(ui);
                if !craft_ui::testing::is_measuring(ui.ctx()) && discard.take() {
                    // The body is left out of this pass, so its share stays untaken when the pass repeats.
                    routed.set(true);
                    craft_ui::runtime::frame::discard_pass(ui.ctx(), "the trial repeats the pass that routed the wheel");
                    return;
                }
                let props = ContainerProps::new().scroll(Scroll::vertical());
                ScrollPalette { common: Common::new(), props, scroll: Bind::bound(&mut offset) }.id_salt("inner").show_at(ui, rect, |ui, _| {
                    Probe::new(&tall).id_salt("tall").size(Vec2::new(100.0, 2000.0)).show(ui);
                });
            });
        });
        (out, offset.y)
    };
    for _ in 0..4 {
        frame(vec![moved(Pos2::new(20.0, 20.0))]);
    }
    frame(vec![trackpad(-30.0)]);
    let scrolled = frame(vec![]).1;
    assert!(scrolled > 0.0, "the wheel over the window reaches the body inside it");
    for _ in 0..PAST_THE_WAIT {
        frame(vec![]);
    }
    assert!(!frame(vec![]).0.root_repaint.is_zero(), "the main window has settled");
    discard.set(true);
    let (out, _) = frame(vec![trackpad(-30.0)]);
    assert!(routed.get(), "a discard repeated the window's pass that routed the wheel");
    assert!(!out.root_repaint.is_zero(), "the window's own share does not ask the main window for a pass");
}

/// A scrolling container whose position the trial controls.
#[derive(craft_ui::contract::Component)]
#[component(container)]
struct ScrollPalette<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    scroll: Bind<'a, ScrollPos>,
}

impl Component for ScrollPalette<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: ScrollPaletteStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::new(120.0, 60.0))
    }

    fn scroll(&mut self) -> Option<BindMut<'_, ScrollPos>> {
        Some(Bind::reborrow(&mut self.scroll))
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for ScrollPalette<'_> {}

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

/// A command that runs in a popup window of a palette window closes the popup unless its layer keeps open on commands.
#[trial]
fn a_command_in_a_popup_window_closes_it_as_its_layer_says() {
    for closes in [true, false] {
        let windows = on_x11();
        windows.root_info(focus(true));
        windows.child_info(focus(true));
        let overlay = Overlay::menu().dismiss(Dismiss::new().commands(closes));
        let (open, closed, command) = (Cell::new(false), RefCell::new(Vec::new()), Cell::new(false));
        let frame = || {
            let mut is_open = open.get();
            let out = windows.frame(vec![], vec![], |ui| {
                Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| {
                    let props = ContainerProps::new().mount(Mount::Layer(overlay.clone()));
                    Sheet { common: Common::new(), props, open: Some(Bind::bound(&mut is_open)), closed: &closed }.id_salt("sheet").show(
                        ui,
                        |ui, _| {
                            if command.take() {
                                craft_ui::runtime::overlay::close_popups(ui.ctx());
                            }
                        },
                    );
                });
            });
            open.set(is_open);
            out
        };
        let palette = builder_titled(&frame(), "tool").0;
        open.set(true);
        let out = after_frames(3, frame);
        assert!(popup_window(&out, palette).is_some(), "the layer opened in the palette shows in a popup window");
        assert_eq!(*closed.borrow(), [], "nothing closed the layer before the command");
        command.set(true);
        after_frames(3, frame);
        assert!(!command.get(), "the command ran in the popup's own pass");
        assert_eq!(open.get(), !closes, "a layer with commands({closes}) after a command in its window: {:?}", closed.borrow());
    }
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

/// A tool palette with a layer opened from it in a popup window, and a second layer the first one's body may open (a
/// menu unless the trial says otherwise), while the trial moves the focus between the app's windows and another app.
struct PaletteLayer {
    windows: Windows,
    tool: WindowSpec,
    overlay: Overlay,
    open: Cell<bool>,
    closed: RefCell<Vec<CloseReason>>,
    inner: Overlay,
    inner_open: Cell<bool>,
    inner_closed: RefCell<Vec<CloseReason>>,
    control: RefCell<Seen>,
    /// The opacity of the first layer's body in each pass that shows it.
    opacities: RefCell<Vec<f32>>,
    /// Whether the first layer's body shows a tool window titled "inner tool".
    inner_tool: Cell<bool>,
    /// Whether every frame runs its pass a second time.
    twice: Cell<bool>,
    palette: ViewportId,
    popup: ViewportId,
}

impl PaletteLayer {
    /// The palette on `os` with `overlay` open and its window focused.
    fn open(os: Os, overlay: Overlay) -> Self {
        Self::open_in(os, WindowSpec::tool(), overlay)
    }

    /// [`open`](Self::open) with the palette's window opened as `tool` tells.
    fn open_in(os: Os, tool: WindowSpec, overlay: Overlay) -> Self {
        let mut bed = Self::with_the_layer_closed(os, tool, overlay);
        bed.open.set(true);
        bed.popup = popup_window(&bed.frames(3), bed.palette).expect("the layer opened in the palette shows in a popup window");
        bed.focus(bed.popup);
        bed.frames(PAST_THE_WAIT);
        assert_eq!(*bed.closed.borrow(), [], "{os:?}: the layer stays open while its window has the focus");
        bed
    }

    /// The palette on `os`, opened as `tool` tells and focused, before `overlay` opens.
    fn with_the_layer_closed(os: Os, tool: WindowSpec, overlay: Overlay) -> Self {
        let shell = ShellInfo::default().os(os).backend(Backend::X11).caps(Caps::native(os));
        let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
        let mut bed = PaletteLayer {
            windows,
            tool,
            overlay: layer_at_the_menu(overlay),
            open: Cell::new(false),
            closed: RefCell::default(),
            inner: layer_at_the_menu(Overlay::menu()),
            inner_open: Cell::new(false),
            inner_closed: RefCell::default(),
            control: RefCell::default(),
            opacities: RefCell::default(),
            inner_tool: Cell::new(false),
            twice: Cell::new(false),
            palette: ViewportId::ROOT,
            popup: ViewportId::ROOT,
        };
        // `focus` gives each window its own focus. These facts place the palette on the screen.
        bed.windows.child_info(focus(false));
        bed.focus(ViewportId::ROOT);
        bed.palette = builder_titled(&bed.frames(3), "tool").0;
        bed.focus(bed.palette);
        bed.frames(3);
        bed
    }

    /// Gives the focus to `window`; one that is not the app's stands for another app.
    fn focus(&self, window: ViewportId) {
        self.windows.root_info(focus(window == ViewportId::ROOT));
        self.windows.focus(window);
    }

    fn leave_the_app(&self) {
        self.focus(ViewportId::from_hash_of("another app"));
    }

    /// Opens the second layer from the first one's body, focuses its popup window and returns it.
    fn open_inner(&self) -> ViewportId {
        self.inner_open.set(true);
        let out = self.frames(3);
        let inner = out.builders.iter().map(|(id, _)| *id).find(|id| ![ViewportId::ROOT, self.palette, self.popup].contains(id));
        let inner = inner.expect("the second layer shows in a popup window of its own");
        self.focus(inner);
        self.frames(PAST_THE_WAIT);
        assert_eq!((self.closed.borrow().len(), self.inner_closed.borrow().len()), (0, 0), "both stay open while the second has the focus");
        inner
    }

    fn frame(&self, root: Vec<Event>) -> Out {
        let (mut open, mut inner_open) = (self.open.get(), self.inner_open.get());
        let mut again = self.twice.get();
        let out = self.windows.frame(root, vec![], |ui| {
            if std::mem::take(&mut again) {
                craft_ui::runtime::frame::discard_pass(ui.ctx(), "test");
            }
            Palette::new("tool", Some(self.tool.clone())).show(ui, |ui, _| {
                let props = ContainerProps::new().mount(Mount::Layer(self.overlay.clone()));
                let layer = Sheet { common: Common::new(), props, open: Some(Bind::bound(&mut open)), closed: &self.closed };
                layer.id_salt("layer").show(ui, |ui, _| {
                    if !ui.is_sizing_pass() {
                        self.opacities.borrow_mut().push(ui.opacity());
                    }
                    Probe::new(&self.control).show(ui);
                    let props = ContainerProps::new().mount(Mount::Layer(self.inner.clone()));
                    let inner = Sheet { common: Common::new(), props, open: Some(Bind::bound(&mut inner_open)), closed: &self.inner_closed };
                    inner.id_salt("inner").show(ui, |_, _| {});
                    if self.inner_tool.get() {
                        Palette::new("inner tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
                    }
                });
            });
        });
        self.open.set(open);
        self.inner_open.set(inner_open);
        out
    }

    fn frames(&self, count: usize) -> Out {
        after_frames(count, || self.frame(vec![]))
    }

    /// The levels `window` is sent in the next `count` frames, each with the frame that sent it.
    fn levels_sent(&self, count: usize) -> Vec<(usize, ViewportId, egui::WindowLevel)> {
        let sent = |at| {
            let commands = self.frame(vec![]).commands;
            commands.into_iter().filter_map(move |(id, command)| match command {
                ViewportCommand::WindowLevel(level) => Some((at, id, level)),
                _ => None,
            })
        };
        (0..count).flat_map(sent).collect()
    }
}

/// On Windows a layer in a popup window of a palette shows whole from its first pass and goes at once, as a partly
/// transparent window does not blend with the desktop there. It fades on another platform, and so does a layer on Windows
/// that covers the palette's own window.
#[trial]
fn a_popup_window_of_a_palette_does_not_fade_on_windows() {
    let cases = [
        (Os::Windows, Overlay::tooltip(), false),
        (Os::Windows, Overlay::popover(), false),
        (Os::Windows, Overlay::full_window(FocusPolicy::DIALOG), true),
        (Os::Linux, Overlay::tooltip(), true),
    ];
    for (os, overlay, fades) in cases {
        let what = format!("{os:?}, {:?}", overlay.rank);
        let bed = PaletteLayer::with_the_layer_closed(os, WindowSpec::tool(), overlay);
        let partial = |opacities: &[f32]| opacities.iter().any(|opacity| (0.01..0.99).contains(opacity));
        // The first opening of a layer starts at its end, so the second one is looked at.
        for open in [true, false] {
            bed.open.set(open);
            bed.frames(PAST_THE_WAIT);
        }
        bed.opacities.take();
        bed.open.set(true);
        bed.frames(PAST_THE_WAIT);
        let opening = bed.opacities.take();
        assert!(opening.last().is_some_and(|opacity| *opacity > 0.99), "{what}: the layer shows: {opening:?}");
        assert_eq!(partial(&opening), fades, "{what}: opening: {opening:?}");
        bed.open.set(false);
        bed.frames(PAST_THE_WAIT);
        let closing = bed.opacities.take();
        assert_eq!(partial(&closing), fades, "{what}: closing: {closing:?}");
        assert!(fades || closing.is_empty(), "{what}: the layer goes at once: {closing:?}");
    }
}

/// The tooltip of a control in a palette goes in the frame the pointer leaves the control on Windows, where its window
/// cannot fade, and fades out on another platform.
#[trial]
fn a_tooltips_window_goes_with_the_pointer_on_windows() {
    use craft_ui::contract::tooltip::{DELAY, attach};
    for (os, fades) in [(Os::Windows, false), (Os::Linux, true)] {
        let shell = ShellInfo::default().os(os).backend(Backend::X11).caps(Caps::native(os));
        let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
        windows.root_info(focus(false));
        windows.child_info(focus(true));
        let control = Cell::new(Rect::NOTHING);
        let tooltip = craft_ui::contract::Tooltip::from("Hint");
        let frame = |events| {
            windows.frame(vec![], events, |ui| {
                Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| {
                    let response = ui.allocate_response(Vec2::splat(20.0), egui::Sense::hover());
                    control.set(response.rect);
                    attach(&response, &tooltip);
                });
            })
        };
        let shows = |out: &Out| out.texts.iter().flat_map(|(_, texts)| texts).any(|text| text.text == "Hint");
        after_frames(3, || frame(vec![]));
        frame(vec![moved(control.get().center())]);
        // The kit runs sixty frames a second.
        let rest = (DELAY * 60.0) as usize + PAST_THE_WAIT;
        assert!(shows(&after_frames(rest, || frame(vec![]))), "{os:?}: a rest shows the tooltip");
        let left = control.get().max + Vec2::splat(100.0);
        assert_eq!(shows(&frame(vec![moved(left)])), fades, "{os:?}: whether the tooltip still shows as the pointer leaves");
        assert!(!shows(&after_frames(PAST_THE_WAIT, || frame(vec![]))), "{os:?}: the tooltip is gone in the end");
    }
}

/// A popover opened from a palette stays open while the user works in another app, and is still open when the app gets
/// the focus back. A press in the main window then closes it.
#[trial]
fn a_popover_of_a_palette_stays_open_while_the_app_is_inactive() {
    for os in [Os::Windows, Os::Linux, Os::Mac] {
        let bed = PaletteLayer::open(os, Overlay::popover());
        bed.leave_the_app();
        let away = bed.frames(PAST_THE_WAIT);
        assert_eq!(*bed.closed.borrow(), [], "{os:?}: the app losing the focus closes no popover");
        assert_eq!(popup_window(&away, bed.palette), Some(bed.popup), "{os:?}: the popover's window stays with its palette");
        assert_eq!(focus_requests(&away, bed.palette), 0, "{os:?}: the inactive app asks for no focus");
        bed.focus(ViewportId::ROOT);
        let back = bed.frames(PAST_THE_WAIT);
        assert_eq!(*bed.closed.borrow(), [], "{os:?}: the app getting the focus back closes no popover");
        assert_eq!(popup_window(&back, bed.palette), Some(bed.popup), "{os:?}: the popover is there on return");
        let at = Pos2::new(250.0, 250.0);
        bed.frame(vec![moved(at)]);
        bed.frame(vec![press(at), release(at)]);
        bed.frames(2);
        assert_eq!(*bed.closed.borrow(), [CloseReason::Outside], "{os:?}: a press in the main window closes the popover");
    }
}

/// A menu and a list of choices opened from a palette close when the user switches to another app, as system menus do.
#[trial]
fn a_menu_of_a_palette_closes_when_the_app_loses_the_focus() {
    for overlay in [Overlay::menu(), Overlay::dropdown().dismiss(Dismiss::new())] {
        let keys = overlay.keys;
        let bed = PaletteLayer::open(Os::Windows, overlay);
        bed.leave_the_app();
        bed.frames(PAST_THE_WAIT);
        assert_eq!(*bed.closed.borrow(), [CloseReason::Outside], "{keys:?}: the app losing the focus closes the layer");
    }
}

/// Opens `overlay` from a palette on `os`, gives its new popup window the focus for a frame, then runs `away` frames in
/// which no window of the app has the focus. Returns the bed with the focus still away.
fn opened_then_without_focus(os: Os, overlay: Overlay, away: usize) -> PaletteLayer {
    let mut bed = PaletteLayer::with_the_layer_closed(os, WindowSpec::tool(), overlay);
    bed.open.set(true);
    bed.popup = popup_window(&bed.frame(vec![]), bed.palette).expect("the layer opened in the palette shows in a popup window");
    bed.focus(bed.popup);
    bed.frame(vec![]);
    bed.leave_the_app();
    bed.frames(away);
    bed
}

/// A menu or a list of choices whose new window has the focus, loses it for a moment and gets it back, or gives it back
/// to the palette, stays open: the focus settles among the app's windows, and the user went nowhere.
#[trial]
fn a_menu_of_a_palette_stays_open_while_the_focus_settles_after_it_opens() {
    for os in [Os::Windows, Os::Linux, Os::Mac] {
        for overlay in [Overlay::menu(), Overlay::dropdown().dismiss(Dismiss::new())] {
            let keys = overlay.keys;
            for to_the_palette in [false, true] {
                let bed = opened_then_without_focus(os, overlay.clone(), 2);
                bed.focus(if to_the_palette { bed.palette } else { bed.popup });
                let out = bed.frames(PAST_THE_WAIT);
                assert_eq!(*bed.closed.borrow(), [], "{os:?} {keys:?}, to the palette: {to_the_palette}: no rule closes the layer");
                assert_eq!(popup_window(&out, bed.palette), Some(bed.popup), "{os:?} {keys:?}: its window shows");
            }
        }
    }
}

/// A menu or a list of choices closes when the user switches to another app right after it opened: the focus that stays
/// away past the wait closes it.
#[trial]
fn a_menu_of_a_palette_closes_when_the_app_loses_the_focus_right_after_it_opens() {
    for overlay in [Overlay::menu(), Overlay::dropdown().dismiss(Dismiss::new())] {
        let keys = overlay.keys;
        let bed = opened_then_without_focus(Os::Windows, overlay, PAST_THE_WAIT);
        assert_eq!(*bed.closed.borrow(), [CloseReason::Outside], "{keys:?}: the app losing the focus closes the layer");
    }
}

/// A menu opened from inside a palette's popover closes with the app's focus and leaves the popover open.
#[trial]
fn a_menu_in_a_palettes_popover_closes_alone_when_the_app_loses_the_focus() {
    let bed = PaletteLayer::open(Os::Windows, Overlay::popover());
    bed.open_inner();
    bed.leave_the_app();
    bed.frames(PAST_THE_WAIT);
    assert_eq!(*bed.inner_closed.borrow(), [CloseReason::Outside], "the menu closes");
    assert_eq!(*bed.closed.borrow(), [], "the popover stays open");
}

/// The window of a layer that leaves the focus on its opener opens without the system's focus on every system, so the
/// palette types on. A menu's window takes it.
#[trial]
fn a_list_of_choices_opens_without_taking_the_palettes_focus() {
    for os in EVERY_OS {
        for (overlay, takes) in [(Overlay::dropdown().dismiss(Dismiss::new()), false), (Overlay::menu(), true)] {
            let keys = overlay.keys;
            let bed = PaletteLayer::with_the_layer_closed(os, WindowSpec::tool(), overlay);
            bed.open.set(true);
            let mut commands = Vec::new();
            let mut opened = None;
            for _ in 0..PAST_THE_WAIT {
                let out = bed.frame(vec![]);
                if let Some(popup) = popup_window(&out, bed.palette) {
                    let active = out.builders.iter().find(|(id, _)| *id == popup).and_then(|(_, builder)| builder.active);
                    opened.get_or_insert((popup, active));
                }
                commands.extend(out.commands);
            }
            let (popup, active) = opened.expect("the layer opened in the palette shows in a popup window");
            // A window whose builder names no choice opens active, and macOS makes one active that a command shows.
            let shown = os == Os::Mac && commands.contains(&(popup, ViewportCommand::Visible(true)));
            assert_eq!(active.unwrap_or(true) || shown, takes, "{os:?} {keys:?}: whether its window takes the focus");
        }
    }
}

/// A press in the window of a list of choices moves the system's focus from the palette to it, by way of frames in which
/// no window of the app has it. The list stays open, and the palette asks for the focus once.
#[trial]
fn a_list_of_choices_stays_open_while_a_press_brings_its_window_the_focus() {
    for os in EVERY_OS {
        let mut bed = PaletteLayer::with_the_layer_closed(os, WindowSpec::tool(), Overlay::dropdown().dismiss(Dismiss::new()));
        bed.open.set(true);
        bed.popup = popup_window(&bed.frames(PAST_THE_WAIT), bed.palette).expect("the layer opened in the palette shows in a popup window");
        bed.leave_the_app();
        bed.frames(2);
        bed.focus(bed.popup);
        let asked: usize = (0..PAST_THE_WAIT).map(|_| focus_requests(&bed.frame(vec![]), bed.palette)).sum();
        assert_eq!((asked, bed.closed.borrow().as_slice()), (1, [].as_slice()), "{os:?}: the focus requests of the palette and the closes");
    }
}

/// On Windows the palette owns the window of a layer that stays open while the app is inactive, and the window stands as
/// an ordinary one throughout: Windows keeps it above the palette, behind the other app's windows. A menu closes then
/// and has no owner.
#[trial]
fn a_windows_palette_owns_the_popups_that_stay_open_while_the_app_is_inactive() {
    let kept_open = Overlay::menu().dismiss(Dismiss::new().outside(Outside::Keep));
    for (overlay, stays) in [(Overlay::popover(), true), (kept_open, true), (Overlay::menu(), false)] {
        let keys = overlay.keys;
        let bed = PaletteLayer::open(Os::Windows, overlay);
        let builder = |out: &Out| out.builders.iter().find(|(id, _)| *id == bed.popup).map(|(_, builder)| (builder.owner, builder.window_level));
        let owned = Some((Some(bed.palette), Some(egui::WindowLevel::Normal)));
        let active = builder(&bed.frames(1));
        assert_eq!(active == owned, stays, "{keys:?}: the active app's popup: {active:?}");
        if stays {
            bed.leave_the_app();
            assert_eq!(builder(&bed.frames(PAST_THE_WAIT)), owned, "{keys:?}: the inactive app's popup keeps its owner and level");
        } else {
            assert_eq!(active.and_then(|(owner, _)| owner), None, "a menu's window has no owner");
        }
    }
}

/// On X11 each persistent child popup keeps its immediate owner while another app has focus.
#[trial]
fn x11_persistent_popups_stay_above_their_immediate_palette_or_popup_owner() {
    let mut bed = PaletteLayer::open(Os::Linux, Overlay::popover());
    bed.windows.child_info(x11_info(300.0, false));
    bed.windows.own_info(bed.popup, x11_info(300.0, true));
    own_windows_on_x11(&bed.windows.ctx);
    bed.frames(PAST_THE_WAIT);
    bed.inner = layer_at_the_menu(Overlay::popover());
    let inner = bed.open_inner();
    let placement = |out: &Out, id| out.builders.iter().find(|(window, _)| *window == id).map(|(_, builder)| (builder.owner, builder.window_level));
    let active = bed.frames(PAST_THE_WAIT);
    let top = Some(egui::WindowLevel::AlwaysOnTop);
    assert_eq!(placement(&active, bed.popup), Some((Some(bed.palette), top)));
    assert_eq!(placement(&active, inner), Some((Some(bed.popup), top)));

    bed.leave_the_app();
    let away = bed.frames(PAST_THE_WAIT);
    let normal = Some(egui::WindowLevel::Normal);
    assert_eq!(placement(&away, bed.palette), Some((Some(ViewportId::ROOT), normal)));
    assert_eq!(placement(&away, bed.popup), Some((Some(bed.palette), normal)));
    assert_eq!(placement(&away, inner), Some((Some(bed.popup), normal)));
    assert!(bed.closed.borrow().is_empty() && bed.inner_closed.borrow().is_empty());
}

/// On Windows a tooltip of an owned palette has no owner, and neither has the popover of a palette without one: the
/// palette changes its level with the app's focus, and its popover follows a frame later.
#[trial]
fn a_windows_popup_that_takes_no_pointer_or_hangs_from_an_unowned_palette_has_no_owner() {
    let builder = |bed: &PaletteLayer, out: &Out, window| {
        let found = out.builders.iter().find(|(id, _)| *id == window).map(|(_, builder)| (builder.owner, builder.window_level));
        found.unwrap_or_else(|| panic!("{window:?} shows beside {:?}", bed.palette))
    };
    let tooltip = PaletteLayer::open(Os::Windows, Overlay::tooltip());
    assert_eq!(builder(&tooltip, &tooltip.frames(1), tooltip.popup), (None, Some(egui::WindowLevel::AlwaysOnTop)), "the tooltip");

    let bed = PaletteLayer::open_in(Os::Windows, WindowSpec::tool().owned(false), Overlay::popover());
    assert_eq!(builder(&bed, &bed.frames(1), bed.popup), (None, Some(egui::WindowLevel::AlwaysOnTop)), "the active app's popover");
    bed.leave_the_app();
    let sent: Vec<_> = bed.levels_sent(PAST_THE_WAIT).into_iter().map(|(_, window, level)| (window, level)).collect();
    let below = egui::WindowLevel::AlwaysOnBottom;
    assert_eq!(sent, [(bed.palette, below), (bed.popup, below)], "the popover goes behind the other app after its palette");
}

/// The focus that leaves the app and is back in the next frame takes the palette down and up again. Its popover goes
/// the same way a frame behind it, so it ends above the palette.
#[trial]
fn a_popover_ends_above_its_palette_when_the_focus_is_back_at_once() {
    let bed = PaletteLayer::open(Os::Linux, Overlay::popover());
    bed.leave_the_app();
    bed.frame(vec![]);
    bed.focus(bed.popup);
    let sent = bed.levels_sent(PAST_THE_WAIT);
    let of = |window| sent.iter().filter(|(_, id, _)| *id == window).map(|(at, _, level)| (*at, *level)).collect::<Vec<_>>();
    let (below, top) = (egui::WindowLevel::AlwaysOnBottom, egui::WindowLevel::AlwaysOnTop);
    let [(down, one), (up, other)] = of(bed.palette)[..] else { panic!("the palette goes down and up: {sent:?}") };
    assert_eq!((one, other), (below, top), "the palette goes down and up: {sent:?}");
    assert_eq!(of(bed.popup), [(down + 1, below), (up + 1, top)], "the popover follows a frame behind: {sent:?}");
    assert!(bed.windows.in_front(bed.popup, bed.palette), "the popover ends above its palette");
}

/// A list or a popover opened from a palette before the palette's window got the focus is in front of the palette again
/// once the focus arrives and brings the palette forward. The window system keeps no order between the two there.
#[trial]
fn a_layer_comes_in_front_of_a_palette_that_takes_the_focus_after_it_opened() {
    for os in [Os::Linux, Os::Mac] {
        for overlay in [Overlay::dropdown().dismiss(Dismiss::new()), Overlay::popover().dismiss(Dismiss::new())] {
            let keys = overlay.keys;
            let mut bed = PaletteLayer::with_the_layer_closed(os, WindowSpec::tool(), overlay);
            bed.focus(ViewportId::ROOT);
            bed.frames(3);
            bed.open.set(true);
            bed.popup = popup_window(&bed.frames(2), bed.palette).expect("the layer opened in the palette shows in a popup window");
            bed.focus(bed.palette);
            assert!(bed.windows.in_front(bed.palette, bed.popup), "{os:?} {keys:?}: the focus brings the palette forward");
            let frames: Vec<Out> = (0..PAST_THE_WAIT).map(|_| bed.frame(vec![])).collect();
            assert_eq!(*bed.closed.borrow(), [], "{os:?} {keys:?}: the layer stays open");
            assert!(bed.windows.in_front(bed.popup, bed.palette), "{os:?} {keys:?}: the layer is in front again");
            // On macOS AppKit puts it there; elsewhere it leaves its level and comes back to it.
            let levels = frames.iter().flat_map(|out| &out.commands).filter(|(_, command)| matches!(command, ViewportCommand::WindowLevel(_)));
            let sent: Vec<ViewportId> = levels.map(|(window, _)| *window).collect();
            assert_eq!(sent, vec![bed.popup; if os == Os::Mac { 0 } else { 2 }], "{os:?} {keys:?}: only the layer's window changes its level");
            let raises = |window| frames.iter().map(|out| out.raises(window)).sum::<usize>();
            assert_eq!((raises(bed.popup), raises(bed.palette)), (1, 0), "{os:?} {keys:?}: only the layer's window comes in front, once");
        }
    }
}

/// A press on a palette that has the focus already brings the palette forward too: a popover that a press outside keeps
/// open comes in front of it again, and so does a menu opened from the popover, above the popover.
#[trial]
fn the_layers_of_a_palette_come_in_front_of_it_again_after_a_press_or_the_focus() {
    let keep = Dismiss::new().outside(Outside::Keep);
    let bed = PaletteLayer::open(Os::Mac, Overlay::popover().dismiss(keep));
    bed.focus(bed.palette);
    bed.frames(PAST_THE_WAIT);
    bed.focus(bed.palette);
    assert!(bed.windows.in_front(bed.palette, bed.popup), "the press brings the palette forward");
    bed.windows.send(bed.palette, vec![press(Pos2::new(5.0, 5.0)), release(Pos2::new(5.0, 5.0))]);
    bed.frames(PAST_THE_WAIT);
    assert_eq!(*bed.closed.borrow(), [], "a press outside keeps the popover open");
    assert!(bed.windows.in_front(bed.popup, bed.palette), "the popover is in front after the press");

    let mut bed = PaletteLayer::open(Os::Mac, Overlay::popover().dismiss(keep));
    bed.inner = layer_at_the_menu(Overlay::menu());
    let inner = bed.open_inner();
    bed.focus(bed.palette);
    bed.frames(PAST_THE_WAIT);
    assert_eq!((bed.closed.borrow().len(), bed.inner_closed.borrow().len()), (0, 0), "both layers stay open");
    assert!(bed.windows.in_front(bed.popup, bed.palette), "the popover is in front of the palette");
    assert!(bed.windows.in_front(inner, bed.popup), "the menu is in front of the popover");
}

/// A tool window shown from inside a palette's popover stays above the popover when both come in front of the palette
/// again.
#[trial]
fn a_tool_window_in_a_palettes_popover_stays_above_it_after_the_palette_takes_the_focus() {
    let bed = PaletteLayer::open(Os::Linux, Overlay::popover().dismiss(Dismiss::new()));
    bed.inner_tool.set(true);
    let tool = builder_titled(&bed.frames(PAST_THE_WAIT), "inner tool").0;
    bed.focus(bed.palette);
    bed.frames(PAST_THE_WAIT);
    assert_eq!(*bed.closed.borrow(), [], "the popover is open");
    assert!(bed.windows.in_front(bed.popup, bed.palette), "the popover is in front of the palette");
    assert!(bed.windows.in_front(tool, bed.popup), "the tool window is in front of the popover");
}

/// Shows a popover that stays open on a press outside.
fn show_kept_popover(ui: &mut egui::Ui, name: &'static str, mut open: bool, closed: &RefCell<Vec<CloseReason>>) {
    let overlay = layer_at_the_menu(Overlay::popover().dismiss(Dismiss::new().outside(Outside::Keep)));
    let props = ContainerProps::new().mount(Mount::Layer(overlay));
    let layer = Sheet { common: Common::new(), props, open: Some(Bind::bound(&mut open)), closed };
    layer.id_salt(name).show(ui, |_, _| {});
}

/// Two popovers of one palette keep their order when they come in front of the palette again: the one that opened last is
/// above the other after the press that opened it, and after a later press on the palette.
#[trial]
fn the_popovers_of_a_palette_keep_their_order_after_a_press_on_the_palette() {
    let windows = on_x11();
    windows.child_info(focus(false));
    windows.root_info(focus(false));
    let closed = RefCell::default();
    let frame = |second: bool| {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| {
                show_kept_popover(ui, "first", true, &closed);
                show_kept_popover(ui, "second", second, &closed);
            });
        })
    };
    let press_on = |palette| {
        windows.focus(palette);
        windows.send(palette, vec![press(Pos2::new(5.0, 5.0)), release(Pos2::new(5.0, 5.0))]);
    };
    let palette = builder_titled(&frame(false), "tool").0;
    windows.focus(palette);
    let first = popup_window(&after_frames(PAST_THE_WAIT, || frame(false)), palette).expect("the first popover shows in a window");
    press_on(palette);
    let out = after_frames(PAST_THE_WAIT, || frame(true));
    let second = out.builders.iter().map(|(id, _)| *id).find(|id| ![ViewportId::ROOT, palette, first].contains(id));
    let second = second.expect("the second popover shows in a window");
    let in_order = || windows.in_front(first, palette) && windows.in_front(second, first);
    assert!(in_order(), "the second popover is above the first after the press that opened it");
    press_on(palette);
    after_frames(PAST_THE_WAIT, || frame(true));
    assert!(in_order(), "both are in front of the palette in the same order after another press");
    windows.focus(first);
    after_frames(PAST_THE_WAIT, || frame(true));
    assert!(windows.in_front(first, second), "a click on the first popover brings it above the second");
    press_on(palette);
    after_frames(PAST_THE_WAIT, || frame(true));
    assert!(windows.in_front(second, palette) && windows.in_front(first, second), "a press on the palette keeps that order");
}

/// Both palettes' popovers keep their order above their own palette when the app regains focus and they take their
/// topmost level again.
#[trial]
fn each_palettes_popovers_keep_their_order_when_the_app_regains_focus() {
    let windows = on_x11();
    windows.child_info(focus(false));
    windows.root_info(focus(true));
    let closed = RefCell::default();
    let titles = ["tool", "other"];
    let frame = |open: usize| {
        windows.frame(vec![], vec![], |ui| {
            for (index, title) in titles.into_iter().enumerate() {
                Palette::new(title, Some(WindowSpec::tool())).show(ui, |ui, _| {
                    show_kept_popover(ui, "first", open > 2 * index, &closed);
                    show_kept_popover(ui, "second", open > 2 * index + 1, &closed);
                });
            }
        })
    };
    let out = after_frames(PAST_THE_WAIT, || frame(0));
    let palettes = titles.map(|title| builder_titled(&out, title).0);
    let mut popovers = Vec::new();
    for open in 1..=4 {
        let out = after_frames(PAST_THE_WAIT, || frame(open));
        let popup = out.builders.iter().map(|(id, _)| *id).find(|id| *id != ViewportId::ROOT && !palettes.contains(id) && !popovers.contains(id));
        popovers.push(popup.expect("the next popover shows in a window"));
    }
    let check_order = |when| {
        for (palette, pair) in palettes.into_iter().zip(popovers.as_chunks::<2>().0) {
            assert!(windows.in_front(pair[0], palette) && windows.in_front(pair[1], pair[0]), "{when}: both popovers are in order above {palette:?}");
        }
    };
    check_order("before leaving the app");
    windows.root_info(focus(false));
    windows.focus(ViewportId::from_hash_of("another app"));
    after_frames(PAST_THE_WAIT, || frame(4));
    windows.root_info(focus(true));
    windows.focus(ViewportId::ROOT);
    after_frames(PAST_THE_WAIT, || frame(4));
    assert!(closed.borrow().is_empty(), "the popovers stay open");
    check_order("after returning to the app");
}

/// The popover of a palette the user leaves for another topmost window stays behind that window. It comes forward when
/// the user returns to its palette. The change of focus can reach the app in the same root frame as the palette press.
#[trial]
fn a_covered_popover_stays_behind_the_window_the_user_turned_to() {
    for direct in [false, true] {
        for same_frame in [false, true] {
            check_covered_popover(direct, same_frame);
        }
    }
}

fn check_covered_popover(direct: bool, same_frame: bool) {
    let windows = on_x11();
    windows.child_info(focus(false));
    windows.root_info(focus(false));
    let closed = RefCell::default();
    let egui_window = ViewportId::from_hash_of("other topmost window");
    let frame = |open: bool| {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| {
                show_kept_popover(ui, "layer", open, &closed);
            });
            if direct {
                let builder = ViewportBuilder::default().with_window_level(egui::WindowLevel::AlwaysOnTop);
                ui.ctx().show_viewport_immediate(egui_window, builder, |_, _| {});
            } else {
                Palette::new("other", Some(WindowSpec::tool())).show(ui, |_, _| {});
            }
        })
    };
    let out = frame(false);
    let tool = builder_titled(&out, "tool").0;
    let other = if direct { egui_window } else { builder_titled(&out, "other").0 };
    windows.focus(tool);
    let out = after_frames(PAST_THE_WAIT, || frame(true));
    let popover = out.builders.iter().map(|(id, _)| *id).find(|id| ![ViewportId::ROOT, tool, other].contains(id));
    let popover = popover.expect("the popover shows in a window");
    windows.focus(popover);
    after_frames(PAST_THE_WAIT, || frame(true));
    windows.focus(tool);
    assert!(windows.in_front(tool, popover), "direct {direct}, same frame {same_frame}: the palette covers the popover");
    if same_frame {
        windows.send(tool, vec![press(Pos2::new(5.0, 5.0)), release(Pos2::new(5.0, 5.0))]);
    } else {
        frame(true);
    }
    windows.focus(other);
    after_frames(PAST_THE_WAIT, || frame(true));
    assert!(windows.in_front(other, popover), "direct {direct}, same frame {same_frame}: the window the user turned to is in front");
    windows.focus(tool);
    after_frames(PAST_THE_WAIT, || frame(true));
    assert!(windows.in_front(popover, tool), "direct {direct}, same frame {same_frame}: the popover is in front of its palette on return");
}

/// A window that opens with the focus while a palette's popover waits to come forward stays in front of the popover.
#[trial]
fn a_covered_popover_stays_behind_a_window_that_opens_with_the_focus() {
    let windows = on_x11();
    windows.child_info(focus(false));
    windows.root_info(focus(false));
    let closed = RefCell::default();
    let opened = ViewportId::from_hash_of("opened topmost window");
    let frame = |other: bool| {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| show_kept_popover(ui, "layer", true, &closed));
            if other {
                let builder = ViewportBuilder::default().with_window_level(egui::WindowLevel::AlwaysOnTop);
                ui.ctx().show_viewport_immediate(opened, builder, |_, _| {});
            }
        })
    };
    let out = after_frames(PAST_THE_WAIT, || frame(false));
    let tool = builder_titled(&out, "tool").0;
    let popover = popup_window(&out, tool).expect("the popover shows in a window");
    windows.focus(tool);
    frame(false);
    windows.focus(opened);
    after_frames(PAST_THE_WAIT, || frame(true));
    assert!(windows.in_front(opened, popover), "the window that opened is in front");
}

/// A press on a palette that only closes a menu still puts the palette over a popover that stays open, and the popover
/// comes in front again.
#[trial]
fn a_popover_comes_in_front_of_its_palette_after_a_press_that_closes_a_menu() {
    let windows = on_x11();
    windows.child_info(focus(false));
    windows.root_info(focus(false));
    let (closed, menu_closed) = (RefCell::default(), RefCell::<Vec<CloseReason>>::default());
    let frame = |menu: bool| {
        let mut menu = menu && menu_closed.borrow().is_empty();
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| {
                show_kept_popover(ui, "popover", true, &closed);
                let layer = Sheet { common: Common::new(), props: menu_layer(), open: Some(Bind::bound(&mut menu)), closed: &menu_closed };
                layer.id_salt("menu").show(ui, |_, _| {});
            });
        })
    };
    let palette = builder_titled(&frame(false), "tool").0;
    windows.focus(palette);
    let popover = popup_window(&after_frames(PAST_THE_WAIT, || frame(false)), palette).expect("the popover shows in a window");
    after_frames(PAST_THE_WAIT, || frame(true));
    windows.focus(palette);
    assert!(windows.in_front(palette, popover), "the press brings the palette forward");
    windows.send(palette, vec![press(Pos2::new(5.0, 5.0)), release(Pos2::new(5.0, 5.0))]);
    after_frames(PAST_THE_WAIT, || frame(true));
    assert_eq!(menu_closed.borrow().len(), 1, "the press closes the menu");
    assert_eq!(*closed.borrow(), [], "the popover stays open");
    assert!(windows.in_front(popover, palette), "the popover is in front after the press");
}

/// No window of a palette's layer is raised where it stays above the palette: on Windows a popover is owned by the
/// palette, and a list stands at a higher level. While another app is in front, none is raised either.
#[trial]
fn a_layer_that_stays_above_its_palette_or_behind_another_app_is_not_raised() {
    for overlay in [Overlay::dropdown().dismiss(Dismiss::new()), Overlay::popover().dismiss(Dismiss::new())] {
        let bed = PaletteLayer::open(Os::Windows, overlay);
        bed.focus(bed.palette);
        assert_eq!(bed.levels_sent(PAST_THE_WAIT), [], "the window system keeps the layer above its palette");
    }

    let bed = PaletteLayer::open(Os::Linux, Overlay::popover().dismiss(Dismiss::new().outside(Outside::Keep)));
    bed.leave_the_app();
    bed.frames(PAST_THE_WAIT);
    bed.windows.send(bed.palette, vec![press(Pos2::new(5.0, 5.0)), release(Pos2::new(5.0, 5.0))]);
    assert_eq!(bed.levels_sent(PAST_THE_WAIT), [], "no window comes in front of the other app");
}

/// Where no window system keeps a popover above its palette, the popover's window takes each new level in a later frame
/// than the palette's: commands of one frame reach the windows in no set order, and the last to take a level is in front.
/// A frame that runs its pass twice is still one frame: the popover doesn't follow in the second pass.
#[trial]
fn a_popover_takes_its_level_after_its_palette_as_the_app_loses_and_regains_the_focus() {
    let (below, plain) = (egui::WindowLevel::AlwaysOnBottom, egui::WindowLevel::Normal);
    for (os, inactive, twice) in [(Os::Linux, below, false), (Os::Linux, below, true), (Os::Mac, plain, false), (Os::Mac, plain, true)] {
        let bed = PaletteLayer::open(os, Overlay::popover());
        let follows = |level: egui::WindowLevel| {
            // The windows report the new focus in this frame, and the palette takes the level in the next one's first pass.
            bed.twice.set(false);
            assert_eq!(bed.levels_sent(1), [], "{os:?}: no window changes level before the focus is known");
            bed.twice.set(twice);
            let sent = bed.levels_sent(PAST_THE_WAIT);
            let [(first, palette, one), (second, popup, other)] = sent[..] else { panic!("{os:?}: each window takes one level: {sent:?}") };
            assert_eq!((palette, popup), (bed.palette, bed.popup), "{os:?}: the palette leads: {sent:?}");
            assert_eq!((one, other), (level, level), "{os:?}: both take the level");
            assert!(first < second, "{os:?}: the popover follows in a later frame: {sent:?}");
        };
        bed.leave_the_app();
        follows(inactive);
        bed.focus(bed.popup);
        follows(egui::WindowLevel::AlwaysOnTop);
        assert!(bed.windows.in_front(bed.popup, bed.palette), "{os:?}: the popover stands above its palette on return");
    }
}

/// A popover that a modal lowered never comes above the modal's window as the user leaves the app and returns: it takes
/// no topmost level on the way, and on return it is lowered with its palette, before the modal's window is raised.
#[trial]
fn a_popover_under_a_modal_stays_lowered_as_the_app_loses_and_regains_the_focus() {
    let bed = PaletteLayer::open(Os::Linux, Overlay::popover().dismiss(Dismiss::new().modal(false)));
    bed.windows.app_modal(Some(ViewportId::ROOT));
    bed.focus(ViewportId::ROOT);
    let lowered = bed.levels_sent(PAST_THE_WAIT);
    let popup = |sent: &[(usize, ViewportId, egui::WindowLevel)]| {
        sent.iter().filter(|(_, id, _)| *id == bed.popup).map(|(at, _, level)| (*at, *level)).collect::<Vec<_>>()
    };
    assert!(matches!(popup(&lowered)[..], [(_, egui::WindowLevel::Normal)]), "the modal lowers the popover: {lowered:?}");
    bed.leave_the_app();
    let away = bed.levels_sent(PAST_THE_WAIT);
    assert!(matches!(popup(&away)[..], [(_, egui::WindowLevel::AlwaysOnBottom)]), "the popover goes behind the other app at once: {away:?}");
    bed.focus(ViewportId::ROOT);
    let back = bed.levels_sent(PAST_THE_WAIT);
    let palette = back.iter().find(|(_, id, _)| *id == bed.palette).map(|(at, _, level)| (*at, *level));
    assert_eq!(popup(&back).first().copied(), palette, "the popover is lowered in its palette's frame: {back:?}");
}

/// A popover opened from a palette's popover takes each new level a frame after the popover it hangs from, and the frame
/// it waits for comes without any input.
#[trial]
fn a_popover_in_a_palettes_popover_asks_for_the_frame_it_takes_its_level_in() {
    let mut bed = PaletteLayer::open(Os::Linux, Overlay::popover());
    bed.inner = layer_at_the_menu(Overlay::popover());
    let inner = bed.open_inner();
    bed.leave_the_app();
    let level = |out: &Out, window| out.builders.iter().find(|(id, _)| *id == window).and_then(|(_, builder)| builder.window_level);
    let below = Some(egui::WindowLevel::AlwaysOnBottom);
    let waits = (0..PAST_THE_WAIT).map(|_| bed.frame(vec![])).find(|out| level(out, bed.popup) == below).expect("the outer popover follows");
    assert_eq!(level(&waits, inner), Some(egui::WindowLevel::AlwaysOnTop), "the inner popover waits for the outer one");
    assert_eq!(waits.root_repaint, std::time::Duration::ZERO, "the root runs again at once");
    assert_eq!(level(&bed.frame(vec![]), inner), below, "the inner popover follows in the next frame");
}

/// A layer opened from a popover in the frame the popover still waits for its palette's level comes up once, after the
/// popover, and does not go down again.
#[trial]
fn a_layer_opened_while_its_popover_waits_for_a_level_comes_up_once_above_it() {
    let mut bed = PaletteLayer::open(Os::Linux, Overlay::popover());
    bed.inner = layer_at_the_menu(Overlay::popover());
    bed.leave_the_app();
    bed.frames(PAST_THE_WAIT);
    bed.focus(bed.popup);
    bed.frame(vec![]);
    bed.inner_open.set(true);
    let mut levels = Vec::new();
    for _ in 0..PAST_THE_WAIT {
        let shown = bed.frame(vec![]).builders.into_iter().find(|(id, _)| ![ViewportId::ROOT, bed.palette, bed.popup].contains(id));
        levels.extend(shown.map(|(id, builder)| (id, builder.window_level)));
    }
    levels.dedup();
    let &(inner, last) = levels.last().expect("the layer opens in a popup window of its own");
    let top = Some(egui::WindowLevel::AlwaysOnTop);
    assert_eq!((last, levels.iter().filter(|(_, level)| *level == top).count()), (top, 1), "the layer comes up once: {levels:?}");
    assert!(bed.windows.in_front(bed.popup, bed.palette), "the popover stands above its palette");
    assert!(bed.windows.in_front(inner, bed.popup), "the layer opened from the popover stands above it");
}

/// A tool window shown from inside a palette's popover follows the popover, and is above it when the user returns.
#[trial]
fn a_tool_window_in_a_palettes_popover_stands_above_it_on_return() {
    let bed = PaletteLayer::open(Os::Linux, Overlay::popover());
    bed.inner_tool.set(true);
    let tool = builder_titled(&bed.frames(3), "inner tool").0;
    bed.leave_the_app();
    bed.frames(PAST_THE_WAIT);
    bed.focus(bed.popup);
    bed.frames(PAST_THE_WAIT);
    assert_eq!(*bed.closed.borrow(), [], "the popover is open");
    assert!(bed.windows.in_front(bed.popup, bed.palette), "the popover stands above its palette");
    assert!(bed.windows.in_front(tool, bed.popup), "the tool window stands above the popover it is shown from");
}

/// A popover and the tool window in its body, opened in the frame their palette comes back up, come up once: the tool
/// window opens at the level its popover opens at.
#[trial]
fn a_tool_window_that_opens_with_its_popover_as_the_user_returns_comes_up_once() {
    let bed = PaletteLayer::with_the_layer_closed(Os::Linux, WindowSpec::tool(), Overlay::popover());
    bed.inner_tool.set(true);
    bed.leave_the_app();
    bed.frames(PAST_THE_WAIT);
    bed.focus(bed.palette);
    bed.frame(vec![]);
    bed.open.set(true);
    let level = |out: Out| out.builders.into_iter().find(|(_, b)| b.title.as_deref() == Some("inner tool")).map(|(_, b)| b.window_level);
    let mut levels: Vec<_> = (0..PAST_THE_WAIT).filter_map(|_| level(bed.frame(vec![]))).collect();
    levels.dedup();
    let (below, top) = (Some(egui::WindowLevel::AlwaysOnBottom), Some(egui::WindowLevel::AlwaysOnTop));
    assert_eq!(levels, [below, top], "the tool window opens low with its popover and comes up once");
}

/// A tool window that opens together with the popover around it stands above the active app from the start, also when
/// that frame runs its pass twice.
#[trial]
fn a_tool_window_that_opens_with_its_popover_takes_the_active_apps_level() {
    let bed = PaletteLayer::with_the_layer_closed(Os::Linux, WindowSpec::tool(), Overlay::popover());
    bed.inner_tool.set(true);
    bed.twice.set(true);
    bed.open.set(true);
    let levels = |out: Out| out.builders.into_iter().filter(|(id, _)| ![ViewportId::ROOT, bed.palette].contains(id)).map(|(_, b)| b.window_level);
    let opened: Vec<_> = (0..4).flat_map(|_| levels(bed.frame(vec![])).collect::<Vec<_>>()).collect();
    assert!(!opened.is_empty() && opened.iter().all(|level| *level == Some(egui::WindowLevel::AlwaysOnTop)), "{opened:?}");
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

/// Shows the window `child()` of `ui` with a modal layer in it, whose body `body` runs for.
fn modal_in_a_child_window(ui: &egui::Ui, mut body: impl FnMut(&mut craft_ui::contract::BodyCx<'_>)) {
    ui.ctx().show_viewport_immediate(child(), ViewportBuilder::default(), |cui, _| {
        let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
        Modal { common: Common::new(), props }.id_salt("modal").show(cui, |_, cx| body(cx));
    });
}

/// A window that a modal in another window blocks takes no wheel, pinch or rotation, as it takes no press or key: what is
/// under the pointer there does not scroll, zoom or turn. A wheel turn or a pinch that goes on once the modal has closed
/// is marked as one that began under it.
#[trial]
fn a_window_an_app_modal_in_another_window_blocks_takes_no_wheel() {
    use craft_behavior::WheelTaker;
    use craft_ui::testing::wheel::{register, take_share};
    for (turn, under_modal) in turns().into_iter().flat_map(|turn| [false, true].map(|under_modal| (turn.clone(), under_modal))) {
        let windows = Windows::new();
        let view = egui::Id::unique("view");
        let (open, taken) = (Cell::new(under_modal), RefCell::new(Vec::new()));
        let frame = |events: Vec<Event>| {
            windows.frame(events, vec![], |ui| {
                register(ui.ctx(), WheelTaker::new(view, Rect::from_min_size(Pos2::ZERO, Vec2::splat(400.0))).vertical(true).zoom(true));
                taken.borrow_mut().extend(take_share(ui.ctx(), view));
                if open.get() {
                    modal_in_a_child_window(ui, |_| {});
                }
            })
        };
        after_frames(4, || frame(vec![moved(Pos2::new(200.0, 200.0))]));
        frame(vec![turn.clone()]);
        let shares = taken.take();
        assert_eq!(shares.len(), usize::from(!under_modal), "{turn:?}, modal open {under_modal}: the view's shares {shares:?}");
        open.set(false);
        after_frames(3, || frame(vec![]));
        frame(vec![turn.clone()]);
        let marks: Vec<bool> = taken.take().iter().map(|share| share.modal).collect();
        assert_eq!(marks, [under_modal && turn != Event::Rotate(0.2)], "{turn:?}, modal open before {under_modal}: the mark of the next one");
    }
}

/// How often the app's Paste ran since the last call.
fn pastes_run(windows: &Windows) -> usize {
    use craft_ui::runtime::commands::{CommandSet as _, EditCommands};
    let fired = craft_ui::runtime::frame::take_output(&windows.ctx).fired;
    fired.iter().filter(|fired| fired.command.id == EditCommands::Paste.id()).count()
}

/// A window that a modal in another window blocks takes no paste, whichever way it comes: a middle click pastes the
/// primary selection into the field under it, which needs no focus for that, and an image comes as an event of its own.
#[trial]
fn a_window_an_app_modal_in_another_window_blocks_takes_no_paste() {
    let image = Event::PasteImage(Arc::new(egui::ColorImage::filled([1, 1], egui::Color32::RED)));
    for open in [false, true] {
        let windows = Windows::new();
        let (text, field, read) = (RefCell::new(String::new()), Cell::new(Rect::ZERO), Cell::new(0));
        let frame = |events: Vec<Event>| {
            windows.frame(events, vec![], |ui| {
                field.set(ui.text_edit_singleline(&mut *text.borrow_mut()).rect);
                read.set(read.get() + ui.input(|input| input.events.iter().filter(|event| **event == image).count()));
                if open {
                    modal_in_a_child_window(ui, |_| {});
                }
            })
        };
        after_frames(4, || frame(vec![moved(field.get().center())]));
        frame(vec![image.clone()]);
        // An image reaches the window as the app's Paste, or as the event its own code reads.
        assert_eq!(pastes_run(&windows) + read.get(), usize::from(!open), "modal open {open}: the images the window gets");
        frame(vec![Event::MiddleClickPaste { pos: field.get().center(), text: "selection".to_owned() }]);
        assert_eq!(*text.borrow(), if open { "" } else { "selection" }, "modal open {open}: the field's text");
    }
}

/// A canvas that a dialog in a window of its own keeps open takes the wheel, pinches, rotations and the press the dialog
/// names over it. The dialog blocks them beside the canvas, and in another window at the very place the canvas has in its
/// own, where an armed window pick gets the press.
#[trial]
fn a_canvas_a_dialog_in_its_own_window_keeps_open_is_open_in_no_other_window() {
    use craft_behavior::WheelTaker;
    use craft_ui::contract::{CanvasGesture, Sampler as _};
    use craft_ui::runtime::sampler::{arm_window_pick, take_window_pick};
    use craft_ui::testing::wheel::{register, take_share};
    let (main, tool) = (ViewportId::ROOT, ViewportId::from_hash_of("tool"));
    let (over, beside) = (Pos2::new(100.0, 100.0), Pos2::new(350.0, 350.0));
    let windows = Windows::new();
    let (canvas, picks) = (RefCell::new(Seen::default()), Cell::new(false));
    // The windows that took a turn or a press, in order.
    let (turned, pressed) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
    let takes = |ui: &egui::Ui| {
        let window = ui.ctx().viewport_id();
        let view = egui::Id::unique(("view", window));
        register(ui.ctx(), WheelTaker::new(view, Rect::from_min_size(Pos2::ZERO, Vec2::splat(400.0))).vertical(true).zoom(true));
        turned.borrow_mut().extend(take_share(ui.ctx(), view).map(|_| window));
        pressed.borrow_mut().extend(ui.input(|input| input.pointer.any_pressed()).then_some(window));
    };
    let frame = |window: ViewportId, events: Vec<Event>| {
        let (root, child) = if window == main { (events, vec![]) } else { (vec![], events) };
        windows.send(window, child);
        windows.frame(root, vec![], |ui| {
            takes(ui);
            Probe::new(&canvas).size(Vec2::splat(300.0)).sense(Sense::DRAG).show(ui);
            ui.ctx().show_viewport_immediate(tool, ViewportBuilder::default(), |ui, _| takes(ui));
            modal_in_a_child_window(ui, |cx| {
                if let Some(canvas) = canvas.borrow().id {
                    cx.pass_canvas_gesture(canvas, CanvasGesture::PRIMARY);
                }
                if picks.get() {
                    arm_window_pick(ui.ctx());
                }
            });
        })
    };
    after_frames(4, || frame(main, vec![]));
    for (window, at, open) in [(main, over, true), (main, beside, false), (tool, over, false)] {
        let expected = if open { vec![window] } else { vec![] };
        frame(window, vec![moved(at)]);
        for turn in turns() {
            frame(window, vec![turn.clone()]);
            assert_eq!(turned.take(), expected, "{turn:?} at {at:?} in {window:?}");
        }
        frame(window, vec![press(at)]);
        frame(window, vec![release(at)]);
        assert_eq!(pressed.take(), expected, "the press at {at:?} in {window:?}");
    }
    picks.set(true);
    after_frames(2, || frame(main, vec![]));
    frame(tool, vec![press(over), release(over)]);
    assert_eq!(take_window_pick(&windows.ctx), Some((tool, over)), "the pick gets the press in the other window");
    assert_eq!(pressed.take(), [], "no window gets the press that is a pick");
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

    /// A dialog window the user resizes, opened at its content's size; a resize leaves it at least `least`.
    fn resizable(title: &'static str, least: Vec2) -> Self {
        let overlay = Overlay::dialog().resizable(true).min_size(least);
        let mount = Mount::viewport_with(overlay, WindowSpec::dialog());
        let props = ContainerProps::new().mount(mount).sizing(craft_ui::contract::Sizing::Content);
        Palette { common: Common::new(), props }.label(title).id_salt(title)
    }

    /// A full-window container in a dialog window of its own, as a workspace that opens its own window mounts.
    fn full_window(title: &'static str) -> Self {
        Self::full_window_with(title, WindowSpec::dialog())
    }

    /// A full-window container in a window of its own that opens as `spec` tells.
    fn full_window_with(title: &'static str, spec: WindowSpec) -> Self {
        let mount = Mount::viewport_with(Overlay::full_window(FocusPolicy::DIALOG), spec);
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

    /// A tool window the app moves by its title row, as a dock window is.
    fn moved_by_title_row(title: &'static str) -> Self {
        let spec = WindowSpec::tool().chrome(WindowChrome::Integrated);
        let mount = Mount::viewport_with(Overlay::floating().movable(true).moved_by_app(), spec);
        Palette { common: Common::new(), props: ContainerProps::new().mount(mount).header(craft_ui::contract::HeaderRegion::new()) }
            .label(title)
            .id_salt(title)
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

impl Container for Palette {
    fn header(&mut self, ui: &mut egui::Ui, _: &mut craft_ui::contract::BodyCx<'_>) {
        craft_ui::testing::layout::allocate(ui, Vec2::new(100.0, 24.0));
    }
}

fn builder_titled<'a>(out: &'a craft_ui_test_kit::windows::Out, title: &str) -> (ViewportId, &'a ViewportBuilder) {
    let (id, builder) = out.builders.iter().find(|(_, builder)| builder.title.as_deref() == Some(title)).expect("the window asked to open");
    (*id, builder)
}

/// What the last of `count` runs of `frame` sent out.
fn after_frames(count: usize, mut frame: impl FnMut() -> Out) -> Out {
    for _ in 1..count {
        frame();
    }
    frame()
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
            // Unowned: Windows keeps an owned palette ordinary in every state.
            Palette::new("tool", Some(WindowSpec::tool().owned(false))).show(ui, |_, _| {});
        });
        builder_titled(&out, "tool").1.window_level
    };
    let on_top = Some(egui::WindowLevel::AlwaysOnTop);
    assert_eq!(frame(true, false), on_top, "the main window has focus");
    for _ in 0..2 {
        assert_eq!(frame(false, true), on_top, "focus moved to the palette's window: the app stays active in every frame");
    }
    // Focus leaves the palette's window, which the main window's input still lists as focused. An inactive app's
    // palette goes to the bottom, since `Normal` stands in front of other apps' windows on Windows and, under an X11
    // window manager that keeps the window's place in the stack, on Linux (photocraft#25025); macOS keeps it ordinary.
    let inactive = Some(if cfg!(target_os = "macos") { egui::WindowLevel::Normal } else { egui::WindowLevel::AlwaysOnBottom });
    frame(false, false);
    assert_eq!(frame(false, false), inactive, "the frame after focus left every window");
    frame(true, false);
    assert_eq!(frame(true, false), on_top, "the frame after the main window took focus again");
}

/// With the main window reporting focus throughout, the palette drops when the system reports the app inactive and
/// rises when the system reports it active again. The root schedules a delayed repaint to poll the system while the
/// palette is on top and the system reports the app active, or while the system reports the app inactive and the main
/// window still reports focus. The root schedules no repaint when the platform reports no activity status, when the
/// app is inactive and all windows are unfocused, or when the palette is hidden or closed.
#[trial]
fn a_palette_drops_its_level_when_the_system_reports_the_app_inactive() {
    use craft_ui::runtime::egui::repaint::NEXT_FRAME;

    let system = Arc::new(FakeSystem::new());
    let shell = ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows));
    let windows = Windows::with(InstallSpec::new(shell, system.clone()));
    let (minimized, focused) = (Cell::new(false), Cell::new(true));
    let focus = || ViewportInfo { focused: Some(focused.get()), minimized: Some(minimized.get()), ..ViewportInfo::default() };
    let frame = || {
        windows.root_info(focus());
        let out = windows.frame(vec![], vec![], |ui| {
            windows.child_info(ViewportInfo { focused: Some(false), ..ViewportInfo::default() });
            // Unowned: Windows keeps an owned palette ordinary in every state, with no activity to follow.
            Palette::new("tool", Some(WindowSpec::tool().owned(false))).show(ui, |_, _| {});
        });
        (builder_titled(&out, "tool").1.window_level, out.root_repaint)
    };
    let settled = |frame: &dyn Fn() -> (Option<egui::WindowLevel>, std::time::Duration)| {
        for _ in 0..8 {
            frame();
        }
        frame()
    };
    let on_top = Some(egui::WindowLevel::AlwaysOnTop);
    let inactive = Some(egui::WindowLevel::AlwaysOnBottom);
    let none = std::time::Duration::MAX;

    let (level, untold) = settled(&frame);
    assert_eq!(level, on_top, "the main window has focus and the system tells nothing");
    assert_eq!(untold, none, "a platform that does not tell whether the app is active is not asked again");

    system.set_app_active(Some(true));
    let (level, polling) = settled(&frame);
    assert_eq!(level, on_top, "the system reports the app active");
    assert!(polling > NEXT_FRAME && polling < none, "the root asks for a later pass to ask the system again");

    system.set_app_active(Some(false));
    let (level, after) = settled(&frame);
    assert_eq!(level, inactive, "the system reports the app inactive while the main window still reports focus");
    assert!(after > NEXT_FRAME && after < none, "the root asks for a later pass when focus and system activity disagree");

    system.set_app_active(Some(true));
    assert_eq!(settled(&frame).0, on_top, "the system reports the app active again without a focus change");

    // The main window minimized hides the palette on Windows: a hidden palette covers no other app.
    minimized.set(true);
    assert_eq!(settled(&frame).1, none, "an active app whose palette is hidden asks for no pass");
    minimized.set(false);
    let (_, polling) = settled(&frame);
    assert!(polling > NEXT_FRAME && polling < none, "the root asks for a later pass when the palette is shown again");

    // With the palette closed and an ordinary window open, no window stands above the others, and nothing is kept
    // current.
    let ordinary = || {
        windows.root_info(focus());
        let out = windows.frame(vec![], vec![], |ui| {
            windows.child_info(ViewportInfo { focused: Some(false), ..ViewportInfo::default() });
            Palette::new("dialog", Some(WindowSpec::dialog())).show(ui, |_, _| {});
        });
        (builder_titled(&out, "dialog").1.window_level, out.root_repaint)
    };
    let (level, idle) = settled(&ordinary);
    assert_ne!(level, on_top, "the ordinary window does not stand on top");
    assert_eq!(idle, none, "an active app whose only other window is an ordinary one asks for no pass");

    system.set_app_active(Some(false));
    focused.set(false);
    let (level, idle) = settled(&frame);
    assert_eq!(level, inactive, "every window reports no focus");
    assert_eq!(idle, none, "an inactive app whose windows agree waits for the next input");
}

/// On Windows a tool palette's window is owned by the main window it was opened from, which Windows keeps it above, so
/// it stands as an ordinary window whether the app is active or not: at the bottom of the stack it would go behind the
/// main window while the user works in another app on another monitor. A palette with a taskbar entry has no owner
/// and still goes to the bottom. A palette-level document window that asks for an owner has one, with a taskbar entry too,
/// and keeps its place above the main window while the app is inactive (photocraft#27049). On Linux, where the owner does
/// nothing for it, the tool palette goes to the bottom.
#[trial]
fn an_owned_palette_stays_ordinary_on_windows_while_the_app_is_inactive() {
    let level_and_owner = |os: Os, spec: WindowSpec| {
        let system = Arc::new(FakeSystem::new());
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), system.clone()));
        let frame = |active: bool| {
            windows.root_info(ViewportInfo { focused: Some(active), ..ViewportInfo::default() });
            let out = windows.frame(vec![], vec![], |ui| {
                windows.child_info(ViewportInfo { focused: Some(false), ..ViewportInfo::default() });
                Palette::new("tool", Some(spec.clone())).show(ui, |_, _| {});
            });
            let builder = builder_titled(&out, "tool").1;
            (builder.window_level, builder.owner)
        };
        let settled = |active: bool| {
            system.set_app_active(Some(active));
            for _ in 0..4 {
                frame(active);
            }
            frame(active)
        };
        (settled(true), settled(false))
    };
    let (normal, bottom, on_top) = (Some(egui::WindowLevel::Normal), Some(egui::WindowLevel::AlwaysOnBottom), Some(egui::WindowLevel::AlwaysOnTop));
    let root = Some(ViewportId::ROOT);

    let (active, away) = level_and_owner(Os::Windows, WindowSpec::tool());
    assert_eq!(active, (normal, root), "the main window owns the tool palette, which stands as an ordinary window");
    assert_eq!(away, (normal, root), "the inactive app's tool palette stays ordinary, above its main window");

    let (active, away) = level_and_owner(Os::Windows, WindowSpec::tool().taskbar(true));
    assert_eq!(active, (on_top, None), "a palette with a taskbar entry has no owner and stands on top");
    assert_eq!(away, (bottom, None), "an unowned palette goes to the bottom once the app is inactive");

    let document = WindowSpec::document().level(WindowLevel::Palette).owned(true);
    let (active, away) = level_and_owner(Os::Windows, document);
    assert_eq!((active, away), ((normal, root), (normal, root)), "the main window keeps its floating document above it in every state");

    let (active, away) = level_and_owner(Os::Linux, WindowSpec::tool());
    assert_eq!((active.0, away.0), (on_top, bottom), "on Linux the tool palette still leaves the top once the app is inactive");
}

/// On Windows, an open tool palette keeps its owner when adding a taskbar entry recreates its window.
/// A palette that opens with a taskbar entry gains an owner when the entry is removed.
/// An owned palette stays at the ordinary window level when the app becomes inactive.
#[trial]
fn an_owned_palette_keeps_its_owner_when_its_taskbar_entry_changes() {
    let os = Os::Windows;
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), system.clone()));
    let frame = |title: &'static str, spec: WindowSpec, active: bool| {
        system.set_app_active(Some(active));
        windows.root_info(ViewportInfo { focused: Some(active), ..ViewportInfo::default() });
        windows.frame(vec![], vec![], |ui| {
            windows.child_info(ViewportInfo { focused: Some(false), ..ViewportInfo::default() });
            Palette::new(title, Some(spec.clone())).show(ui, |_, _| {});
        })
    };
    let settled = |title, spec: WindowSpec, active| {
        for _ in 0..4 {
            frame(title, spec.clone(), active);
        }
        let out = frame(title, spec, active);
        let (id, builder) = builder_titled(&out, title);
        (id, builder.owner, builder.window_level)
    };
    let root = Some(ViewportId::ROOT);
    let (id, owner, _) = settled("tool", WindowSpec::tool(), true);
    assert_eq!(owner, root, "the main window owns the tool palette when it opens");

    let taskbar = WindowSpec::tool().taskbar(true);
    let out = frame("tool", taskbar.clone(), true);
    let (_, builder) = builder_titled(&out, "tool");
    assert_eq!(builder.owner, root, "adding the taskbar entry keeps the owner in the first output");
    assert_eq!(builder.taskbar, Some(true), "the first output adds the taskbar entry");
    let (recreated_id, owner, _) = settled("tool", taskbar.clone(), true);
    assert_eq!(recreated_id, id, "the palette keeps its viewport ID");
    assert_eq!(owner, root, "the recreated palette keeps its owner");

    let (_, owner, level) = settled("tool", taskbar.clone(), false);
    assert_eq!(owner, root, "the inactive app's palette keeps its owner");
    assert_eq!(level, Some(egui::WindowLevel::Normal), "the inactive app's owned palette stays ordinary");

    let (id, owner, _) = settled("taskbar tool", taskbar.clone(), true);
    assert_eq!(owner, None, "the palette opens without an owner when it has a taskbar entry");
    let (_, owner, level) = settled("taskbar tool", taskbar, false);
    assert_eq!(owner, None, "the inactive app's palette is still unowned");
    assert_eq!(level, Some(egui::WindowLevel::AlwaysOnBottom), "the inactive app's unowned palette goes to the bottom");

    let out = frame("taskbar tool", WindowSpec::tool(), false);
    let (_, builder) = builder_titled(&out, "taskbar tool");
    assert_eq!(builder.owner, root, "removing the taskbar entry assigns the owner in the first output");
    assert_eq!(builder.taskbar, Some(false), "the first output removes the taskbar entry");
    let (recreated_id, owner, level) = settled("taskbar tool", WindowSpec::tool(), false);
    assert_eq!(recreated_id, id, "the palette keeps its viewport ID when its taskbar entry is removed");
    assert_eq!(owner, root, "removing the taskbar entry gives the palette its opener as owner");
    assert_eq!(level, Some(egui::WindowLevel::Normal), "the inactive app's newly owned palette stays ordinary");
}

/// On Windows, a maximized tool window stays maximized when raising it to the palette level gives it an owner.
#[trial]
fn a_tool_window_stays_maximized_when_it_gains_an_owner() {
    let os = Os::Windows;
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())));
    let frame = || {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool().level(WindowLevel::Normal))).show(ui, |_, _| {});
        })
    };
    frame();
    windows.child_info(ViewportInfo { maximized: Some(true), ..ViewportInfo::default() });
    for _ in 0..3 {
        frame();
    }
    let out = frame();
    let (id, builder) = builder_titled(&out, "tool");
    assert_eq!(builder.owner, None, "the tool window is unowned at the normal level");

    assert!(WindowHost::of(&windows.ctx).act(id, WindowAction::SetLevel(WindowLevel::Palette)));
    let out = frame();
    let (_, builder) = builder_titled(&out, "tool");
    assert_eq!(builder.owner, Some(ViewportId::ROOT), "the palette gains its opener as owner");
    assert_eq!(builder.maximized, Some(true), "the recreated palette stays maximized");
}

/// On Windows, an owned tool palette stays maximized when it moves from the main window to a document window.
#[trial]
fn an_owned_tool_palette_stays_maximized_when_its_opener_changes() {
    let os = Os::Windows;
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())));
    let tool = egui::Id::unique("tool");
    let show_tool = |ui: &mut egui::Ui| {
        Palette::new("tool", Some(WindowSpec::tool())).id(tool).show(ui, |_, _| {});
    };
    let frame = |from_document: bool| {
        windows.frame(vec![], vec![], |ui| {
            if !from_document {
                show_tool(ui);
            }
            Palette::new("document", Some(WindowSpec::document())).show(ui, |ui, _| {
                if from_document {
                    show_tool(ui);
                }
            });
        })
    };
    frame(false);
    windows.child_info(ViewportInfo { maximized: Some(true), ..ViewportInfo::default() });
    let out = frame(false);
    let (id, builder) = builder_titled(&out, "tool");
    assert_eq!(builder.owner, Some(ViewportId::ROOT), "the main window owns the palette");
    assert_eq!(builder.maximized, None, "the open palette leaves its state to the window system");

    let out = frame(true);
    let (document, _) = builder_titled(&out, "document");
    let (recreated_id, builder) = builder_titled(&out, "tool");
    assert_eq!(recreated_id, id, "the palette keeps its viewport ID");
    assert_eq!(builder.owner, Some(document), "the document window now owns the palette");
    assert_eq!(builder.maximized, Some(true), "the recreated palette stays maximized");
}

struct MaximizedPalette(ViewportId);

impl egui::Plugin for MaximizedPalette {
    fn debug_name(&self) -> &'static str {
        "maximized palette"
    }

    fn input_hook(&mut self, _: &egui::Context, input: &mut egui::RawInput) {
        if let Some(info) = input.viewports.get_mut(&self.0) {
            info.maximized = Some(true);
        }
    }
}

/// On Windows, an owned tool palette stays maximized when its opener gets a new OS window.
#[trial]
fn an_owned_tool_palette_stays_maximized_when_its_opener_is_recreated() {
    let os = Os::Windows;
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())));
    let frame = |taskbar| {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("outer", Some(WindowSpec::tool().taskbar(taskbar))).show(ui, |ui, _| {
                Palette::new("inner", Some(WindowSpec::tool())).show(ui, |_, _| {});
            });
        })
    };
    let out = frame(false);
    let (outer, builder) = builder_titled(&out, "outer");
    assert_eq!(builder.tool_window, Some(true), "the opener starts with the tool-window style");
    let (inner, builder) = builder_titled(&out, "inner");
    assert_eq!(builder.owner, Some(outer), "the outer palette owns the inner palette");

    // Nested windows report their own facts. The hook sets only the inner palette's state, including in the root's listing.
    windows.ctx.add_plugin(MaximizedPalette(inner));
    let out = frame(false);
    assert_eq!(builder_titled(&out, "inner").1.maximized, None, "the open palette leaves its state to the window system");

    let out = frame(true);
    let (recreated_outer, builder) = builder_titled(&out, "outer");
    assert_eq!(recreated_outer, outer, "the opener keeps its viewport ID");
    assert_eq!(builder.tool_window, Some(false), "adding a taskbar entry drops the opener's tool-window style");
    assert_eq!(builder.maximized, Some(false), "the recreated opener carries its own window state");
    let (recreated_inner, builder) = builder_titled(&out, "inner");
    assert_eq!(recreated_inner, inner, "the inner palette keeps its viewport ID");
    assert_eq!(builder.owner, Some(outer), "the inner palette keeps its opener as owner");
    assert_eq!(builder.maximized, Some(true), "the inner palette carries its maximized state into the replacement window");
}

/// On Windows, a document and its owned palette carry their window states into their replacements when the
/// document becomes fixed-size.
#[trial]
fn an_owned_tool_palette_stays_maximized_when_its_document_becomes_fixed_size() {
    use craft_ui::contract::overlay::{OverlayFit, SizeLimits};

    let os = Os::Windows;
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())));
    let frame = |fixed: bool| {
        windows.frame(vec![], vec![], |ui| {
            let mut overlay = Overlay::floating().resizable(!fixed).fit(OverlayFit::Resizable);
            if fixed {
                let size = Vec2::new(480.0, 320.0);
                overlay = overlay.size_limits(SizeLimits::new(size, size));
            }
            let props = ContainerProps::new().mount(Mount::viewport_with(overlay, WindowSpec::document()));
            Palette { common: Common::new(), props }.label("document").id_salt("document").show(ui, |ui, _| {
                Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
            });
        })
    };
    let out = frame(false);
    let (document, builder) = builder_titled(&out, "document");
    assert_eq!((builder.resizable, builder.maximize_button), (Some(true), None), "the document opens resizable");
    let (tool, builder) = builder_titled(&out, "tool");
    assert_eq!(builder.owner, Some(document), "the document owns the palette");

    windows.ctx.add_plugin(MaximizedPalette(tool));
    let out = frame(false);
    assert_eq!(builder_titled(&out, "tool").1.maximized, None, "the open palette leaves its state to the window system");

    let out = frame(true);
    let (recreated_document, builder) = builder_titled(&out, "document");
    assert_eq!(recreated_document, document, "the document keeps its viewport ID");
    assert_eq!((builder.resizable, builder.maximize_button), (Some(false), Some(false)), "the fixed-size document disables maximization");
    assert_eq!(builder.maximized, Some(false), "the replacement document carries its own window state");
    let (recreated_tool, builder) = builder_titled(&out, "tool");
    assert_eq!(recreated_tool, tool, "the palette keeps its viewport ID");
    assert_eq!(builder.owner, Some(document), "the palette keeps the document as its owner");
    assert_eq!(builder.maximized, Some(true), "the replacement palette keeps its maximized state");
}

/// On Windows, changing a document's taskbar entry replaces its window and keeps its owned palette shown and maximized.
#[trial]
fn an_owned_tool_palette_stays_maximized_when_its_document_changes_taskbar_entry() {
    let os = Os::Windows;
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())));
    // One pass per frame, so the opening frame's builder is the one the window opened with.
    windows.ctx.options_mut(|options| options.max_passes = std::num::NonZeroUsize::MIN);
    let frame = |taskbar| {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("document", Some(WindowSpec::document().taskbar(taskbar))).show(ui, |ui, _| {
                Palette::new("tool", Some(WindowSpec::tool().shown_after_first_paint(true))).show(ui, |_, _| {});
            });
        })
    };
    let out = frame(true);
    let (document, builder) = builder_titled(&out, "document");
    assert_eq!((builder.taskbar, builder.tool_window), (Some(true), Some(false)));
    let (tool, builder) = builder_titled(&out, "tool");
    assert_eq!(builder.owner, Some(document), "the document window owns the palette");
    let opening_visibility = (builder.visible, visibility_commands(&out, tool).last());

    windows.ctx.add_plugin(MaximizedPalette(tool));
    let out = frame(true);
    assert_eq!(builder_titled(&out, "tool").1.maximized, None, "the open palette leaves its state to the window system");

    let out = frame(false);
    let (recreated_document, builder) = builder_titled(&out, "document");
    assert_eq!(recreated_document, document, "the document keeps its viewport ID");
    assert_eq!((builder.taskbar, builder.tool_window), (Some(false), Some(false)), "only the taskbar flag changes");
    let (recreated_tool, builder) = builder_titled(&out, "tool");
    assert_eq!(recreated_tool, tool, "the palette keeps its viewport ID");
    assert_eq!(builder.owner, Some(document), "the palette keeps the document as its owner");
    assert_eq!(builder.maximized, Some(true), "the replacement palette keeps its maximized state");
    assert_eq!(
        (opening_visibility, builder.visible),
        ((Some(false), Some(true)), Some(true)),
        "the palette opens hidden, shows after painting, and opens its replacement visible"
    );
}

/// A palette stands as an ordinary window while an app-modal layer in the main window blocks it, so the modal is never
/// behind a palette: the frame after the modal opens builds the palette's window at the ordinary level, a later frame
/// raises the main window above it once, by its level (egui ignores `Focus` for a window that has focus), and the
/// palette stands above the app's windows again once the modal closes.
#[trial]
fn a_palette_stands_behind_the_window_that_holds_a_modal() {
    for os in EVERY_OS {
        palette_behind_a_modal_on(os);
    }
}

fn palette_behind_a_modal_on(os: Os) {
    let windows = windows_on(os);
    windows.root_info(ViewportInfo { focused: Some(true), ..ViewportInfo::default() });
    let frame = |modal: bool| {
        let out = windows.frame(vec![], vec![], |ui| {
            windows.child_info(ViewportInfo { focused: Some(false), ..ViewportInfo::default() });
            // Unowned, so it stands on top on every platform (Windows keeps an owned one ordinary).
            Palette::new("tool", Some(WindowSpec::tool().owned(false))).show(ui, |_, _| {});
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
    assert_eq!(frame(false), (on_top, vec![]), "{os:?}: no modal: the palette stands above the main window");
    let frames: Vec<_> = (0..4).map(|_| frame(true)).collect();
    assert_eq!(frames.last().map(|(level, _)| *level), Some(normal), "{os:?}: the modal open: the palette is an ordinary window");
    let raises: Vec<usize> = frames.iter().enumerate().filter(|(_, (_, raise))| !raise.is_empty()).map(|(at, _)| at).collect();
    let lowered = frames.iter().position(|(level, _)| *level == normal);
    assert_eq!(raises.len(), 1, "{os:?}: the main window is raised once: {frames:?}");
    assert!(lowered.is_some_and(|lowered| raises[0] > lowered), "{os:?}: the raise follows the frame that lowered the palette: {frames:?}");
    let level = |level| ViewportCommand::WindowLevel(level);
    assert_eq!(
        frames[raises[0]].1,
        vec![level(egui::WindowLevel::AlwaysOnTop), level(egui::WindowLevel::Normal)],
        "{os:?}: the raise stands the main window above every window and back, without focus"
    );
    frame(false);
    assert_eq!(frame(false), (on_top, vec![]), "{os:?}: the modal closed: the palette stands above again");
}

/// A Windows palette hides while its document owner shows an inline app modal, and returns once the modal closes.
/// A palette owned by the main window stays visible throughout. A palette that becomes a document loses its OS owner
/// and stays visible under the former owner's modal.
#[trial]
fn a_windows_palette_hides_while_its_document_owner_holds_a_modal() {
    let os = Os::Windows;
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())));
    windows.root_info(ViewportInfo { focused: Some(true), ..ViewportInfo::default() });
    let taskbar = Cell::new(false);
    let frame = |modal: bool, becomes_document: bool| {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("main tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
            Palette::new("document", Some(WindowSpec::document())).show(ui, |ui, _| {
                let spec = if becomes_document { WindowSpec::document() } else { WindowSpec::tool() };
                let spec = spec.taskbar(taskbar.get()).chrome(WindowChrome::Native);
                Palette::new("document tool", Some(spec)).show(ui, |_, _| {});
                if modal {
                    let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                    Modal { common: Common::new(), props }.id_salt("save prompt").show(ui, |_, _| {});
                }
            });
        })
    };
    let out = frame(false, false);
    let (document, _) = builder_titled(&out, "document");
    let (document_tool, builder) = builder_titled(&out, "document tool");
    assert_eq!(builder.owner, Some(document));
    assert_ne!(builder.visible, Some(false), "the document's palette opens visible");
    let (main_tool, builder) = builder_titled(&out, "main tool");
    assert_eq!(builder.owner, Some(ViewportId::ROOT));
    let settle = |modal| {
        let mut visibility = Vec::new();
        for _ in 0..4 {
            let out = frame(modal, false);
            assert_ne!(builder_titled(&out, "main tool").1.visible, Some(false), "the main window's palette stays visible");
            for (id, command) in out.commands {
                if let ViewportCommand::Visible(shown) = command {
                    assert!(id != main_tool || shown, "the document's modal never hides the main window's palette");
                    if id == document_tool {
                        visibility.push(shown);
                    }
                }
            }
        }
        visibility
    };
    settle(false);
    assert_eq!(settle(true), [false], "the document's palette hides while its owner holds the modal");
    assert_eq!(settle(false), [true], "the document's palette returns after the modal closes");

    let changed = WindowHost::of(&windows.ctx).act(document_tool, WindowAction::SetLevel(WindowLevel::Normal));
    let transitions = (settle(true), settle(false));
    assert_eq!((changed, transitions), (true, (vec![false], vec![true])), "the owned tool hides and returns at the normal level");

    WindowHost::of(&windows.ctx).act(document_tool, WindowAction::SetLevel(WindowLevel::Palette));
    // Change the taskbar and tool-window flags before conversion so only ownership causes recreation in that pass.
    taskbar.set(true);
    windows.ctx.add_plugin(MaximizedPalette(document_tool));
    settle(false);
    let converted = frame(false, true);
    let (id, builder) = builder_titled(&converted, "document tool");
    assert_eq!((id, builder.owner), (document_tool, Some(document_tool)), "the new document keeps its viewport ID and names itself as owner");
    assert_eq!(builder.maximized, Some(true), "the replacement document window keeps its maximized state");
    assert!(
        (0..4).all(|_| {
            let out = frame(true, true);
            builder_titled(&out, "document tool").1.visible != Some(false) && !visibility_commands(&out, document_tool).any(|shown| !shown)
        }),
        "the new document stays visible under its former owner's modal"
    );
}

/// The visibility commands `window` was sent in the frame `out`, in order.
fn visibility_commands(out: &Out, window: ViewportId) -> impl Iterator<Item = bool> + '_ {
    out.commands.iter().filter_map(move |(id, command)| match command {
        ViewportCommand::Visible(shown) if *id == window => Some(*shown),
        _ => None,
    })
}

/// Closing a document's inline modal wakes the owned palette even while a newer modal stays open elsewhere.
#[trial]
fn a_windows_palette_returns_when_its_owners_modal_closes_under_a_newer_modal() {
    let os = Os::Windows;
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())));
    windows.root_env(RootEnv::default().motion(craft_behavior::MotionMode::Off));
    let frame = |older, newer| {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("document", Some(WindowSpec::document())).show(ui, |ui, _| {
                Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
                if older {
                    let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                    Modal { common: Common::new(), props }.id_salt("older modal").show(ui, |_, _| {});
                }
            });
            Palette::new("other document", Some(WindowSpec::document())).show(ui, |ui, _| {
                if newer {
                    let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                    Modal { common: Common::new(), props }.id_salt("newer modal").show(ui, |_, _| {});
                }
            });
        })
    };
    let first = frame(false, false);
    let (document, _) = builder_titled(&first, "document");
    let (tool, builder) = builder_titled(&first, "tool");
    assert_eq!(builder.owner, Some(document));
    windows.focus(builder_titled(&first, "other document").0);
    let settle = |older, newer| (0..8).map(|_| frame(older, newer)).collect::<Vec<_>>();
    let visibility = |frames: &[Out]| frames.iter().flat_map(|out| visibility_commands(out, tool)).collect::<Vec<_>>();
    assert_eq!(visibility(&settle(true, false)), [false], "the older modal hides its owner's palette");
    let both = settle(true, true);
    assert!(visibility(&both).is_empty(), "the palette stays hidden under both modals");
    assert!(!both.last().unwrap().root_repaint.is_zero(), "both modals have settled");

    let closing = frame(false, true);
    let next = closing.root_repaint.is_zero().then(|| frame(false, true));
    let shown = next.as_ref().and_then(|out| visibility_commands(out, tool).last());
    assert_eq!(shown, Some(true), "closing the older modal requests the root repaint that shows the palette");
}

/// Closing the top of two inline modals opened in the same frame wakes the root.
#[trial]
fn closing_the_top_of_two_modals_opened_together_repaints_the_root() {
    let os = Os::Windows;
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())));
    windows.root_env(RootEnv::default().motion(craft_behavior::MotionMode::Off));
    let frame = |modals| {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("document", Some(WindowSpec::document())).show(ui, |ui, _| {
                for salt in ["lower modal", "top modal"].into_iter().take(modals) {
                    let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                    Modal { common: Common::new(), props }.id_salt(salt).show(ui, |_, _| {});
                }
            });
        })
    };
    let settled = after_frames(8, || frame(2));
    assert!(!settled.root_repaint.is_zero(), "the root is idle while both modals stay open");
    assert!(frame(1).root_repaint.is_zero(), "closing the top modal requests a root repaint in the same pass");
}

/// A Windows palette stays hidden when a separate dialog opens above the inline modal in its document owner.
#[trial]
fn a_windows_palette_stays_hidden_when_its_owners_modal_opens_a_dialog() {
    let os = Os::Windows;
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())));
    windows.root_info(ViewportInfo { focused: Some(true), ..ViewportInfo::default() });
    let frame = |inline, dialog| {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("document", Some(WindowSpec::document())).show(ui, |ui, _| {
                Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
                if inline {
                    let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                    Modal { common: Common::new(), props }.id_salt("inline modal").show(ui, |ui, _| {
                        ui.label("Inline modal");
                        if dialog {
                            let props = ContainerProps::new().mount(Mount::viewport_with(Overlay::modal(), WindowSpec::dialog()));
                            Modal { common: Common::new(), props }.label("dialog").id_salt("dialog").show(ui, |_, _| {});
                        }
                    });
                }
            });
        })
    };
    let first = frame(false, false);
    let document = builder_titled(&first, "document").0;
    let (tool, builder) = builder_titled(&first, "tool");
    assert_eq!(builder.owner, Some(document));
    assert_ne!(builder.visible, Some(false), "the palette opens visible");
    let settle = |inline, dialog| (0..8).map(|_| frame(inline, dialog)).collect::<Vec<_>>();
    let visibility = |frames: &[Out]| frames.iter().flat_map(|out| visibility_commands(out, tool)).collect::<Vec<_>>();
    assert_eq!(visibility(&settle(true, false)), [false], "the inline modal hides the palette");

    let both = settle(true, true);
    let last = both.last().expect("both modals had time to settle");
    assert!(texts_of(last, document).iter().any(|(text, _)| text == "Inline modal"), "the inline modal still shows in the document");
    let (dialog, builder) = builder_titled(last, "dialog");
    assert_ne!(dialog, document, "the second modal has its own window");
    assert_eq!(builder.owner, Some(document), "the dialog and palette share an owner");
    assert!(both.iter().any(|out| visibility_commands(out, dialog).any(|shown| shown)), "the dialog shows after its first pass");
    assert!(visibility(&both).is_empty(), "the palette stays hidden while both modals show");
    assert_eq!(visibility(&settle(false, false)), [true], "the palette returns after both modals close");
}

/// An owned Windows palette-level modal shows above its owner's inline modal while an ordinary tool palette stays hidden.
#[trial]
fn an_owned_windows_palette_level_modal_shows_above_its_owners_inline_modal() {
    let os = Os::Windows;
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())));
    windows.root_info(ViewportInfo { focused: Some(true), ..ViewportInfo::default() });
    let frame = |inline, dialog| {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("document", Some(WindowSpec::document())).show(ui, |ui, _| {
                Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
                if inline {
                    let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                    Modal { common: Common::new(), props }.id_salt("inline modal").show(ui, |ui, _| {
                        ui.label("Inline modal");
                        if dialog {
                            let spec = WindowSpec::dialog().level(WindowLevel::Palette);
                            let props = ContainerProps::new().mount(Mount::viewport_with(Overlay::modal(), spec));
                            Modal { common: Common::new(), props }.label("palette modal").id_salt("palette modal").show(ui, |_, _| {});
                        }
                    });
                }
            });
        })
    };
    let first = frame(false, false);
    let document = builder_titled(&first, "document").0;
    let (tool, builder) = builder_titled(&first, "tool");
    assert_eq!(builder.owner, Some(document));
    assert_ne!(builder.visible, Some(false), "the tool palette opens visible");
    let settle = |inline, dialog| (0..8).map(|_| frame(inline, dialog)).collect::<Vec<_>>();
    let visibility = |frames: &[Out], window| frames.iter().flat_map(|out| visibility_commands(out, window)).collect::<Vec<_>>();
    assert_eq!(visibility(&settle(true, false), tool), [false], "the inline modal hides the tool palette");

    let both = settle(true, true);
    let last = both.last().expect("both modals had time to settle");
    assert!(texts_of(last, document).iter().any(|(text, _)| text == "Inline modal"), "the inline modal still shows in the document");
    let (dialog, builder) = builder_titled(last, "palette modal");
    assert_ne!(dialog, document, "the second modal has its own window");
    assert_eq!(builder.owner, Some(document), "the palette-level modal belongs to the document");
    assert_eq!(visibility(&both, dialog), [true], "the palette-level modal is shown after its first pass and never receives a hide command");
    assert!(visibility(&both, tool).is_empty(), "the tool palette stays hidden while both modals show");
}

/// A palette-level modal opened from an inline modal in the main window appears after its first pass on Windows
/// and Linux. The ordinary tool palette stays hidden while both modals show.
#[trial]
fn a_palette_level_modal_shows_above_the_main_windows_inline_modal() {
    fn check(os: Os) {
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())));
        windows.root_info(ViewportInfo { focused: Some(true), ..ViewportInfo::default() });
        let frame = |inline, dialog| {
            windows.frame(vec![], vec![], |ui| {
                Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
                if inline {
                    let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                    Modal { common: Common::new(), props }.id_salt("inline modal").show(ui, |ui, _| {
                        ui.label("Inline modal");
                        if dialog {
                            let spec = WindowSpec::dialog().level(WindowLevel::Palette);
                            let props = ContainerProps::new().mount(Mount::viewport_with(Overlay::modal(), spec));
                            Modal { common: Common::new(), props }.label("palette modal").id_salt("palette modal").show(ui, |_, _| {});
                        }
                    });
                }
            })
        };
        let first = frame(false, false);
        let (tool, builder) = builder_titled(&first, "tool");
        assert_ne!(builder.visible, Some(false), "{os:?}: the ordinary palette opens visible");
        let settle = |dialog| (0..8).map(|_| frame(true, dialog)).collect::<Vec<_>>();
        let visibility = |frames: &[Out], window| frames.iter().flat_map(|out| visibility_commands(out, window)).collect::<Vec<_>>();
        assert_eq!(visibility(&settle(false), tool), [false], "{os:?}: the inline modal hides the ordinary tool palette");

        let both = settle(true);
        let last = both.last().expect("both modals had time to settle");
        assert!(texts_of(last, ViewportId::ROOT).iter().any(|(text, _)| text == "Inline modal"), "{os:?}: the inline modal still shows");
        let (dialog, builder) = builder_titled(last, "palette modal");
        assert_eq!(builder.owner, Some(ViewportId::ROOT), "{os:?}: the modal's builder names the main window as owner");
        assert_eq!(visibility(&both, dialog), [true], "{os:?}: the palette-level modal appears and never receives a hide command");
        let opening = both.iter().find(|out| out.builders.iter().any(|(id, _)| *id == dialog)).expect("the opening frame was recorded");
        assert_eq!(builder_titled(opening, "palette modal").1.visible, Some(false), "{os:?}: the first pass starts hidden");
        assert!(visibility(&both, tool).is_empty(), "{os:?}: the ordinary tool palette stays hidden while both modals show");
    }

    check(Os::Windows);
    check(Os::Linux);
}

/// A menu opened in a palette-level modal has a visible and interactive popup window while the main window's older
/// inline modal keeps an ordinary tool palette hidden. A newer modal in the opener blocks the menu's input.
#[trial]
fn a_palette_level_modals_popup_shows_above_the_main_windows_inline_modal() {
    fn check(os: Os) {
        let shell = ShellInfo::default().os(os).caps(Caps::native(os));
        let shell = if os == Os::Linux { shell.backend(Backend::X11) } else { shell };
        let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
        let desktop = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
        windows.root_info(ViewportInfo { focused: Some(true), inner_rect: Some(desktop), ..ViewportInfo::default() });
        let place = Rect::from_min_size(Pos2::ZERO, Vec2::splat(300.0));
        windows.child_info(ViewportInfo { inner_rect: Some(place), outer_rect: Some(place), ..ViewportInfo::default() });
        let item = RefCell::new(Seen::default());
        let focus_item = Cell::new(false);
        let frame = |inline, dialog, menu| {
            windows.frame(vec![], vec![], |ui| {
                Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
                if inline {
                    let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                    Modal { common: Common::new(), props }.id_salt("inline modal").show(ui, |ui, _| {
                        ui.label("Inline modal");
                        if dialog {
                            let spec = WindowSpec::dialog().level(WindowLevel::Palette);
                            let props = ContainerProps::new().mount(Mount::viewport_with(Overlay::modal(), spec));
                            Modal { common: Common::new(), props }.label("palette modal").id_salt("palette modal").show(ui, |ui, _| {
                                if menu {
                                    let overlay = Overlay::menu().dismiss(Dismiss::new().outside(Outside::Absorb).modal(false));
                                    let props = ContainerProps::new().mount(Mount::Layer(layer_at_the_menu(overlay)));
                                    Modal { common: Common::new(), props }.id_salt("menu").show(ui, |ui, _| {
                                        Probe::new(&item).label("Palette menu item").show(ui);
                                        if focus_item.get()
                                            && let Some(id) = item.borrow().id
                                        {
                                            use craft_ui::runtime::focus::{FocusTarget, request};
                                            request(ui.ctx(), FocusTarget::Id(id));
                                        }
                                    });
                                }
                            });
                        }
                    });
                }
            })
        };
        let first = frame(false, false, false);
        let (tool, builder) = builder_titled(&first, "tool");
        assert_ne!(builder.visible, Some(false), "{os:?}: the ordinary tool palette opens visible");
        let inline: Vec<_> = (0..4).map(|_| frame(true, false, false)).collect();
        let visibility = |frames: &[Out], window| frames.iter().flat_map(|out| visibility_commands(out, window)).collect::<Vec<_>>();
        // On Windows the palette stays beside its owner's modal, and hides for the newer one in another window.
        let hides_first = os != Os::Windows;
        assert_eq!(visibility(&inline, tool), [false][..usize::from(hides_first)], "{os:?}: the tool palette under the inline modal");

        let both: Vec<_> = (0..8).map(|_| frame(true, true, false)).collect();
        let last = both.last().expect("both modals had time to settle");
        let (dialog, _) = builder_titled(last, "palette modal");
        assert_eq!(visibility(&both, dialog), [true], "{os:?}: the palette-level modal appears");
        assert_eq!(visibility(&both, tool), [false][usize::from(hides_first)..], "{os:?}: the tool palette is hidden while both modals show");

        let menu: Vec<_> = (0..4).map(|_| frame(true, true, true)).collect();
        let last = menu.last().expect("the menu had time to settle");
        assert!(texts_of(last, ViewportId::ROOT).iter().any(|(text, _)| text == "Inline modal"), "{os:?}: the inline modal still shows");
        let (popup, builder) =
            last.builders.iter().find(|(id, _)| ![ViewportId::ROOT, tool, dialog].contains(id)).expect("the menu has a popup window");
        let on_top = Some(egui::WindowLevel::AlwaysOnTop);
        assert_eq!(builder.window_level, on_top, "{os:?}: the menu popup stands at the topmost level");
        if os == Os::Linux {
            assert_eq!(builder_titled(last, "palette modal").1.window_level, on_top, "{os:?}: the modal stands at the topmost level");
            assert_eq!(builder_titled(last, "tool").1.window_level, Some(egui::WindowLevel::Normal), "{os:?}: the tool palette is lowered");
        }
        assert_eq!(visibility(&menu, *popup), [true], "{os:?}: the popup appears and never receives a hide command");
        assert!(visibility(&menu, dialog).is_empty(), "{os:?}: the palette-level modal stays visible");
        assert!(visibility(&menu, tool).is_empty(), "{os:?}: the ordinary tool palette stays hidden while the menu shows");

        let activate = |under_modal: bool| {
            windows.app_modal(under_modal.then_some(dialog));
            windows.focus(*popup);
            for _ in 0..4 {
                frame(true, true, true);
            }
            let shown = frame(true, true, true);
            shown.builders.iter().find(|(id, _)| id == popup).expect("the same popup is still mounted");
            let at = item.borrow().rect.center();
            let before = item.borrow().activations;
            windows.send(*popup, vec![moved(at), press(at), release(at)]);
            for _ in 0..4 {
                frame(true, true, true);
            }
            let after_click = item.borrow().activations;

            focus_item.set(true);
            frame(true, true, true);
            focus_item.set(false);
            windows.send(*popup, vec![key_press(egui::Key::Enter, egui::Modifiers::NONE), key_release(egui::Key::Enter)]);
            for _ in 0..4 {
                frame(true, true, true);
            }
            (after_click - before, item.borrow().activations - after_click)
        };
        let (above, below) = (activate(false), activate(true));
        assert_eq!((above.0, below.0), (1, 0), "{os:?}: a click activates the item only while the popup is above the opener's modal");
        assert_eq!((above.1, below.1), (1, 0), "{os:?}: Enter activates the item only while the popup is above the opener's modal");
    }

    check(Os::Windows);
    check(Os::Linux);
}

/// An overlapping menu in the main window stays inline below a palette-level modal, with or without an inline modal
/// in the main window.
#[trial]
fn a_palette_level_modal_stays_above_the_main_windows_menu() {
    fn check(os: Os, inline: bool) {
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())));
        windows.root_env(RootEnv::default().motion(craft_behavior::MotionMode::Off));
        let desktop = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
        windows.root_info(ViewportInfo { focused: Some(true), inner_rect: Some(desktop), ..ViewportInfo::default() });
        let place = Rect::from_min_size(Pos2::ZERO, Vec2::splat(300.0));
        windows.child_info(ViewportInfo { inner_rect: Some(place), outer_rect: Some(place), ..ViewportInfo::default() });
        let frame = |show_inline, dialog| {
            windows.frame(vec![], vec![], |ui| {
                let show_dialog = |ui: &mut egui::Ui| {
                    if dialog {
                        let spec = WindowSpec::dialog().level(WindowLevel::Palette);
                        let props = ContainerProps::new().mount(Mount::viewport_with(Overlay::modal(), spec));
                        Modal { common: Common::new(), props }.label("palette modal").id_salt("palette modal").show(ui, |_, _| {});
                    }
                };
                if show_inline {
                    let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                    Modal { common: Common::new(), props }.id_salt("inline modal").show(ui, |ui, _| {
                        ui.label("Inline modal");
                        show_dialog(ui);
                    });
                } else {
                    show_dialog(ui);
                }
                let overlay = layer_at_the_menu(Overlay::menu().dismiss(Dismiss::new().modal(false)));
                let props = ContainerProps::new().mount(Mount::Layer(overlay));
                Modal { common: Common::new(), props }.id_salt("menu").show(ui, |ui, _| {
                    ui.label("Main menu");
                });
            })
        };
        for _ in 0..4 {
            frame(false, false);
        }
        if inline {
            for _ in 0..4 {
                frame(true, false);
            }
        }
        let frames: Vec<_> = (0..8).map(|_| frame(inline, true)).collect();
        let last = frames.last().expect("the palette-level modal had time to settle");
        let (dialog, _) = builder_titled(last, "palette modal");
        let visibility: Vec<_> = frames.iter().flat_map(|out| visibility_commands(out, dialog)).collect();
        assert_eq!(visibility, [true], "{os:?}, inline modal {inline}: the palette-level modal appears and never receives a hide command");
        assert!(
            frames.iter().all(|out| out.builders.iter().all(|(id, _)| [ViewportId::ROOT, dialog].contains(id))),
            "{os:?}, inline modal {inline}: the menu never opens a window above the palette-level modal"
        );
        assert!(
            texts_of(last, ViewportId::ROOT).iter().any(|(text, _)| text == "Main menu"),
            "{os:?}, inline modal {inline}: the menu still shows in the main window"
        );
        if os == Os::Linux {
            assert!(windows.in_front(dialog, ViewportId::ROOT), "inline modal {inline}: the modal stands above the main window");
        }
    }

    check(Os::Windows, true);
    check(Os::Windows, false);
    check(Os::Linux, true);
    check(Os::Linux, false);
}

/// An overlapping main-window menu returns inline when the palette-level modal appears. The fixture checks that the
/// modal is in front on Linux.
#[trial]
fn a_main_window_menu_returns_inline_when_a_palette_level_modal_overlaps_it() {
    fn check(os: Os) {
        let shell = ShellInfo::default().os(os).caps(Caps::native(os));
        let shell = if os == Os::Linux { shell.backend(Backend::X11) } else { shell };
        let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
        windows.root_env(RootEnv::default().motion(craft_behavior::MotionMode::Off));
        let desktop = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
        windows.root_info(ViewportInfo { focused: Some(true), inner_rect: Some(desktop), ..ViewportInfo::default() });
        let place = Rect::from_min_size(Pos2::ZERO, Vec2::splat(300.0));
        let frame = |menu, dialog| {
            windows.child_info(ViewportInfo { focused: Some(false), inner_rect: Some(place), outer_rect: Some(place), ..ViewportInfo::default() });
            windows.frame(vec![], vec![], |ui| {
                Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
                if dialog {
                    let spec = WindowSpec::dialog().level(WindowLevel::Palette);
                    let props = ContainerProps::new().mount(Mount::viewport_with(Overlay::modal(), spec));
                    Modal { common: Common::new(), props }.label("palette modal").id_salt("palette modal").show(ui, |_, _| {});
                }
                if menu {
                    let overlay = layer_at_the_menu(Overlay::menu().dismiss(Dismiss::new().modal(false)));
                    let props = ContainerProps::new().mount(Mount::Layer(overlay));
                    Modal { common: Common::new(), props }.id_salt("menu").show(ui, |ui, _| {
                        ui.label("Main menu");
                    });
                }
            })
        };
        let first = frame(false, false);
        let (tool, builder) = builder_titled(&first, "tool");
        let mut shown = MenuUnderPalette::palette_shown(&first, builder.visible != Some(false));
        for _ in 0..3 {
            shown = MenuUnderPalette::palette_shown(&frame(false, false), shown);
        }
        for _ in 0..5 {
            shown = MenuUnderPalette::palette_shown(&frame(true, false), shown);
        }
        let opening = frame(true, false);
        shown = MenuUnderPalette::palette_shown(&opening, shown);
        let (lift, _) = MenuUnderPalette::lifted(&opening).expect("the menu has a window over the tool palette");
        assert!(windows.in_front(lift, tool), "{os:?}: the menu window shows above the tool palette");

        let frames: Vec<_> = (0..8).map(|_| frame(true, true)).collect();
        let last = frames.last().expect("the palette-level modal had time to settle");
        let (dialog, _) = builder_titled(last, "palette modal");
        assert!(
            last.builders.iter().all(|(id, _)| [ViewportId::ROOT, tool, dialog].contains(id)),
            "{os:?}: the menu has no window once the palette-level modal shows"
        );
        let opening = frames.iter().find_map(|out| out.builders.iter().find(|(id, _)| *id == dialog)).expect("the palette-level modal opens");
        let visibility: Vec<_> = frames.iter().flat_map(|out| visibility_commands(out, dialog)).collect();
        assert!(!visibility.contains(&false), "{os:?}: the palette-level modal never receives a hide command");
        assert!(opening.1.visible != Some(false) || visibility.contains(&true), "{os:?}: the palette-level modal shows");
        let menu_is_inline = |out: &Out| {
            out.builders.iter().all(|(id, _)| [ViewportId::ROOT, tool, dialog].contains(id))
                && texts_of(out, ViewportId::ROOT).iter().any(|(text, _)| text == "Main menu")
        };
        assert!(menu_is_inline(last), "{os:?}: the menu still shows in the main window");
        if os == Os::Linux {
            assert!(windows.in_front(dialog, ViewportId::ROOT), "the modal is in front of the main window that paints the menu");
        }
        let inline = frames.iter().rposition(|out| !menu_is_inline(out)).map_or(0, |frame| frame + 1);
        assert!(
            frames.iter().skip(inline + 1).all(|out| !visibility_commands(out, tool).any(|shown| shown)),
            "{os:?}: the tool palette receives no show command after the menu settles inline"
        );
        let shown = frames.iter().fold(shown, |shown, out| MenuUnderPalette::palette_shown(out, shown));
        assert!(!shown, "{os:?}: the tool palette is hidden in the last frame");
    }

    check(Os::Windows);
    check(Os::Linux);
}

/// A main window with a floating document window over its middle, and app-modal dialogs in the main window.
struct DialogUnderDocument {
    windows: Windows,
    /// The window over the middle, a document unless a trial puts a tool palette there.
    floating: WindowSpec,
    system: Arc<FakeSystem>,
    /// Whether the main window has the focus; the document's never does unless the kit gives it the focus.
    focused: Cell<bool>,
    dialogs: Cell<usize>,
    opacity: Cell<f32>,
    /// Whether a tooltip of the main window shows after the dialogs.
    tooltip: Cell<bool>,
    /// Whether the body of the dialog opened last runs first.
    top_first: Cell<bool>,
    /// How far to the right of the middle the document stands.
    aside: Cell<f32>,
    /// Whether a tool palette stands over the middle too.
    tools: Cell<bool>,
    /// Whether the dialogs fill the main window.
    full_window: Cell<bool>,
    /// Whether the main window is full screen.
    fullscreen: Cell<bool>,
}

impl DialogUnderDocument {
    const TITLES: [&str; 2] = ["Levels", "Alert"];

    fn on(os: Os) -> Self {
        Self::with(os, WindowSpec::document().level(WindowLevel::Palette).owned(true))
    }

    fn with(os: Os, floating: WindowSpec) -> Self {
        let system = Arc::new(FakeSystem::new());
        let shell = ShellInfo::default().os(os).caps(Caps::native(os));
        let shell = if os == Os::Linux { shell.backend(Backend::X11) } else { shell };
        let windows = Windows::with(InstallSpec::new(shell, system.clone()));
        windows.root_env(RootEnv::default().motion(craft_behavior::MotionMode::Off));
        let bed = DialogUnderDocument {
            windows,
            floating,
            system,
            focused: Cell::new(true),
            dialogs: Cell::new(0),
            opacity: Cell::new(1.0),
            tooltip: Cell::new(false),
            top_first: Cell::new(false),
            aside: Cell::new(0.0),
            tools: Cell::new(false),
            full_window: Cell::new(false),
            fullscreen: Cell::new(false),
        };
        after_frames(4, || bed.frame());
        bed
    }

    fn frame(&self) -> Out {
        let desktop = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
        self.windows.root_info(ViewportInfo {
            focused: Some(self.focused.get()),
            fullscreen: Some(self.fullscreen.get()),
            inner_rect: Some(desktop),
            ..ViewportInfo::default()
        });
        let place = Rect::from_center_size(desktop.center(), Vec2::splat(500.0));
        // The passes of the windows shown next report this place.
        let stands_at = |place: Rect| {
            self.windows.child_info(ViewportInfo {
                focused: Some(false),
                inner_rect: Some(place),
                outer_rect: Some(place),
                ..ViewportInfo::default()
            });
        };
        let document = place.translate(Vec2::new(self.aside.get(), 0.0));
        // The root's input lists every window at the one place given before the frame.
        stands_at(if self.tools.get() { place } else { document });
        self.windows.frame(vec![], vec![], |ui| {
            stands_at(document);
            Palette::new("document", Some(self.floating.clone())).show(ui, |_, _| {});
            stands_at(place);
            if self.tools.get() {
                Palette::new("tools", Some(WindowSpec::tool().owned(true))).show(ui, |_, _| {});
            }
            let mut titles = Self::TITLES[..self.dialogs.get()].to_vec();
            if self.top_first.get() {
                titles.reverse();
            }
            for title in &titles {
                let overlay = if self.full_window.get() { Overlay::full_window(FocusPolicy::DIALOG) } else { Overlay::modal().movable(true) };
                let overlay = overlay.opacity(self.opacity.get());
                let props = ContainerProps::new().mount(Mount::Layer(overlay)).header(craft_ui::contract::HeaderRegion::new());
                Modal { common: Common::new(), props }.id_salt(title).show(ui, |ui, _| {
                    ui.label(*title);
                });
            }
            if self.tooltip.get() {
                let props = ContainerProps::new().mount(Mount::Layer(layer_at_the_menu(Overlay::tooltip())));
                Modal { common: Common::new(), props }.id_salt("tooltip").show(ui, |ui, _| {
                    ui.label("tooltip");
                });
            }
        })
    }

    /// The user clicks the document window, which comes in front of the dialogs' windows.
    fn click_document(&self) {
        let document = builder_titled(&self.frame(), "document").0;
        self.windows.focus(document);
    }

    /// Checks that the next frames bring the upper dialog in front in a later frame than the lower one, which stands above
    /// the document.
    fn raises_in_order(&self, when: &str) {
        let frames: Vec<Out> = (0..8).map(|_| self.frame()).collect();
        let last = frames.last().expect("the dialogs had time to settle");
        let document = builder_titled(last, "document").0;
        let [lower, upper] =
            Self::TITLES.map(|title| Self::lifted(last, title).unwrap_or_else(|| panic!("{when}: {title} shows in a window of its own")));
        let raised = |window: ViewportId| frames.iter().rposition(|out| out.raises(window) > 0);
        assert!(raised(upper) > raised(lower), "{when}: the lower dialog comes in frame {:?}, the upper in {:?}", raised(lower), raised(upper));
        assert!(self.windows.in_front(lower, document) && self.windows.in_front(upper, lower), "{when}: they stand in the dialogs' order");
    }

    /// The window above the document that belongs to the dialog `title`. A dialog's window also paints the dialogs above it,
    /// after its own dialog, so the first title it paints is its own.
    fn lifted(out: &Out, title: &str) -> Option<ViewportId> {
        let document = builder_titled(out, "document").0;
        let mut others = out.builders.iter().map(|(id, _)| *id).filter(|id| ![ViewportId::ROOT, document].contains(id));
        let own_title = |id: ViewportId| texts_of(out, id).into_iter().map(|(text, _)| text).find(|text| Self::TITLES.contains(&text.as_str()));
        others.find(|id| own_title(*id).as_deref() == Some(title))
    }
}

/// A dialog of the main window shows above a floating document window, which keeps its place in front of the main window:
/// the document is neither lowered, hidden nor covered by a raised main window. A second dialog shows above the first,
/// and a click that brings the document forward brings the dialogs in front of it again (photocraft#27049).
#[trial]
fn a_dialog_shows_above_a_floating_document_that_stays_in_front_of_the_main_window() {
    for os in [Os::Windows, Os::Linux, Os::Mac] {
        let bed = DialogUnderDocument::on(os);
        let (document, before) = builder_titled(&bed.frame(), "document").clone_level();
        bed.dialogs.set(1);
        let frames: Vec<Out> = (0..8).map(|_| bed.frame()).collect();
        for out in &frames {
            assert_eq!(builder_titled(out, "document").1.window_level, before, "{os:?}: the document keeps its level under the dialog");
            assert!(visibility_commands(out, document).all(|shown| shown), "{os:?}: the document stays shown under the dialog");
            assert!(
                !out.commands.iter().any(|(id, command)| *id == ViewportId::ROOT && matches!(command, ViewportCommand::WindowLevel(_))),
                "{os:?}: the main window is not raised over the document"
            );
        }
        let last = frames.last().expect("the dialog had time to settle");
        let levels = DialogUnderDocument::lifted(last, "Levels").unwrap_or_else(|| panic!("{os:?}: the dialog shows in a window of its own"));
        assert!(bed.windows.in_front(levels, document), "{os:?}: the dialog is in front of the document");

        bed.dialogs.set(2);
        let last = after_frames(8, || bed.frame());
        let alert = DialogUnderDocument::lifted(&last, "Alert").unwrap_or_else(|| panic!("{os:?}: the second dialog shows in a window of its own"));
        assert_eq!(DialogUnderDocument::lifted(&last, "Levels"), Some(levels), "{os:?}: the first dialog stays above the document");
        assert!(bed.windows.in_front(alert, levels), "{os:?}: the second dialog is in front of the first");

        bed.windows.focus(document);
        after_frames(8, || bed.frame());
        assert!(bed.windows.in_front(levels, document), "{os:?}: a click on the document leaves the dialog in front of it");
        assert!(bed.windows.in_front(alert, levels), "{os:?}: and the second dialog in front of the first");
    }
}

/// Off Windows a tool palette hides under a dialog of the main window, so the dialog over it opens no window of its own,
/// not even for the frame before the palette hides.
#[trial]
fn a_dialog_over_a_tool_palette_opens_no_window_of_its_own() {
    for os in [Os::Linux, Os::Mac] {
        let bed = DialogUnderDocument::with(os, WindowSpec::tool());
        let palette = builder_titled(&bed.frame(), "document").0;
        bed.dialogs.set(1);
        for at in 0..8 {
            let out = bed.frame();
            assert!(texts_of(&out, ViewportId::ROOT).iter().any(|(text, _)| text == "Levels"), "{os:?}: the dialog shows in frame {at}");
            assert!(out.builders.iter().all(|(id, _)| [ViewportId::ROOT, palette].contains(id)), "{os:?}: only in the main window in frame {at}");
        }
    }
}

/// A document window without an owner that keeps it above the main window, which stands on top of the ordinary windows,
/// does not cover the main window's dialog either: the dialog's window is topmost too.
#[trial]
fn a_dialog_shows_above_a_floating_document_without_an_owner() {
    for os in [Os::Windows, Os::Linux, Os::Mac] {
        let bed = DialogUnderDocument::with(os, WindowSpec::document().level(WindowLevel::Palette));
        bed.dialogs.set(1);
        let last = after_frames(8, || bed.frame());
        let document = builder_titled(&last, "document").0;
        let dialog = DialogUnderDocument::lifted(&last, "Levels").unwrap_or_else(|| panic!("{os:?}: the dialog shows in a window of its own"));
        assert!(bed.windows.in_front(dialog, document), "{os:?}: the dialog is in front of the document");
        bed.click_document();
        after_frames(8, || bed.frame());
        assert!(bed.windows.in_front(dialog, document), "{os:?}: also after a click on the document");
    }
}

/// Of two dialogs that open in one frame, the upper one comes in front in a later frame than the lower one, both when they
/// open and when a click brings the document forward: a window system gets one frame's raises in no set order.
#[trial]
fn dialogs_opened_together_come_in_front_of_a_floating_document_one_after_the_other() {
    for os in [Os::Windows, Os::Linux, Os::Mac] {
        let bed = DialogUnderDocument::on(os);
        bed.dialogs.set(2);
        bed.raises_in_order("opened");
        bed.click_document();
        bed.raises_in_order("after a click on the document");
    }
}

/// The same holds where the app shows the upper dialog's body before the lower one's.
#[trial]
fn a_dialog_shown_before_the_one_beneath_it_still_comes_in_front_after_it() {
    for os in [Os::Windows, Os::Linux, Os::Mac] {
        let bed = DialogUnderDocument::on(os);
        bed.top_first.set(true);
        bed.dialogs.set(1);
        after_frames(8, || bed.frame());
        bed.dialogs.set(2);
        after_frames(8, || bed.frame());
        bed.click_document();
        bed.raises_in_order("after a click on the document");
    }
}

/// On Windows the document and the dialog above it keep their level and owner while another app is active, so neither
/// goes behind the main window or in front of that app (photocraft#27049).
#[trial]
fn a_dialog_and_its_document_keep_their_places_while_the_app_is_inactive() {
    let bed = DialogUnderDocument::on(Os::Windows);
    bed.dialogs.set(1);
    let active = after_frames(8, || bed.frame());
    let dialog = DialogUnderDocument::lifted(&active, "Levels").expect("the dialog shows above the document");
    bed.system.set_app_active(Some(false));
    bed.focused.set(false);
    for _ in 0..8 {
        let away = bed.frame();
        for title in ["document", "Levels"] {
            let id = if title == "document" { builder_titled(&away, title).0 } else { dialog };
            let builder = &away.builders.iter().find(|(shown, _)| *shown == id).unwrap_or_else(|| panic!("{title} stays shown")).1;
            assert_eq!((builder.window_level, builder.owner), (Some(egui::WindowLevel::Normal), Some(ViewportId::ROOT)), "{title}");
            assert!(
                !away.commands.iter().any(|(to, command)| *to == id && matches!(command, ViewportCommand::WindowLevel(_))),
                "{title} is not moved"
            );
        }
    }
}

/// A dialog over a tool palette alone, which cannot show above that palette while another app is active or while it is
/// translucent, leaves a floating document beside it shown.
#[trial]
fn a_dialog_over_a_tool_palette_leaves_a_document_beside_it_shown_on_windows() {
    let inactive = |bed: &DialogUnderDocument| {
        bed.system.set_app_active(Some(false));
        bed.focused.set(false);
    };
    let translucent = |bed: &DialogUnderDocument| bed.opacity.set(0.6);
    type Change<'a> = &'a dyn Fn(&DialogUnderDocument);
    let cases: [(&str, Change); 2] = [("another app is active", &inactive), ("the dialog is translucent", &translucent)];
    for (case, change) in cases {
        let bed = DialogUnderDocument::on(Os::Windows);
        bed.aside.set(1000.0);
        bed.tools.set(true);
        after_frames(4, || bed.frame());
        bed.dialogs.set(1);
        let opened = after_frames(8, || bed.frame());
        assert!(DialogUnderDocument::lifted(&opened, "Levels").is_some(), "{case}: the dialog showed above the palette before");
        let document = builder_titled(&opened, "document").0;
        change(&bed);
        let frames: Vec<Out> = (0..8).map(|_| bed.frame()).collect();
        assert_eq!(DialogUnderDocument::lifted(&frames[7], "Levels"), None, "{case}: the dialog stays in the main window");
        assert!(frames.iter().flat_map(|out| visibility_commands(out, document)).all(|shown| shown), "{case}: the document stays shown");
    }
}

/// A dialog that shows only in the main window, because it fills that window or the window is full screen, makes a floating
/// document over it make way and leaves one beside it as it is. One that fills the window is under a document over any part
/// of the window.
#[trial]
fn only_a_document_over_a_dialog_of_the_main_window_makes_way_for_it() {
    for os in [Os::Windows, Os::Linux, Os::Mac] {
        // At 500 points aside the document is over the main window's edge, clear of what the dialog shows in the middle.
        let cases = [(true, 0.0, true), (true, 500.0, true), (true, 1000.0, false), (false, 0.0, true), (false, 500.0, false)];
        for (full_window, aside, makes_way) in cases {
            let case = format!("{os:?}, full-window dialog: {full_window}, document {aside} points aside");
            let bed = DialogUnderDocument::with(os, WindowSpec::document().level(WindowLevel::Palette).owned(true).over_full_screen(true));
            bed.full_window.set(full_window);
            bed.fullscreen.set(!full_window);
            bed.aside.set(aside);
            let (document, before) = builder_titled(&after_frames(4, || bed.frame()), "document").clone_level();
            bed.dialogs.set(1);
            let frames: Vec<Out> = (0..8).map(|_| bed.frame()).collect();
            let hidden = frames.iter().flat_map(|out| visibility_commands(out, document)).last() == Some(false);
            let lowered = frames.iter().any(|out| builder_titled(out, "document").1.window_level != before);
            assert_eq!(DialogUnderDocument::lifted(&frames[7], "Levels"), None, "{case}: the dialog shows only in the main window");
            assert_eq!(hidden || lowered, makes_way, "{case}: the document makes way only over the dialog");
        }
    }
}

/// A dialog dragged over a floating document follows the pointer: its window lags the pointer by at most the steps of the
/// last frames and never swings past it, and it ends with the pressed point under the pointer (photocraft#27049).
#[trial]
fn a_dialog_dragged_over_a_floating_document_follows_the_pointer() {
    for os in [Os::Windows, Os::Linux] {
        let bed = DialogUnderDocument::on(os);
        bed.dialogs.set(1);
        let opened = after_frames(8, || bed.frame());
        let dialog = DialogUnderDocument::lifted(&opened, "Levels").expect("the dialog shows above the document");
        let place = || bed.windows.facts(dialog).inner_rect.expect("the dialog's window has a place").min;
        let (start, grab) = (place(), Vec2::new(40.0, 10.0));
        let step = Vec2::new(-6.0, 4.0);
        // The window system reports the pointer in the window it is over, wherever that window is by then.
        let send = |event: fn(Pos2) -> Event, pointer: Pos2| bed.windows.send(dialog, vec![event((pointer - place()).to_pos2())]);
        send(moved, start + grab);
        bed.frame();
        send(press, start + grab);
        bed.frame();
        for at in 1..=24 {
            let pointer = start + grab + step * at as f32;
            send(moved, pointer);
            bed.frame();
            let lag = (pointer - grab - place()).dot(step.normalized()) / step.length();
            assert!((-0.5..=4.5).contains(&lag), "{os:?}: {lag} steps behind the pointer after {at} steps");
        }
        let end = start + grab + step * 24.0;
        // The window catches up under a pointer that stands still, and the release repeats the pointer's last move in it.
        let last = (end - place()).to_pos2();
        bed.windows.send(dialog, vec![moved(last)]);
        after_frames(4, || bed.frame());
        bed.windows.send(dialog, vec![release(last)]);
        after_frames(3, || bed.frame());
        assert!((place() + grab - end).length() < 1.0, "{os:?}: the pressed point ends under the pointer");
    }
}

/// A dialog whose own window cannot open stays reachable: the floating document makes way for it, hidden where its owner
/// keeps it above the main window and lowered elsewhere, and returns once the dialog closes.
#[trial]
fn a_floating_document_makes_way_for_a_dialog_that_cannot_show_above_it() {
    for os in [Os::Windows, Os::Linux] {
        let bed = DialogUnderDocument::on(os);
        bed.dialogs.set(1);
        let opened = after_frames(8, || bed.frame());
        let dialog = DialogUnderDocument::lifted(&opened, "Levels").expect("the dialog shows above the document");
        let (document, before) = builder_titled(&opened, "document").clone_level();
        bed.dialogs.set(0);
        after_frames(4, || bed.frame());
        bed.windows.refuse(dialog);
        bed.dialogs.set(1);
        let frames: Vec<Out> = (0..8).map(|_| bed.frame()).collect();
        let hidden = frames.iter().flat_map(|out| visibility_commands(out, document)).last() == Some(false);
        let level = builder_titled(frames.last().expect("the dialog had time to settle"), "document").1.window_level;
        assert!(hidden || level != before, "{os:?}: the document makes way for the dialog");
        let built = |out: &Out| out.builders.iter().any(|(id, _)| *id == dialog);
        let opening = frames.iter().rposition(built).expect("the dialog's window was asked for");
        let next = &frames[opening + 1];
        let made_way = visibility_commands(next, document).last() == Some(false) || builder_titled(next, "document").1.window_level != before;
        assert!(made_way, "{os:?}: at once in the frame after the window failed to open");
        bed.dialogs.set(0);
        let frames: Vec<Out> = (0..8).map(|_| bed.frame()).collect();
        let shown = frames.iter().flat_map(|out| visibility_commands(out, document)).last();
        let level = builder_titled(frames.last().expect("the document had time to return"), "document").1.window_level;
        assert_eq!((shown.unwrap_or(true), level), (true, before), "{os:?}: the document returns to its place");
    }
}

/// A translucent dialog stays in the main window on Windows, so the floating document makes way for it, and returns once
/// the dialog closes.
#[trial]
fn a_floating_document_makes_way_for_a_translucent_dialog_on_windows() {
    let bed = DialogUnderDocument::on(Os::Windows);
    let document = builder_titled(&bed.frame(), "document").0;
    let shown = |frames: &[Out]| frames.iter().flat_map(|out| visibility_commands(out, document)).collect::<Vec<bool>>();
    bed.opacity.set(0.6);
    bed.dialogs.set(1);
    let frames: Vec<Out> = (0..8).map(|_| bed.frame()).collect();
    let last = frames.last().expect("the dialog had time to settle");
    assert_eq!(DialogUnderDocument::lifted(last, "Levels"), None, "the dialog has no window of its own");
    assert_eq!(shown(&frames), [false], "the document hides once and stays so, so it does not cover the dialog");
    bed.dialogs.set(0);
    let frames: Vec<Out> = (0..8).map(|_| bed.frame()).collect();
    assert_eq!(shown(&frames), [true], "the document returns");
}

/// Another layer that shows after the dialog in the main window leaves the document and the dialog above it as they are.
#[trial]
fn a_tooltip_shown_after_a_dialog_keeps_the_document_in_place() {
    for os in [Os::Windows, Os::Linux, Os::Mac] {
        let bed = DialogUnderDocument::on(os);
        bed.dialogs.set(1);
        let opened = after_frames(8, || bed.frame());
        let (document, before) = builder_titled(&opened, "document").clone_level();
        bed.tooltip.set(true);
        for out in (0..6).map(|_| bed.frame()) {
            assert!(texts_of(&out, ViewportId::ROOT).iter().any(|(text, _)| text == "tooltip"), "{os:?}: the tooltip shows");
            assert!(visibility_commands(&out, document).all(|shown| shown), "{os:?}: the document stays shown");
            assert_eq!(builder_titled(&out, "document").1.window_level, before, "{os:?}: the document keeps its level");
            assert!(DialogUnderDocument::lifted(&out, "Levels").is_some(), "{os:?}: the dialog stays above the document");
        }
    }
}

/// A window and the level it was built at.
trait CloneLevel {
    fn clone_level(self) -> (ViewportId, Option<egui::WindowLevel>);
}

impl CloneLevel for (ViewportId, &ViewportBuilder) {
    fn clone_level(self) -> (ViewportId, Option<egui::WindowLevel>) {
        (self.0, self.1.window_level)
    }
}

/// A main-window menu lifted over a palette-level document loses its topmost level under an inline modal.
#[trial]
fn a_lifted_main_window_menu_lowers_under_an_inline_modal() {
    for os in [Os::Windows, Os::Linux] {
        let shell = ShellInfo::default().os(os).caps(Caps::native(os));
        let shell = if os == Os::Linux { shell.backend(Backend::X11) } else { shell };
        let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
        windows.root_env(RootEnv::default().motion(craft_behavior::MotionMode::Off));
        let desktop = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
        windows.root_info(ViewportInfo { focused: Some(true), inner_rect: Some(desktop), ..ViewportInfo::default() });
        let place = Rect::from_min_size(Pos2::ZERO, Vec2::splat(300.0));
        let frame = |menu, modal| {
            windows.child_info(ViewportInfo { focused: Some(false), inner_rect: Some(place), outer_rect: Some(place), ..ViewportInfo::default() });
            windows.frame(vec![], vec![], |ui| {
                Palette::new("document", Some(WindowSpec::document().level(WindowLevel::Palette))).show(ui, |_, _| {});
                if menu {
                    let overlay = layer_at_the_menu(Overlay::menu().dismiss(Dismiss::new().modal(false)));
                    let props = ContainerProps::new().mount(Mount::Layer(overlay));
                    Modal { common: Common::new(), props }.id_salt("menu").show(ui, |ui, _| {
                        ui.label("Main menu");
                    });
                }
                if modal {
                    let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                    Modal { common: Common::new(), props }.id_salt("inline modal").show(ui, |ui, _| {
                        ui.label("Inline modal");
                    });
                }
            })
        };
        for _ in 0..4 {
            frame(false, false);
        }
        let opening = after_frames(6, || frame(true, false));
        let document = builder_titled(&opening, "document").0;
        let is_menu_window = |id| ![ViewportId::ROOT, document].contains(&id);
        let (lift, builder) = opening.builders.iter().find(|(id, _)| is_menu_window(*id)).expect("the menu has a lifted window");
        let on_top = Some(egui::WindowLevel::AlwaysOnTop);
        assert_eq!(builder.window_level, on_top, "{os:?}: the menu window opens at the topmost level");

        let frames: Vec<_> = (0..8).map(|_| frame(true, true)).collect();
        let last = frames.last().expect("the inline modal had time to settle");
        assert!(texts_of(last, ViewportId::ROOT).iter().any(|(text, _)| text == "Inline modal"), "{os:?}: the modal shows in the main window");
        assert!(
            last.builders.iter().all(|(id, builder)| id != lift || builder.window_level != on_top),
            "{os:?}: the menu window does not stay topmost under the inline modal"
        );
        let normal = Some(egui::WindowLevel::Normal);
        let lowered = frames
            .iter()
            .position(|out| out.builders.iter().any(|(id, builder)| id == lift && builder.window_level == normal))
            .expect("the lifted menu's builder drops to the normal level");
        // The document's level change makes it eligible for restacking on the next frame.
        assert!(
            frames[lowered..].iter().all(|out| !out.commands.contains(&(*lift, ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop)))),
            "{os:?}: the lowered menu receives no topmost command"
        );
    }
}

/// A menu in its own popup window loses its topmost level when an inline modal opens inside the palette that opened it.
#[trial]
fn a_palette_dialogs_popup_lowers_under_its_inline_modal() {
    for os in [Os::Windows, Os::Linux] {
        let shell = ShellInfo::default().os(os).caps(Caps::native(os));
        let shell = if os == Os::Linux { shell.backend(Backend::X11) } else { shell };
        let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
        windows.root_env(RootEnv::default().motion(craft_behavior::MotionMode::Off));
        let desktop = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
        windows.root_info(ViewportInfo { focused: Some(true), inner_rect: Some(desktop), ..ViewportInfo::default() });
        let place = Rect::from_min_size(Pos2::ZERO, Vec2::splat(300.0));
        windows.child_info(ViewportInfo { focused: Some(false), inner_rect: Some(place), outer_rect: Some(place), ..ViewportInfo::default() });
        let frame = |menu, modal| {
            windows.frame(vec![], vec![], |ui| {
                let spec = WindowSpec::dialog().level(WindowLevel::Palette);
                let props = ContainerProps::new().mount(Mount::viewport_with(Overlay::modal(), spec));
                Modal { common: Common::new(), props }.label("palette modal").id_salt("palette modal").show(ui, |ui, _| {
                    if menu {
                        let overlay = layer_at_the_menu(Overlay::menu().dismiss(Dismiss::new().modal(false)));
                        let props = ContainerProps::new().mount(Mount::Layer(overlay));
                        Modal { common: Common::new(), props }.id_salt("menu").show(ui, |ui, _| {
                            ui.label("Palette menu");
                        });
                    }
                    if modal {
                        let props = ContainerProps::new().mount(Mount::FullWindow);
                        Modal { common: Common::new(), props }.id_salt("inline modal").show(ui, |ui, _| {
                            ui.label("Inline modal");
                        });
                    }
                });
            })
        };
        for _ in 0..8 {
            frame(false, false);
        }
        let opening = after_frames(6, || frame(true, false));
        let dialog = builder_titled(&opening, "palette modal").0;
        let (popup, builder) = opening.builders.iter().find(|(id, _)| ![ViewportId::ROOT, dialog].contains(id)).expect("the menu has a popup window");
        let on_top = Some(egui::WindowLevel::AlwaysOnTop);
        assert_eq!(builder.window_level, on_top, "{os:?}: the menu popup opens at the topmost level");

        let last = after_frames(8, || frame(true, true));
        assert!(texts_of(&last, dialog).iter().any(|(text, _)| text == "Inline modal"), "{os:?}: the modal shows inside the dialog");
        let (_, builder) = last.builders.iter().find(|(id, _)| id == popup).expect("the menu keeps its popup window");
        assert_ne!(builder.window_level, on_top, "{os:?}: the menu popup does not stay topmost under the inline modal");
    }
}

/// An app-reported modal lowers a popup already open in its viewport and lets a popup it opens stay topmost.
#[trial]
fn a_palette_dialogs_popup_lowers_under_its_app_modal() {
    let windows = on_x11();
    windows.root_env(RootEnv::default().motion(craft_behavior::MotionMode::Off));
    let desktop = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
    windows.root_info(ViewportInfo { focused: Some(true), inner_rect: Some(desktop), ..ViewportInfo::default() });
    let place = Rect::from_min_size(Pos2::ZERO, Vec2::splat(300.0));
    windows.child_info(ViewportInfo { focused: Some(false), inner_rect: Some(place), outer_rect: Some(place), ..ViewportInfo::default() });
    let menu = |ui: &mut egui::Ui, name: &'static str| {
        let overlay = layer_at_the_menu(Overlay::menu().dismiss(Dismiss::new().modal(false)));
        let props = ContainerProps::new().mount(Mount::Layer(overlay));
        Modal { common: Common::new(), props }.id_salt(name).show(ui, |ui, _| {
            ui.label(name);
        });
    };
    let frame = |early, modal, late| {
        windows.frame(vec![], vec![], |ui| {
            let spec = WindowSpec::dialog().level(WindowLevel::Palette);
            let props = ContainerProps::new().mount(Mount::viewport_with(Overlay::modal(), spec));
            Modal { common: Common::new(), props }.label("palette modal").id_salt("palette modal").show(ui, |ui, _| {
                if early {
                    menu(ui, "Early menu");
                }
                if modal {
                    egui::Modal::new(egui::Id::unique("app modal")).show(ui.ctx(), |ui| {
                        ui.label("App modal");
                        if late {
                            menu(ui, "Late menu");
                        }
                    });
                }
            });
        })
    };
    let level = |out: &Out, window| out.builders.iter().find(|(id, _)| *id == window).expect("the popup window stays mounted").1.window_level;
    for _ in 0..8 {
        frame(false, false, false);
    }
    let opening = after_frames(6, || frame(true, false, false));
    let dialog = builder_titled(&opening, "palette modal").0;
    let early = popup_window(&opening, dialog).expect("the early menu has a popup window");
    let on_top = Some(egui::WindowLevel::AlwaysOnTop);
    assert_eq!(level(&opening, early), on_top, "the early popup opens at the topmost level");

    windows.app_modal(Some(dialog));
    let under = after_frames(8, || frame(true, true, false));
    assert!(texts_of(&under, dialog).iter().any(|(text, _)| text == "App modal"), "the app modal shows in the palette dialog");
    let normal = Some(egui::WindowLevel::Normal);
    assert_eq!(level(&under, early), normal, "the app modal lowers the early popup");

    let after = after_frames(6, || frame(true, true, true));
    let late = after
        .builders
        .iter()
        .map(|(id, _)| *id)
        .find(|id| ![ViewportId::ROOT, dialog, early].contains(id))
        .expect("the late menu has its own popup window");
    assert_eq!(level(&after, late), on_top, "the popup opened by the app modal stays topmost");
    assert_eq!(level(&after, early), normal, "the early popup stays lowered");
}

/// An overlapping menu stays inline when a palette-level modal opens from the document, with or without an inline
/// modal in the document. The fixture checks that the palette-level modal is in front on Linux.
#[trial]
fn a_document_windows_menu_stays_inline_with_an_overlapping_palette_level_modal() {
    fn check(os: Os, inline: bool) {
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())));
        windows.root_env(RootEnv::default().motion(craft_behavior::MotionMode::Off));
        windows.root_info(ViewportInfo { focused: Some(true), ..ViewportInfo::default() });
        let place = Rect::from_min_size(Pos2::ZERO, Vec2::splat(300.0));
        windows.child_info(ViewportInfo { inner_rect: Some(place), outer_rect: Some(place), ..ViewportInfo::default() });
        let frame = |show_inline, dialog| {
            windows.frame(vec![], vec![], |ui| {
                Palette::new("document", Some(WindowSpec::document())).show(ui, |ui, _| {
                    let show_dialog = |ui: &mut egui::Ui| {
                        if dialog {
                            let spec = WindowSpec::dialog().level(WindowLevel::Palette);
                            let props = ContainerProps::new().mount(Mount::viewport_with(Overlay::modal(), spec));
                            Modal { common: Common::new(), props }.label("palette modal").id_salt("palette modal").show(ui, |_, _| {});
                        }
                    };
                    if show_inline {
                        let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                        Modal { common: Common::new(), props }.id_salt("inline modal").show(ui, |ui, _| {
                            ui.label("Inline modal");
                            show_dialog(ui);
                        });
                    } else {
                        show_dialog(ui);
                    }
                    let overlay = layer_at_the_menu(Overlay::menu().dismiss(Dismiss::new().modal(false)));
                    let props = ContainerProps::new().mount(Mount::Layer(overlay));
                    Modal { common: Common::new(), props }.id_salt("menu").show(ui, |ui, _| {
                        ui.label("Document menu");
                    });
                });
            })
        };
        let opening: Vec<_> = (0..4).map(|_| frame(false, false)).collect();
        let document = builder_titled(opening.last().expect("the document had time to settle"), "document").0;
        if inline {
            for _ in 0..4 {
                frame(true, false);
            }
        }
        let frames: Vec<_> = (0..8).map(|_| frame(inline, true)).collect();
        let last = frames.last().expect("the palette-level modal had time to settle");
        let (dialog, _) = builder_titled(last, "palette modal");
        // The modal window shows as its builder opens it or by a later command.
        let opening = frames.iter().find_map(|out| out.builders.iter().find(|(id, _)| *id == dialog)).map(|(_, builder)| builder.visible);
        let visibility: Vec<_> = frames.iter().flat_map(|out| visibility_commands(out, dialog)).collect();
        assert!(!visibility.contains(&false), "{os:?}, inline modal {inline}: the palette-level modal never receives a hide command");
        let shown = visibility.last().copied().unwrap_or(opening != Some(Some(false)));
        assert!(shown, "{os:?}, inline modal {inline}: the palette-level modal appears");
        assert!(
            frames.iter().all(|out| out.builders.iter().all(|(id, _)| [ViewportId::ROOT, document, dialog].contains(id))),
            "{os:?}, inline modal {inline}: the menu never opens a window of its own"
        );
        assert!(
            texts_of(last, document).iter().any(|(text, _)| text == "Document menu"),
            "{os:?}, inline modal {inline}: the menu still shows in the document window"
        );
        if os == Os::Linux {
            assert!(windows.in_front(dialog, document), "inline modal {inline}: the modal is in front of the document that paints the menu");
        }
    }

    check(Os::Windows, true);
    check(Os::Windows, false);
    check(Os::Linux, true);
    check(Os::Linux, false);
}

/// A Windows palette's popup hides under its document owner's modal and returns when that modal closes. A newer modal
/// in the palette brings the palette back while its older popup stays hidden.
#[trial]
fn a_windows_palettes_popup_hides_while_the_palettes_document_owner_holds_a_modal() {
    let os = Os::Windows;
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())));
    windows.root_info(ViewportInfo { focused: Some(true), ..ViewportInfo::default() });
    let place = Rect::from_min_size(Pos2::ZERO, Vec2::splat(300.0));
    windows.child_info(ViewportInfo { inner_rect: Some(place), outer_rect: Some(place), ..ViewportInfo::default() });
    let frame = |modal| {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("document", Some(WindowSpec::document())).show(ui, |ui, _| {
                Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| {
                    let overlay = layer_at_the_menu(Overlay::menu().dismiss(Dismiss::new().modal(false)));
                    let props = ContainerProps::new().mount(Mount::Layer(overlay));
                    Modal { common: Common::new(), props }.id_salt("menu").show(ui, |ui, _| {
                        ui.label("Palette menu");
                    });
                });
                if modal {
                    let props = ContainerProps::new().mount(Mount::Layer(Overlay::full_window(FocusPolicy::DIALOG)));
                    Modal { common: Common::new(), props }.id_salt("inline modal").show(ui, |_, _| {});
                }
            });
        })
    };
    let settle = |modal| (0..4).map(|_| frame(modal)).collect::<Vec<_>>();
    let opening = settle(false);
    let last = opening.last().expect("the palette and popup had time to settle");
    let document = builder_titled(last, "document").0;
    let (tool, builder) = builder_titled(last, "tool");
    assert_eq!(builder.owner, Some(document));
    let (popup, builder) =
        last.builders.iter().find(|(id, _)| ![ViewportId::ROOT, document, tool].contains(id)).expect("the menu has a popup window");
    let popup = *popup;
    assert_eq!(builder.owner, None, "the popup has no OS owner");
    let visibility = |frames: &[Out], window| frames.iter().flat_map(|out| visibility_commands(out, window)).collect::<Vec<_>>();
    assert_eq!(visibility(&opening, popup), [true], "the popup shows before the modal opens");

    let under_modal = settle(true);
    assert!(under_modal.iter().all(|out| out.builders.iter().any(|(id, _)| *id == popup)), "the menu stays mounted under the modal");
    assert_eq!(visibility(&under_modal, tool), [false], "the inline modal hides the palette");
    assert_eq!(visibility(&under_modal, popup), [false], "the popup hides with the palette");

    let closed = settle(false);
    assert_eq!(visibility(&closed, tool), [true], "the palette returns after the modal closes");
    assert_eq!(visibility(&closed, popup), [true], "the same popup returns with the palette");

    assert_eq!(visibility(&settle(true), popup), [false], "the document modal hides the popup again");
    windows.app_modal(Some(tool));
    let newer_modal = settle(true);
    assert_eq!(visibility(&newer_modal, tool), [true], "the palette returns when it holds a newer modal");
    assert!(newer_modal.iter().all(|out| out.builders.iter().any(|(id, _)| *id == popup)), "the older popup stays mounted");
    assert!(visibility(&newer_modal, popup).is_empty(), "the older popup stays hidden beneath the palette's modal");
}

/// A newer modal in a Windows palette's popup brings the popup back above the document owner's modal.
#[trial]
fn a_windows_palettes_popup_reshows_when_it_opens_its_own_modal() {
    let os = Os::Windows;
    let shell = ShellInfo::default().os(os).backend(Backend::X11).caps(Caps::native(os));
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
    windows.root_info(ViewportInfo { focused: Some(true), ..ViewportInfo::default() });
    let place = Rect::from_min_size(Pos2::ZERO, Vec2::splat(300.0));
    windows.child_info(ViewportInfo { inner_rect: Some(place), outer_rect: Some(place), ..ViewportInfo::default() });
    let frame = |document_modal, popup_modal| {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("document", Some(WindowSpec::document())).show(ui, |ui, _| {
                Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| {
                    let overlay = layer_at_the_menu(Overlay::menu().dismiss(Dismiss::new().modal(false)));
                    let props = ContainerProps::new().mount(Mount::Layer(overlay));
                    Modal { common: Common::new(), props }.id_salt("menu").show(ui, |ui, _| {
                        ui.label("Palette menu");
                        if popup_modal {
                            let props = ContainerProps::new().mount(Mount::FullWindow);
                            Modal { common: Common::new(), props }.id_salt("popup modal").show(ui, |ui, _| {
                                ui.label("Popup modal");
                            });
                        }
                    });
                });
                if document_modal {
                    let props = ContainerProps::new().mount(Mount::Layer(Overlay::full_window(FocusPolicy::DIALOG)));
                    Modal { common: Common::new(), props }.id_salt("document modal").show(ui, |_, _| {});
                }
            });
        })
    };
    let settle = |document_modal, popup_modal| (0..4).map(|_| frame(document_modal, popup_modal)).collect::<Vec<_>>();
    let opening = settle(false, false);
    let last = opening.last().expect("the palette and popup had time to settle");
    let document = builder_titled(last, "document").0;
    let (tool, builder) = builder_titled(last, "tool");
    assert_eq!(builder.owner, Some(document), "the document owns the palette");
    let (popup, builder) =
        last.builders.iter().find(|(id, _)| ![ViewportId::ROOT, document, tool].contains(id)).expect("the palette menu has its own popup window");
    let popup = *popup;
    assert_eq!(builder.owner, None, "the popup has no OS owner of its own");
    let visibility = |frames: &[Out], window| frames.iter().flat_map(|out| visibility_commands(out, window)).collect::<Vec<_>>();
    assert_eq!(visibility(&opening, popup), [true], "the popup shows before the modal opens");

    windows.root_info(ViewportInfo { focused: Some(false), ..ViewportInfo::default() });
    windows.focus(document);
    let under_modal = settle(true, false);
    assert!(under_modal.iter().all(|out| out.builders.iter().any(|(id, _)| *id == popup)), "the menu stays mounted under the document modal");
    assert_eq!(visibility(&under_modal, tool), [false], "the document modal hides the palette");
    assert_eq!(visibility(&under_modal, popup), [false], "the document modal hides the popup");

    let with_popup_modal = settle(true, true);
    assert_eq!(visibility(&with_popup_modal, popup), [true], "the popup shows and stays visible with its own newer modal");
    assert!(visibility(&with_popup_modal, tool).is_empty(), "the palette stays hidden under the document modal");
    let last = with_popup_modal.last().expect("the popup modal had time to settle");
    assert!(texts_of(last, popup).iter().any(|(text, _)| text == "Popup modal"), "the newer modal shows inside the same popup window");

    windows.focus(popup);
    assert!(
        settle(true, true).iter().all(|out| focus_requests(out, document) == 0),
        "the shown popup keeps focus from returning to the document it blocks"
    );
}

/// A Windows palette, its popup and a tool inside that popup follow the palette's minimized document owner.
/// A main-window menu over the hidden palette stays inline. A modal in the popup keeps it and its own menu reachable.
#[trial]
fn a_windows_palettes_popup_hides_while_the_palettes_document_owner_is_minimized() {
    let os = Os::Windows;
    let shell = ShellInfo::default().os(os).backend(Backend::X11).caps(Caps::native(os));
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
    windows.root_env(RootEnv::default().motion(craft_behavior::MotionMode::Off));
    let desktop = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
    windows.root_info(ViewportInfo { focused: Some(true), inner_rect: Some(desktop), ..ViewportInfo::default() });
    windows.focus(ViewportId::ROOT);
    let place = Rect::from_min_size(Pos2::ZERO, Vec2::splat(300.0));
    windows.child_info(ViewportInfo { inner_rect: Some(place), outer_rect: Some(place), ..ViewportInfo::default() });
    let main_menu = Cell::new(false);
    let frame = |popup_modal, root_events| {
        windows.frame(root_events, vec![], |ui| {
            Palette::new("document", Some(WindowSpec::document())).show(ui, |ui, _| {
                Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| {
                    let overlay = layer_at_the_menu(Overlay::menu().dismiss(Dismiss::new().modal(false)));
                    let props = ContainerProps::new().mount(Mount::Layer(overlay));
                    Modal { common: Common::new(), props }.id_salt("menu").show(ui, |ui, _| {
                        ui.label("Palette menu");
                        Palette::new("popup tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
                        if popup_modal {
                            let props = ContainerProps::new().mount(Mount::FullWindow);
                            Modal { common: Common::new(), props }.id_salt("popup modal").show(ui, |ui, _| {
                                ui.label("Popup modal");
                                let overlay = layer_at_the_menu(Overlay::menu().dismiss(Dismiss::new().outside(Outside::Keep).modal(false)));
                                let props = ContainerProps::new().mount(Mount::Layer(overlay));
                                Modal { common: Common::new(), props }.id_salt("modal menu").show(ui, |ui, _| {
                                    ui.label("Modal menu");
                                });
                            });
                        }
                    });
                });
            });
            if main_menu.get() {
                let overlay = layer_at_the_menu(Overlay::menu().dismiss(Dismiss::new().modal(false)));
                let props = ContainerProps::new().mount(Mount::Layer(overlay));
                Modal { common: Common::new(), props }.id_salt("main menu").show(ui, |ui, _| {
                    ui.label("Main menu");
                });
            }
        })
    };
    let settle = |popup_modal| (0..4).map(|_| frame(popup_modal, vec![])).collect::<Vec<_>>();
    let opening = settle(false);
    let last = opening.last().expect("the palette and popup had time to settle");
    let document = builder_titled(last, "document").0;
    let (tool, builder) = builder_titled(last, "tool");
    assert_eq!(builder.owner, Some(document));
    let (popup_tool, popup_tool_builder) = builder_titled(last, "popup tool");
    let (popup, builder) =
        last.builders.iter().find(|(id, _)| ![ViewportId::ROOT, document, tool, popup_tool].contains(id)).expect("the menu has a popup window");
    let popup = *popup;
    assert_eq!(builder.owner, None, "the popup has no OS owner");
    let visibility = |frames: &[Out], window| frames.iter().flat_map(|out| visibility_commands(out, window)).collect::<Vec<_>>();
    assert_eq!(visibility(&opening, popup), [true], "the popup shows before the document is minimized");

    // The document uses the root children's facts. The nested palette and popup each have their own facts.
    let shown_document = windows.facts(document);
    let minimized_document = ViewportInfo { minimized: Some(true), inner_rect: None, outer_rect: None, ..shown_document.clone() };
    windows.child_info(minimized_document.clone());
    let minimized = settle(false);
    assert_eq!(visibility(&minimized, popup), [false], "the popup hides while its document is minimized");
    assert!(minimized.iter().all(|out| out.builders.iter().any(|(id, _)| *id == popup)), "the menu stays mounted while hidden");
    assert_eq!(visibility(&minimized, tool), [false], "the runtime hides the owned palette");

    main_menu.set(true);
    let frames = settle(false);
    assert!(
        frames.iter().all(|out| out.builders.iter().all(|(id, _)| [ViewportId::ROOT, document, tool, popup, popup_tool].contains(id))),
        "the main menu opens no window over the hidden palette"
    );
    let last = frames.last().expect("the main menu had time to settle");
    assert!(texts_of(last, ViewportId::ROOT).iter().any(|(text, _)| text == "Main menu"), "the main menu paints in the main window");
    main_menu.set(false);
    settle(false);

    windows.child_info(ViewportInfo { minimized: Some(false), ..shown_document });
    let restored = settle(false);
    assert_eq!(visibility(&restored, popup), [true], "the same popup returns when its document is restored");
    assert_eq!(visibility(&restored, tool), [true], "the owned palette returns when its document is restored");
    assert_eq!(
        (popup_tool_builder.owner, visibility(&minimized, popup_tool), visibility(&restored, popup_tool)),
        (Some(popup), vec![false], vec![true]),
        "the tool owned by the popup follows the document through minimize and restore"
    );

    let with_modal = settle(true);
    let last = with_modal.last().expect("the modal menu had time to settle");
    let (modal_menu, _) = last
        .builders
        .iter()
        .find(|(id, _)| *id != popup && texts_of(last, *id).iter().any(|(text, _)| text == "Modal menu"))
        .expect("the popup modal's menu has its own window");
    let opening_builder = with_modal
        .iter()
        .flat_map(|out| &out.builders)
        .find(|(id, _)| id == modal_menu)
        .map(|(_, builder)| builder)
        .expect("the modal menu's opening builder");
    let menu_visible = visibility(&with_modal, *modal_menu).last().copied().unwrap_or(opening_builder.visible != Some(false));
    assert!(menu_visible, "the popup modal's menu is visible before minimization");
    windows.child_info(minimized_document);
    let minimized_with_modal = settle(true);
    let last = minimized_with_modal.last().expect("the popup modal had time to settle after minimization");
    assert!(
        texts_of(last, popup).iter().any(|(text, _)| text == "Popup modal")
            && !visibility(&minimized_with_modal, popup).contains(&false)
            && minimized_with_modal.iter().all(|out| out.builders.iter().any(|(id, _)| *id == popup)),
        "the popup stays reachable while it holds a modal"
    );
    assert!(
        last.builders.iter().any(|(id, _)| id == modal_menu) && !visibility(&minimized_with_modal, *modal_menu).contains(&false),
        "the popup modal's menu stays visible"
    );

    let at = Pos2::new(20.0, 20.0);
    let pressed = frame(true, vec![moved(at), press(at)]);
    assert!(pressed.commands.contains(&(popup, ViewportCommand::Focus)), "the blocked press asks for focus on the popup");
    assert!(
        !pressed.commands.contains(&(document, ViewportCommand::Minimized(false))),
        "the blocked press leaves the popup opener's document minimized"
    );
}

/// A blocked press restores the minimized document that owns the Windows palette holding the modal. A focus gain
/// alone leaves the document minimized.
#[trial]
fn a_press_blocked_by_a_windows_palettes_modal_restores_its_minimized_owner() {
    let os = Os::Windows;
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())));
    windows.root_env(RootEnv::default().motion(craft_behavior::MotionMode::Off));
    windows.root_info(focus(false));
    let frame = || {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("owner", Some(WindowSpec::document())).show(ui, |ui, _| {
                Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| {
                    // A modal layer opens in a popup window without an owner. A full-window modal stays in the palette.
                    let props = ContainerProps::new().mount(Mount::FullWindow);
                    Modal { common: Common::new(), props }.id_salt("palette modal").show(ui, |_, _| {});
                });
                Palette::new("other document", Some(WindowSpec::document())).show(ui, |_, _| {});
            });
        })
    };
    let first = frame();
    let owner = builder_titled(&first, "owner").0;
    let tool = builder_titled(&first, "tool").0;
    let other = builder_titled(&first, "other document").0;
    windows.focus(tool);
    windows.child_info(ViewportInfo { minimized: Some(true), ..windows.facts(owner) });
    let at = Pos2::new(20.0, 20.0);
    for _ in 0..4 {
        frame();
    }
    windows.focus(other);
    let focused = frame();
    assert!(
        !focused.commands.contains(&(owner, ViewportCommand::Minimized(false))),
        "a focus gain in the blocked document leaves the modal palette's owner minimized"
    );

    windows.send(other, vec![moved(at), press(at)]);
    let pressed = frame();
    assert!(pressed.commands.contains(&(owner, ViewportCommand::Minimized(false))), "the blocked press restores the modal palette's document owner");
}

/// A refused close restores the minimized document that owns the Windows palette holding the modal once the app has
/// focus, no native dialog holds the input, and the system no longer reports the app inactive. The same modal must remain on top.
/// It does so too while the root's input still lists the document as not minimized, behind the document's own pass.
#[trial]
fn a_refused_close_restores_the_modal_palettes_owner_when_the_app_can_take_focus() {
    let modal = Some("palette modal");
    let other = Some("replacement modal");
    // `before`: the modal until the frame of the refused close.
    let cases = [(modal, modal, false), (modal, None, false), (modal, modal, true), (modal, None, true), (modal, other, false)];
    let cases = cases.into_iter().chain([(None, modal, false), (other, modal, false)]);
    let cases = cases.flat_map(|case| [(case, true), (case, false)]).flat_map(|(case, dialog)| [(case, dialog, false), (case, dialog, true)]);
    for ((before, after, away), dialog, lags) in cases {
        let case = format!("native dialog: {dialog}, before: {before:?}, after: {after:?}, away: {away}, the listing lags: {lags}");
        let os = Os::Windows;
        let system = Arc::new(FakeSystem::new());
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), system.clone()));
        windows.root_env(RootEnv::default().motion(craft_behavior::MotionMode::Off));
        windows.root_info(focus(false));
        let frame = |modal: Option<&str>| {
            windows.frame(vec![], vec![], |ui| {
                Palette::new("owner", Some(WindowSpec::document())).show(ui, |ui, _| {
                    Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| {
                        if let Some(salt) = modal {
                            let props = ContainerProps::new().mount(Mount::FullWindow);
                            Modal { common: Common::new(), props }.id_salt(salt).show(ui, |_, _| {});
                        }
                    });
                });
                craft_ui::runtime::windows::logic(ui.ctx());
            })
        };
        let first = frame(modal);
        let owner = builder_titled(&first, "owner").0;
        let tool = builder_titled(&first, "tool").0;
        windows.focus(tool);
        windows.child_info(ViewportInfo { minimized: Some(true), ..windows.facts(owner) });
        if lags {
            windows.child_listed(Some(ViewportInfo { minimized: Some(false), ..windows.facts(owner) }));
        }
        after_frames(4, || frame(before));

        let restores = |out: &Out| out.commands.iter().filter(|(id, command)| *id == owner && *command == ViewportCommand::Minimized(false)).count();
        windows.external_modal(dialog);
        if !dialog {
            system.set_app_active(Some(false));
        }
        windows.root_info(ViewportInfo { events: vec![ViewportEvent::Close], ..focus(false) });
        let refused = frame(modal);
        assert!(refused.commands.contains(&(ViewportId::ROOT, ViewportCommand::CancelClose)), "{case}: the blocked close is refused");
        assert_eq!(restores(&refused), 0, "{case}: focus is held elsewhere");
        windows.root_info(focus(false));
        assert_eq!(restores(&frame(after)), 0, "{case}: focus is still held elsewhere");

        if away {
            windows.focus(ViewportId::from_hash_of("another app"));
        }
        windows.external_modal(false);
        if !dialog {
            system.set_app_active(Some(true));
        }
        if away {
            assert_eq!(restores(&frame(after)), 0, "{case}: the app's windows still lack focus");
            windows.focus(tool);
        }
        assert_eq!(restores(&frame(after)), usize::from(after == modal), "{case}: the first frame when the app can take focus");
        assert_eq!((0..4).map(|_| restores(&frame(after))).sum::<usize>(), 0, "{case}: later frames");
    }
}

/// A popup has no shown window while its Windows taskbar palette is minimized. Its window shows again on restore.
#[trial]
fn a_windows_popup_hides_while_its_taskbar_palette_is_minimized() {
    let os = Os::Windows;
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())));
    let desktop = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
    windows.root_info(ViewportInfo { focused: Some(true), inner_rect: Some(desktop), ..ViewportInfo::default() });
    let place = Rect::from_min_size(Pos2::ZERO, Vec2::splat(300.0));
    windows.child_info(ViewportInfo { inner_rect: Some(place), outer_rect: Some(place), ..ViewportInfo::default() });
    let frame = || {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool().taskbar(true))).show(ui, |ui, _| {
                let overlay = layer_at_the_menu(Overlay::menu().dismiss(Dismiss::new().outside(Outside::Keep)));
                let props = ContainerProps::new().mount(Mount::Layer(overlay));
                Modal { common: Common::new(), props }.id_salt("menu").show(ui, |ui, _| {
                    ui.label("Palette menu");
                });
            });
        })
    };
    let settle = || (0..4).map(|_| frame()).collect::<Vec<_>>();
    let opening = settle();
    let tool = builder_titled(&opening[3], "tool").0;
    assert!(popup_window(&opening[3], tool).is_some(), "the palette has a popup window before minimization");
    windows.child_info(ViewportInfo { minimized: Some(true), inner_rect: None, outer_rect: None, ..windows.facts(tool) });
    assert!(settle().iter().all(|out| popup_window(out, tool).is_none()), "the minimized palette has no popup window");

    windows.child_info(ViewportInfo { minimized: Some(false), inner_rect: Some(place), outer_rect: Some(place), ..windows.facts(tool) });
    let restored = settle();
    let popup = popup_window(&restored[3], tool).expect("the restored palette has a popup window");
    let builder = restored.iter().flat_map(|out| &out.builders).find(|(id, _)| *id == popup).map(|(_, builder)| builder);
    let shown = restored
        .iter()
        .flat_map(|out| visibility_commands(out, popup))
        .last()
        .unwrap_or_else(|| builder.is_some_and(|builder| builder.visible != Some(false)));
    assert!(shown, "the popup window is shown after the palette is restored");
}

/// A Windows palette opened in a window the app built with egui itself hides while the document that window's builder names
/// as its owner is minimized. The palette of a window without an owner stays.
#[trial]
fn a_windows_palette_hides_while_the_owner_its_windows_builder_names_is_minimized() {
    let os = Os::Windows;
    let window = ViewportId::from_hash_of("egui window");
    for (owned, expected) in [(true, vec![false, true]), (false, vec![])] {
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())));
        windows.root_info(ViewportInfo { focused: Some(true), ..ViewportInfo::default() });
        let frame = || {
            windows.frame(vec![], vec![], |ui| {
                Palette::new("document", Some(WindowSpec::document())).show(ui, |ui, _| {
                    let document = ui.ctx().viewport_id();
                    // The body can run in the main window before the document's window opens.
                    if document == ViewportId::ROOT {
                        return;
                    }
                    let builder = ViewportBuilder::default().with_title("egui window");
                    let builder = if owned { builder.with_owner(document) } else { builder };
                    ui.ctx().show_viewport_immediate(window, builder, |ui, _| {
                        Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
                    });
                });
            })
        };
        let settle = || (0..4).map(|_| frame()).collect::<Vec<_>>();
        let opening = settle();
        let document = builder_titled(&opening[3], "document").0;
        let (tool, builder) = builder_titled(&opening[3], "tool");
        assert_eq!(builder.owner, Some(window), "premise: the palette belongs to the egui window");
        // Only the document uses the root children's facts: the windows nested in it have their own.
        windows.child_info(ViewportInfo { minimized: Some(true), ..windows.facts(document) });
        let minimized = [document, window, tool].map(|id| windows.facts(id).minimized == Some(true));
        assert_eq!(minimized, [true, false, false], "premise: owned: {owned}: only the document is minimized");
        let mut frames = settle();
        windows.child_info(ViewportInfo { minimized: Some(false), ..windows.facts(document) });
        frames.extend(settle());
        let visibility: Vec<_> = frames.iter().flat_map(|out| visibility_commands(out, tool)).collect();
        assert_eq!(visibility, expected, "owned: {owned}: the palette's visibility as the document is minimized and restored");
    }
}

/// A replacement Windows palette opens hidden while its document owner is minimized and shows when it is restored.
#[trial]
fn an_owned_windows_palette_recreated_while_its_owner_is_minimized_shows_on_restore() {
    let os = Os::Windows;
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())));
    windows.root_info(ViewportInfo { focused: Some(true), ..ViewportInfo::default() });
    let frame = |taskbar| {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("document", Some(WindowSpec::document())).show(ui, |ui, _| {
                Palette::new("tool", Some(WindowSpec::tool().taskbar(taskbar))).show(ui, |_, _| {});
            });
        })
    };
    let opening = frame(false);
    let document = builder_titled(&opening, "document").0;
    let tool = builder_titled(&opening, "tool").0;
    windows.child_info(ViewportInfo { minimized: Some(true), ..windows.facts(document) });
    frame(false);

    let replacement = frame(true);
    let builder = builder_titled(&replacement, "tool").1;
    assert_eq!(builder.visible, Some(false), "the replacement opens hidden");

    windows.child_info(ViewportInfo { minimized: Some(false), ..windows.facts(document) });
    let restored = frame(true);
    assert_eq!(visibility_commands(&restored, tool).last(), Some(true), "restoring the owner shows the replacement");
}

/// A Windows palette that first opened hidden gets a hide command in its replacement's first pass.
#[trial]
fn an_owned_windows_palette_hides_in_its_replacement_pass() {
    let os = Os::Windows;
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())));
    windows.root_env(RootEnv::default().motion(craft_behavior::MotionMode::Off));
    windows.root_info(ViewportInfo { focused: Some(true), ..ViewportInfo::default() });
    // One pass per frame, so the opening frame's builder is the one the window opened with.
    windows.ctx.options_mut(|options| options.max_passes = std::num::NonZeroUsize::MIN);
    let hide_in_pass = Cell::new(None);
    let frame = |modal, taskbar: Option<bool>| {
        hide_in_pass.set(None);
        windows.frame(vec![], vec![], |ui| {
            Palette::new("document", Some(WindowSpec::document())).show(ui, |ui, _| {
                if modal {
                    let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                    Modal { common: Common::new(), props }.id_salt("save prompt").show(ui, |_, _| {});
                }
                if let Some(taskbar) = taskbar {
                    Palette::new("tool", Some(WindowSpec::tool().taskbar(taskbar))).show(ui, |ui, _| {
                        let ctx = ui.ctx();
                        if ctx.viewport(|viewport| viewport.commands.contains(&ViewportCommand::Visible(false))) {
                            hide_in_pass.set(Some(ctx.viewport_id()));
                        }
                    });
                }
            });
        })
    };
    // The document finishes a pass with the modal before it opens the palette.
    let document = builder_titled(&frame(true, None), "document").0;
    let opening = frame(true, Some(false));
    let (tool, builder) = builder_titled(&opening, "tool");
    assert_eq!(builder.owner, Some(document));
    assert_eq!(builder.visible, Some(false), "the palette first opens hidden under its owner's modal");

    let restored: Vec<_> = (0..4).flat_map(|_| visibility_commands(&frame(false, Some(false)), tool).collect::<Vec<_>>()).collect();
    assert_eq!(restored, [true], "the palette shows after the modal closes");

    windows.child_info(ViewportInfo { minimized: Some(true), ..windows.facts(document) });
    let replacement = frame(false, Some(true));
    let (replacement_id, builder) = builder_titled(&replacement, "tool");
    assert_eq!(replacement_id, tool);
    assert_eq!(builder.taskbar, Some(true));
    assert_eq!(visibility_commands(&replacement, tool).collect::<Vec<_>>(), [false], "the replacement receives exactly one hide command");
    assert_eq!(hide_in_pass.get(), Some(tool), "the hide command is queued during the replacement's own pass");
}

/// A Windows palette owned by the main window hides while the app's own egui code shows a modal in the main window,
/// and returns once the modal closes.
#[trial]
fn a_windows_palette_hides_while_the_app_shows_its_own_modal_in_its_owner() {
    let os = Os::Windows;
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())));
    windows.root_info(ViewportInfo { focused: Some(true), ..ViewportInfo::default() });
    let frame = || {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
        })
    };
    let first = frame();
    let (tool, builder) = builder_titled(&first, "tool");
    assert_eq!(builder.owner, Some(ViewportId::ROOT));
    let settle = || (0..4).map(|_| frame()).collect::<Vec<_>>();
    let visibility = |frames: &[Out]| frames.iter().flat_map(|out| visibility_commands(out, tool)).collect::<Vec<_>>();
    settle();
    windows.app_modal(Some(ViewportId::ROOT));
    assert_eq!(visibility(&settle()), [false], "the app's modal in the main window hides the palette");
    windows.app_modal(None);
    assert_eq!(visibility(&settle()), [true], "the palette returns after the modal closes");
}

/// A dialog opened from the body of another dialog's own window comes in front of that window as it appears, after
/// whatever the opener's window was told about its level: no window has an owner the window system keeps it above,
/// and Windows left such a dialog hidden behind its opener.
#[trial]
fn a_dialog_opened_from_a_dialogs_window_comes_in_front_of_it() {
    for os in EVERY_OS {
        nested_dialog_in_front_on(os);
    }
}

/// An open dialog whose window can show another dialog.
fn nested_dialog_bed(windows: Windows) -> Windows {
    let place = Some(Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::splat(300.0)));
    windows.child_info(ViewportInfo { focused: Some(true), inner_rect: place, outer_rect: place, ..ViewportInfo::default() });
    after_frames(10, || nested_dialog_frame(&windows, false));
    windows
}

fn nested_dialog_frame(windows: &Windows, nested: bool) -> Out {
    windows.frame(vec![], vec![], |ui| nested_dialogs(ui, nested))
}

fn nested_dialogs(ui: &mut egui::Ui, nested: bool) {
    let dialog = || ContainerProps::new().mount(Mount::viewport_with(Overlay::modal(), WindowSpec::dialog()));
    Modal { common: Common::new(), props: dialog() }.label("opener").id_salt("opener").show(ui, |ui, _| {
        if nested {
            Modal { common: Common::new(), props: dialog() }.label("nested").id_salt("nested").show(ui, |_, _| {});
        }
    });
}

/// The app loses the focus in the frame in which a native dialog closes: a dialog opened under it comes forward once the
/// app has the focus again.
#[trial]
fn a_nested_dialog_stays_back_when_the_app_loses_the_focus_as_a_native_dialog_closes() {
    let windows = nested_dialog_bed(windows_on(Os::Windows));
    windows.external_modal(true);
    let nested = builder_titled(&after_frames(4, || nested_dialog_frame(&windows, true)), "nested").0;
    let raises = || {
        let raise = ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop);
        let commands = (0..4).flat_map(|_| nested_dialog_frame(&windows, true).commands);
        commands.filter(|(id, command)| *id == nested && *command == raise).count()
    };
    windows.external_modal(false);
    windows.root_info(focus(false));
    windows.focus(ViewportId::from_hash_of("another app"));
    assert_eq!(raises(), 0, "another app has the focus");
    windows.focus(nested);
    assert_eq!(raises(), 1, "the app has the focus again");
}

/// A nested dialog that opened while the app was away waits for its raise. A window the app opened with egui itself gets
/// the focus, and its pass runs after the dialog's: the dialog is raised in that frame.
#[trial]
fn a_nested_dialog_is_raised_in_the_frame_in_which_a_later_pass_reports_the_focus() {
    let windows = nested_dialog_bed(windows_on(Os::Windows));
    let frame = |nested| {
        windows.frame(vec![], vec![], |ui| {
            nested_dialogs(ui, nested);
            ui.ctx().show_viewport_immediate(child(), ViewportBuilder::default(), |_, _| {});
        })
    };
    after_frames(4, || frame(false));
    windows.root_info(focus(false));
    windows.focus(ViewportId::from_hash_of("another app"));
    // The main window's input lists no window with the focus: only the egui window's own pass reports it.
    windows.child_listed(Some(focus(false)));
    let nested = builder_titled(&after_frames(PAST_THE_WAIT, || frame(true)), "nested").0;
    let raises = |out: &Out| {
        let raise = (nested, ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop));
        out.commands.iter().filter(|command| **command == raise).count()
    };
    assert_eq!(raises(&frame(true)), 0, "another app has the focus");
    windows.focus(child());
    assert_eq!(raises(&frame(true)), 1, "the egui window has the focus");
    assert_eq!((0..4).map(|_| raises(&frame(true))).sum::<usize>(), 0, "later frames");
}

/// The window with the focus closes as a nested dialog opens and another app takes the focus. The main window's input
/// still lists the closed window with the focus: the dialog is not raised over the other app.
#[trial]
fn a_nested_dialog_is_not_raised_for_the_focus_of_a_window_that_closed() {
    let windows = nested_dialog_bed(windows_on(Os::Linux));
    let frame = |tool: bool, nested: bool| {
        windows.frame(vec![], vec![], |ui| {
            if tool {
                Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
            }
            nested_dialogs(ui, nested);
        })
    };
    after_frames(4, || frame(true, false));
    windows.root_info(focus(false));
    windows.focus(ViewportId::from_hash_of("another app"));
    windows.child_listed(Some(focus(true)));
    let opening = frame(false, true);
    windows.child_listed(None);
    let nested = builder_titled(&opening, "nested").0;
    let raises = |out: &Out| {
        let raise = (nested, ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop));
        out.commands.iter().filter(|command| **command == raise).count()
    };
    assert_eq!(raises(&opening), 0, "the frame in which the focused window closed");
    windows.focus(nested);
    assert_eq!((0..4).map(|_| raises(&frame(false, true))).sum::<usize>(), 1, "the app has the focus again");
}

/// A dialog opened from another dialog's window takes the focus as it opens: it is raised in that frame, though the main
/// window's input does not list it yet. On Windows an app modal's window shows only in a later frame.
#[trial]
fn a_nested_dialog_that_opens_with_the_focus_is_raised_at_once() {
    let windows = nested_dialog_bed(windows_on(Os::Linux));
    let nested = builder_titled(&after_frames(4, || nested_dialog_frame(&windows, true)), "nested").0;
    after_frames(4, || nested_dialog_frame(&windows, false));
    // No other window has the focus from the frame in which the dialog opens again.
    windows.root_info(focus(false));
    windows.focus(nested);
    let raise = (nested, ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop));
    let raises = || nested_dialog_frame(&windows, true).commands.iter().filter(|command| **command == raise).count();
    assert_eq!(raises(), 1, "the frame in which the dialog opens");
    assert_eq!((0..4).map(|_| raises()).sum::<usize>(), 0, "later frames");
}

/// Two dialogs opened one from the other come forward, the inner one in a later frame: the commands of one frame reach
/// the windows in no set order. They open while the app is inactive and wait for it, or both in one frame while it is
/// active.
#[trial]
fn nested_dialogs_come_forward_opener_first() {
    for inactive in [true, false] {
        come_forward_opener_first(inactive);
    }
}

fn come_forward_opener_first(inactive: bool) {
    let system = Arc::new(FakeSystem::new());
    let shell = ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows));
    let windows = nested_dialog_bed(Windows::with(InstallSpec::new(shell, system.clone())));
    let dialog = |title: &'static str| {
        let props = ContainerProps::new().mount(Mount::viewport_with(Overlay::modal(), WindowSpec::dialog()));
        Modal { common: Common::new(), props }.label(title).id_salt(title)
    };
    let frame = |inner: bool| {
        windows.frame(vec![], vec![], |ui| {
            dialog("opener").show(ui, |ui, _| {
                dialog("nested").show(ui, |ui, _| {
                    if inner {
                        dialog("inner").show(ui, |_, _| {});
                    }
                });
            });
        })
    };
    if inactive {
        system.set_app_active(Some(false));
        after_frames(4, || frame(false));
        after_frames(4, || frame(true));
    }
    system.set_app_active(Some(true));
    let outs: Vec<Out> = (0..PAST_THE_WAIT).map(|_| frame(true)).collect();
    let last = outs.last().unwrap();
    let (nested, inner) = (builder_titled(last, "nested").0, builder_titled(last, "inner").0);
    // The frames in which the window is raised.
    let raised = |window: ViewportId| -> Vec<usize> {
        let raise = (window, ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop));
        outs.iter().enumerate().flat_map(|(at, out)| out.commands.iter().filter(|command| **command == raise).map(move |_| at)).collect()
    };
    let (first, second) = (raised(nested), raised(inner));
    let (&[first], &[second]) = (first.as_slice(), second.as_slice()) else {
        panic!("each is raised once, opened while the app is inactive: {inactive}: {first:?}, {second:?}")
    };
    assert!(first < second, "the opener is raised in an earlier frame, opened while the app is inactive: {inactive}: {first}, {second}");
    assert!(outs[first].root_repaint < std::time::Duration::MAX, "the frame of the inner dialog's raise is asked for");
}

/// A dialog opened from another dialog's window while the app is away, with no native dialog open, is not raised over
/// another app. It comes in front of its opener once the app is back.
#[trial]
fn a_nested_dialog_opened_while_the_app_is_away_comes_forward_once_it_is_back() {
    for system_tells in [true, false] {
        let system = Arc::new(FakeSystem::new());
        let shell = ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows));
        let windows = nested_dialog_bed(Windows::with(InstallSpec::new(shell, system.clone())));
        if system_tells {
            system.set_app_active(Some(false));
        } else {
            windows.root_info(focus(false));
            windows.focus(ViewportId::from_hash_of("another app"));
        }
        let outs = || (0..PAST_THE_WAIT).map(|_| nested_dialog_frame(&windows, true)).collect::<Vec<_>>();
        let away = outs();
        let nested = builder_titled(away.last().unwrap(), "nested").0;
        let raises = |outs: &[Out]| {
            let raise = (nested, ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop));
            outs.iter().flat_map(|out| &out.commands).filter(|command| **command == raise).count()
        };
        assert_eq!(raises(&away), 0, "the app is away, told by the system: {system_tells}");
        if system_tells {
            system.set_app_active(Some(true));
        } else {
            windows.focus(nested);
        }
        assert_eq!(raises(&outs()), 1, "the app is back, told by the system: {system_tells}");
    }
}

/// A dialog opened under a native dialog comes forward when a window the app opened with egui itself has the focus once
/// the native dialog closes.
#[trial]
fn a_nested_dialog_comes_forward_when_an_egui_window_has_the_focus() {
    let system = Arc::new(FakeSystem::new());
    let shell = ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows));
    let windows = nested_dialog_bed(Windows::with(InstallSpec::new(shell, system.clone())));
    let frame = |nested| {
        windows.frame(vec![], vec![], |ui| {
            ui.ctx().show_viewport_immediate(child(), ViewportBuilder::default(), |_, _| {});
            nested_dialogs(ui, nested);
        })
    };
    after_frames(4, || frame(false));
    windows.external_modal(true);
    let nested = builder_titled(&after_frames(4, || frame(true)), "nested").0;
    windows.root_info(focus(false));
    windows.focus(child());
    let raises = || {
        let raise = ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop);
        (0..PAST_THE_WAIT).flat_map(|_| frame(true).commands).filter(|(id, command)| *id == nested && *command == raise).count()
    };
    assert_eq!(raises(), 0, "the native dialog is open");
    windows.external_modal(false);
    system.set_app_active(Some(false));
    assert_eq!(raises(), 0, "the native dialog is closed and the system reports the app inactive");
    let idle = frame(true).root_repaint;
    assert!(idle < std::time::Duration::MAX, "the system is asked again while the raise waits: {idle:?}");
    system.set_app_active(Some(true));
    assert_eq!(raises(), 1, "the system reports the app active");
}

fn nested_dialog_in_front_on(os: Os) {
    let windows = nested_dialog_bed(windows_on(os));
    // What the two windows are told about their levels, whether they show and their focus, in order.
    let mut told = Vec::new();
    for _ in 0..30 {
        let out = nested_dialog_frame(&windows, true);
        let named = |id: ViewportId| {
            let title = out.builders.iter().find(|(own, _)| *own == id).and_then(|(_, builder)| builder.title.clone())?;
            ["opener", "nested"].into_iter().find(|name| *name == title)
        };
        told.extend(out.commands.iter().filter_map(|(id, command)| {
            let shown = matches!(command, ViewportCommand::WindowLevel(_) | ViewportCommand::Visible(_) | ViewportCommand::Focus);
            shown.then(|| named(*id).map(|name| (name, command.clone()))).flatten()
        }));
    }
    let raised = told
        .iter()
        .position(|told| *told == ("nested", ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop)))
        .unwrap_or_else(|| panic!("{os:?}: the nested dialog's window comes in front: {told:?}"));
    assert!(
        told.iter().position(|told| *told == ("nested", ViewportCommand::Visible(true))).is_none_or(|shown| shown < raised),
        "{os:?}: the nested dialog's window comes in front once it shows: {told:?}"
    );
    assert!(
        told.iter().rposition(|(name, _)| *name == "opener").is_none_or(|last| last < raised),
        "{os:?}: the nested dialog's window comes in front after the opener's window was last told anything: {told:?}"
    );
}

/// A dialog opened from another dialog's window comes forward once the native dialog closes and the app has the focus
/// again, if it still shows.
#[trial]
fn a_nested_dialog_comes_forward_only_after_a_native_dialog_closes() {
    for (closes, away) in [(false, false), (true, false), (false, true)] {
        let system = Arc::new(FakeSystem::new());
        let shell = ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows));
        let windows = nested_dialog_bed(Windows::with(InstallSpec::new(shell, system.clone())));
        windows.external_modal(true);
        let frame = |nested| nested_dialog_frame(&windows, nested);
        let opening: Vec<_> = (0..10).map(|_| frame(true)).collect();
        let nested = builder_titled(opening.last().unwrap(), "nested").0;
        let raises = |out: &Out| {
            out.commands
                .iter()
                .filter(|(id, command)| *id == nested && *command == ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop))
                .count()
        };
        assert_eq!(opening.iter().map(raises).sum::<usize>(), 0, "the native dialog is open");
        if closes {
            assert_eq!(raises(&frame(false)), 0, "the nested dialog closes while the native dialog is open");
        }
        if away {
            windows.root_info(focus(false));
            windows.focus(ViewportId::from_hash_of("another app"));
            assert_eq!((0..PAST_THE_WAIT).map(|_| raises(&frame(true))).sum::<usize>(), 0, "the native dialog is still open");
        }
        windows.external_modal(false);
        // The windows can still report the focus in the frame in which the system first reports the app inactive.
        system.set_app_active(Some(false));
        assert_eq!(raises(&frame(!closes)), 0, "the app is inactive as the native dialog closes");
        let idle = after_frames(PAST_THE_WAIT, || frame(!closes)).root_repaint;
        let polls = idle < std::time::Duration::MAX;
        // Once the nested dialog closes, its opener is the top modal and waits to take the keyboard.
        assert_eq!(polls, !away, "the system is asked again while a raise or a modal waits and a window reports the focus: {idle:?}");
        system.set_app_active(Some(true));
        let active: usize = (0..2).map(|_| raises(&frame(!closes))).sum();
        assert_eq!(active, usize::from(!closes && !away), "the app is active after the native dialog closes");
        if away {
            assert_eq!(raises(&frame(true)), 0, "the app is still away");
            windows.focus(nested);
            assert_eq!((0..4).map(|_| raises(&frame(true))).sum::<usize>(), 1, "the app has the focus again");
        }
        assert_eq!((0..4).map(|_| raises(&frame(!closes))).sum::<usize>(), 0, "later frames");
    }
}

/// A dialog that opens in a window of its own stands above a palette within the frames the app asks for, so an idle app
/// leaves no palette over the dialog. A menu that showed above the palette before it, or was open as the dialog opened,
/// changes nothing about that.
#[trial]
fn a_palette_stands_behind_a_dialogs_own_window_once_the_app_is_idle() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Before {
        NoMenu,
        MenuClosed,
        MenuOpen,
    }
    for before in [Before::NoMenu, Before::MenuClosed, Before::MenuOpen] {
        let windows = on_x11();
        let desktop = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
        windows.root_info(ViewportInfo { focused: Some(true), inner_rect: Some(desktop), ..ViewportInfo::default() });
        let place = Some(Rect::from_min_size(Pos2::ZERO, Vec2::splat(300.0)));
        let mounted = std::cell::Cell::new((false, false));
        let frame = |menu: bool, dialog: bool| {
            mounted.set((false, false));
            windows.child_info(ViewportInfo { focused: Some(false), inner_rect: place, outer_rect: place, ..ViewportInfo::default() });
            windows.frame(vec![], vec![], |ui| {
                // Unowned, so it leaves the topmost level on every platform (Windows keeps an owned one ordinary).
                Palette::new("tool", Some(WindowSpec::tool().owned(false))).show(ui, |_, _| {});
                if menu {
                    Modal { common: Common::new(), props: menu_layer() }.id_salt("menu").show(ui, |_, _| mounted.set((true, mounted.get().1)));
                }
                if dialog {
                    let props = ContainerProps::new().mount(Mount::viewport_with(Overlay::modal(), WindowSpec::dialog()));
                    Modal { common: Common::new(), props }.label("dialog").id_salt("dialog").show(ui, |_, _| mounted.set((mounted.get().0, true)));
                }
            })
        };
        for _ in 0..4 {
            frame(false, false);
        }
        for _ in 0..6 {
            frame(before != Before::NoMenu, false);
        }
        for _ in 0..20 {
            frame(before == Before::MenuOpen, false);
        }
        // What the palette's and the dialog's windows are told about their levels and whether they show, in order, until
        // the app asks for no more frames.
        let settle = |dialog: bool| {
            let mut told = Vec::new();
            let mut opens = None;
            for index in 0..60 {
                let alongside_menu = index == 0 && dialog && before == Before::MenuOpen;
                let out = frame(alongside_menu, dialog);
                if alongside_menu {
                    assert_eq!(mounted.get(), (true, true), "the menu and the dialog both mount in the opening frame");
                }
                let tool = builder_titled(&out, "tool").0;
                let own = out.builders.iter().find(|(_, builder)| builder.title.as_deref() == Some("dialog"));
                opens = opens.or(own.map(|(_, builder)| builder.visible));
                told.extend(out.commands.iter().filter_map(|(id, command)| {
                    let name = if *id == tool { "palette" } else { own.filter(|(own, _)| own == id).map(|_| "dialog")? };
                    matches!(command, ViewportCommand::WindowLevel(_) | ViewportCommand::Visible(_)).then(|| (index, name, command.clone()))
                }));
                if out.root_repaint > std::time::Duration::from_nanos(1) {
                    return (opens, told);
                }
            }
            panic!("{before:?}: the window levels did not settle after 60 frames: {told:?}");
        };
        let level = ViewportCommand::WindowLevel;
        let (on_top, normal) = (egui::WindowLevel::AlwaysOnTop, egui::WindowLevel::Normal);
        let (opens, told) = settle(true);
        assert_eq!(opens, Some(Some(false)), "{before:?}: the dialog's window opens hidden while the palette stands above it");
        assert_eq!(
            told.iter().map(|(_, window, command)| (*window, command.clone())).collect::<Vec<_>>(),
            [("palette", level(normal)), ("dialog", ViewportCommand::Visible(true)), ("dialog", level(on_top)), ("dialog", level(normal))],
            "{before:?}: the palette leaves its level, then the dialog's window shows and comes in front of it"
        );
        assert!(told[0].0 < told[1].0, "{before:?}: the palette is lowered in a completed frame before the dialog is shown: {told:?}");
        assert_eq!(
            settle(false).1.into_iter().map(|(_, window, command)| (window, command)).collect::<Vec<_>>(),
            [("palette", level(on_top))],
            "{before:?}: the palette stands above again once the dialog closed"
        );
    }
}

/// The window of an open dialog comes in front again of a palette that came to its level after it: one that opens under
/// the dialog, and every one as the app gets the focus back.
#[trial]
fn a_dialogs_own_window_stays_above_palettes_lowered_after_it_opened() {
    let windows = on_x11();
    let frame = |dialog: bool, second: bool| {
        let out = windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
            if second {
                Palette::new("second", Some(WindowSpec::tool())).show(ui, |_, _| {});
            }
            if dialog {
                let props = ContainerProps::new().mount(Mount::viewport_with(Overlay::modal(), WindowSpec::dialog()));
                Modal { common: Common::new(), props }.label("dialog").id_salt("dialog").show(ui, |_, _| {});
            }
        });
        let own = out.builders.iter().find(|(_, builder)| builder.title.as_deref() == Some("dialog")).map(|(id, _)| *id);
        let raise = (own, ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop));
        out.commands.iter().filter(|(id, command)| (Some(*id), command) == (raise.0, &raise.1)).count()
    };
    let raises = |frames: usize, second: bool| (0..frames).map(|_| frame(true, second)).sum::<usize>();
    windows.child_info(ViewportInfo { focused: Some(false), ..ViewportInfo::default() });
    windows.root_info(ViewportInfo { focused: Some(true), ..ViewportInfo::default() });
    for _ in 0..4 {
        frame(false, false);
    }
    assert_eq!(raises(8, false), 1, "raised once above the palette the dialog lowered");
    assert_eq!(raises(8, true), 1, "raised once more above the palette that opened under it");
    windows.root_info(ViewportInfo { focused: Some(false), ..ViewportInfo::default() });
    assert_eq!(raises(8, true), 0, "nothing is raised while the app is away");
    windows.root_info(ViewportInfo { focused: Some(true), ..ViewportInfo::default() });
    assert_eq!(raises(8, true), 1, "raised once above the palettes as the app gets the focus back");
    // The main window still reports the focus it lost to a native dialog, which the raise would cover.
    windows.external_modal(true);
    assert_eq!(raises(8, false), 0, "nothing is raised while a native dialog is open");
    windows.external_modal(false);
    assert_eq!(raises(8, false), 0, "no palette was lowered meanwhile");
    windows.external_modal(true);
    assert_eq!(raises(8, true), 0, "nor above a palette that opens while a native dialog is open");
    windows.external_modal(false);
    assert_eq!(raises(8, true), 1, "raised once above that palette as the native dialog closes");
}

#[trial]
fn each_root_focus_gain_activates_the_system_reader_once() {
    let windows = Windows::new();
    for (focused, activations) in [(false, 0), (true, 1), (true, 1), (false, 1), (true, 2), (true, 2)] {
        windows.root_info(ViewportInfo { focused: Some(focused), ..ViewportInfo::default() });
        windows.frame(vec![], vec![], |_| {});
        assert_eq!(os_activation_count(&windows.ctx), activations);
    }
}

#[trial]
fn document_focus_activates_the_system_reader_only_when_the_app_gains_focus() {
    let windows = Windows::with(
        InstallSpec::new(ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows)), Arc::new(FakeSystem::new())).windowless_root(),
    );
    let frame = || {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("first", Some(WindowSpec::document())).show(ui, |_, _| {});
            Palette::new("second", Some(WindowSpec::document())).show(ui, |_, _| {});
        })
    };
    let no_window = ViewportId::from_hash_of("no window");
    windows.root_info(focus(false));
    windows.child_info(focus(false));
    let opened = frame();
    let first = builder_titled(&opened, "first").0;
    let second = builder_titled(&opened, "second").0;
    windows.child_listed(Some(focus(false)));
    for (focused, activations) in [(no_window, 0), (first, 1), (no_window, 1), (first, 2), (second, 2)] {
        windows.focus(focused);
        frame();
        assert_eq!(os_activation_count(&windows.ctx), activations);
    }
}

/// The app is active while a window it opened with egui itself has the focus: its palette stays above its windows, and the
/// system reader is activated only as the focus comes back from another app. Once that window closes, its focus no longer
/// counts.
#[trial]
fn a_focused_window_opened_with_egui_keeps_the_app_active() {
    let (other, another_app) = (ViewportId::from_hash_of("other"), ViewportId::from_hash_of("another app"));
    let (active, away) = (Some(egui::WindowLevel::AlwaysOnTop), Some(egui::WindowLevel::AlwaysOnBottom));
    for os in [Os::Windows, Os::Linux] {
        let windows = windows_on(os);
        windows.child_info(focus(false));
        let (shows, closes_in_a_repeat) = (Cell::new(true), Cell::new(false));
        let frame = || {
            windows.frame(vec![], vec![], |ui| {
                if shows.get() {
                    ui.ctx().show_viewport_immediate(other, ViewportBuilder::default(), |_, _| {});
                }
                if closes_in_a_repeat.take() {
                    craft_ui::runtime::frame::discard_pass(ui.ctx(), "the trial closes the window in the repeated pass");
                    shows.set(false);
                }
                // Unowned: Windows keeps an owned palette ordinary in every state.
                Palette::new("tool", Some(WindowSpec::tool().owned(false))).show(ui, |_, _| {});
            })
        };
        let level = |out: &Out| builder_titled(out, "tool").1.window_level;
        for (step, window, expected, activations) in [
            ("the main window", ViewportId::ROOT, active, 1),
            ("from the main window to the egui window", other, active, 1),
            ("another app", another_app, away, 1),
            ("from another app to the egui window", other, active, 2),
            ("back to the main window", ViewportId::ROOT, active, 2),
            ("the egui window again", other, active, 2),
        ] {
            windows.root_info(focus(window == ViewportId::ROOT));
            windows.focus(window);
            let out = after_frames(4, frame);
            assert_eq!((level(&out), os_activation_count(&windows.ctx)), (expected, activations), "{os:?}: {step}");
        }
        shows.set(false);
        assert_eq!(level(&after_frames(2, frame)), away, "{os:?}: the frame after the focused egui window closed");
        shows.set(true);
        assert_eq!(level(&after_frames(2, frame)), active, "{os:?}: the frame after the egui window opened with the focus");
        closes_in_a_repeat.set(true);
        assert_eq!(level(&after_frames(2, frame)), away, "{os:?}: the frame after one whose repeated pass closed the egui window");
    }
}

/// A focused window that another egui window shows in its first pass and leaves out of the repeated one has closed: the
/// palette goes to the bottom, as when the app is inactive.
#[trial]
fn a_focused_child_left_out_of_a_repeated_pass_no_longer_keeps_the_app_active() {
    let windows = on_x11();
    let nested = ViewportId::from_hash_of("nested");
    windows.root_info(focus(false));
    windows.child_info(focus(false));
    windows.focus(nested);
    let (shows, repeats) = (Cell::new(true), Cell::new(false));
    let frame = || {
        windows.frame(vec![], vec![], |ui| {
            ui.ctx().show_viewport_immediate(child(), ViewportBuilder::default(), |ui, _| {
                if shows.get() {
                    ui.ctx().show_viewport_immediate(nested, ViewportBuilder::default(), |_, _| {});
                }
                if repeats.take() {
                    craft_ui::runtime::frame::discard_pass(ui.ctx(), "the repeated pass leaves out the focused child");
                    shows.set(false);
                }
            });
            Palette::new("tool", Some(WindowSpec::tool().owned(false))).show(ui, |_, _| {});
        })
    };
    let level = |out: &Out| builder_titled(out, "tool").1.window_level;
    assert_eq!(level(&after_frames(4, frame)), Some(egui::WindowLevel::AlwaysOnTop), "the nested window has the focus");
    repeats.set(true);
    assert_eq!(level(&after_frames(2, frame)), Some(egui::WindowLevel::AlwaysOnBottom), "the frame after the nested window closed");
}

/// A focused window that only a discarded pass leaves out, opened by a mount or with egui itself, keeps the app active: in
/// the pass that takes its place the palette keeps its level, and the system reader is not activated again. The same
/// holds when a plugin that runs after the runtime asks for the discard.
#[trial]
fn a_focused_window_left_out_of_only_a_discarded_pass_keeps_the_app_active() {
    let on = [(Os::Windows, true), (Os::Windows, false), (Os::Linux, true), (Os::Linux, false)];
    for ((os, mounted), late) in on.into_iter().flat_map(|on| [(on, false), (on, true)]) {
        let windows = windows_on(os);
        let discards = Discards::on(&windows, late);
        windows.root_info(focus(false));
        windows.child_info(focus(false));
        let leaves_out = Cell::new(false);
        let frame = || {
            windows.frame(vec![], vec![], |ui| {
                if leaves_out.take() {
                    discards.ask(ui.ctx());
                } else if mounted {
                    Palette::new("window", Some(WindowSpec::document())).show(ui, |_, _| {});
                } else {
                    ui.ctx().show_viewport_immediate(child(), ViewportBuilder::default().with_title("window"), |_, _| {});
                }
                // Unowned: Windows keeps an owned palette ordinary in every state.
                Palette::new("tool", Some(WindowSpec::tool().owned(false))).show(ui, |_, _| {});
            })
        };
        let state = |out: &Out| (builder_titled(out, "tool").1.window_level, os_activation_count(&windows.ctx));
        let active = (Some(egui::WindowLevel::AlwaysOnTop), 1);
        windows.focus(builder_titled(&frame(), "window").0);
        let case = format!("{os:?}, mounted {mounted}, late {late}");
        assert_eq!(state(&after_frames(4, frame)), active, "{case}: the window has the focus");
        leaves_out.set(true);
        assert_eq!(state(&frame()), active, "{case}: the frame whose first pass left the window out");
        assert!(!leaves_out.get(), "{case}: the pass that left the window out ran");
        assert_eq!(state(&after_frames(4, frame)), active, "{case}: the frames after it");
    }
}

/// A modal's window that only a discarded pass leaves out still lowers the palettes in the pass that takes its place, also
/// when a plugin that runs after the runtime asks for the discard.
#[trial]
fn a_modals_window_left_out_of_only_a_discarded_pass_keeps_the_palettes_lowered() {
    for late in [false, true] {
        let windows = on_x11();
        let discards = Discards::on(&windows, late);
        windows.root_info(focus(true));
        windows.child_info(focus(false));
        let leaves_out = Cell::new(false);
        let frame = || {
            windows.frame(vec![], vec![], |ui| {
                Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
                if leaves_out.take() {
                    discards.ask(ui.ctx());
                    return;
                }
                let props = ContainerProps::new().mount(Mount::viewport_with(Overlay::modal(), WindowSpec::dialog()));
                Modal { common: Common::new(), props }.label("dialog").id_salt("dialog").show(ui, |_, _| {});
            })
        };
        let level = |out: &Out| builder_titled(out, "tool").1.window_level;
        assert_eq!(level(&after_frames(10, frame)), Some(egui::WindowLevel::Normal), "late {late}: the dialog lowers the palette");
        leaves_out.set(true);
        assert_eq!(level(&frame()), Some(egui::WindowLevel::Normal), "late {late}: the frame whose first pass left the dialog out");
    }
}

/// A window raised over the focused one stays in front when only a discarded pass leaves it out.
#[trial]
fn a_raised_window_left_out_of_only_a_discarded_pass_stays_in_front() {
    for (os, late) in EVERY_OS.into_iter().flat_map(|os| [(os, false), (os, true)]) {
        let windows = windows_on(os);
        let discards = Discards::on(&windows, late);
        windows.root_info(square(0.0, 600.0));
        let leaves_out = Cell::new(false);
        let shows = |ui: &mut egui::Ui, title: &'static str| {
            Palette::new(title, Some(WindowSpec::document())).show(ui, |ui, _| {
                ui.allocate_exact_size(Vec2::splat(300.0), egui::Sense::hover());
            });
        };
        let frame = || {
            windows.frame(vec![], vec![], |ui| {
                shows(ui, "focused");
                if leaves_out.take() {
                    discards.ask(ui.ctx());
                } else {
                    shows(ui, "raised");
                }
            })
        };
        let out = frame();
        windows.child_info(square(0.0, 300.0));
        let [focused, raised] = ["focused", "raised"].map(|title| builder_titled(&out, title).0);
        let front = || {
            let shared = windows.facts(raised).outer_rect.expect("the document windows report one place");
            WindowHost::of(&windows.ctx).viewports_at(shared.center()).first().copied()
        };
        windows.focus(focused);
        after_frames(3, frame);
        assert_eq!(front(), Some(focused), "{os:?}, late {late}: with the focus");
        assert!(WindowHost::of(&windows.ctx).act(raised, WindowAction::Raise), "{os:?}, late {late}: the window is raised");
        after_frames(3, frame);
        assert_eq!(front(), Some(raised), "{os:?}, late {late}: after the raise");
        leaves_out.set(true);
        after_frames(3, frame);
        assert!(!leaves_out.get(), "{os:?}, late {late}: a pass left the raised window out");
        assert_eq!(front(), Some(raised), "{os:?}, late {late}: after the discarded pass");
    }
}

/// The popup windows of a palette keep their order when only a discarded pass leaves the lower one out: the upper one
/// comes back over it once the palette came in front of both.
#[trial]
fn a_popup_window_left_out_of_only_a_discarded_pass_stays_under_a_newer_one() {
    for late in [false, true] {
        let windows = on_x11();
        let discards = Discards::on(&windows, late);
        windows.root_info(focus(false));
        windows.child_info(focus(false));
        let (shown, leaves_out, closed) = (Cell::new(0), Cell::new(false), RefCell::new(Vec::new()));
        let frame = || {
            windows.frame(vec![], vec![], |ui| {
                Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| {
                    let left_out = leaves_out.take();
                    if left_out {
                        discards.ask(ui.ctx());
                    }
                    for (at, id) in ["older", "newer"].into_iter().enumerate() {
                        if at < shown.get() && !(left_out && at == 0) {
                            let keep = Overlay::popover().dismiss(Dismiss::new().outside(Outside::Keep));
                            let props = ContainerProps::new().mount(Mount::Layer(layer_at_the_menu(keep)));
                            Capture { common: Common::new(), props, closed: &closed }.id_salt(id).show(ui, |_, _| {});
                        }
                    }
                });
            })
        };
        let palette = builder_titled(&frame(), "tool").0;
        windows.focus(palette);
        after_frames(3, frame);
        shown.set(1);
        let older = popup_window(&after_frames(3, frame), palette).expect("the older popup shows in a window of its own");
        shown.set(2);
        let out = after_frames(6, frame);
        let newer = out.builders.iter().map(|(id, _)| *id).find(|id| ![ViewportId::ROOT, palette, older].contains(id));
        let newer = newer.expect("the newer popup shows in a window of its own");
        assert!(windows.in_front(newer, older), "late {late}: the newer popup opens over the older one");
        leaves_out.set(true);
        after_frames(6, frame);
        assert!(!leaves_out.get(), "late {late}: a pass left the older popup out");
        assert!(WindowHost::of(&windows.ctx).act(palette, WindowAction::Raise), "late {late}: the palette is raised");
        after_frames(8, frame);
        assert!(windows.in_front(older, palette), "late {late}: the older popup comes back over the palette");
        assert!(windows.in_front(newer, older), "late {late}: and the newer one over it");
        assert_eq!(*closed.borrow(), [], "late {late}: both stay open");
    }
}

/// The focus that the app gains in a pass that leaves another window out activates the system reader once when that pass
/// is discarded.
#[trial]
fn a_focus_gained_in_a_discarded_pass_activates_the_system_reader_once() {
    for late in [false, true] {
        let windows = windows_on(Os::Linux);
        let discards = Discards::on(&windows, late);
        windows.root_info(focus(false));
        windows.child_info(focus(false));
        let leaves_out = Cell::new(false);
        let frame = || {
            windows.frame(vec![], vec![], |ui| {
                if leaves_out.take() {
                    discards.ask(ui.ctx());
                } else {
                    Palette::new("window", Some(WindowSpec::document())).show(ui, |_, _| {});
                }
            })
        };
        after_frames(4, frame);
        let before = os_activation_count(&windows.ctx);
        windows.root_info(focus(true));
        leaves_out.set(true);
        after_frames(3, frame);
        assert!(!leaves_out.get(), "late {late}: a pass left the window out");
        assert_eq!(os_activation_count(&windows.ctx), before + 1, "late {late}: one activation for the focus");
    }
}

/// A menu of a palette stays open while the focus is on its way to the menu's window, also when a discarded pass leaves
/// the palette out meanwhile.
#[trial]
fn a_menu_waiting_for_the_focus_stays_open_when_a_discarded_pass_leaves_its_palette_out() {
    for late in [false, true] {
        let windows = on_x11();
        let discards = Discards::on(&windows, late);
        windows.root_info(focus(false));
        windows.child_info(focus(false));
        let (open, leaves_out, closed) = (Cell::new(false), Cell::new(false), RefCell::new(Vec::new()));
        let frame = || {
            windows.frame(vec![], vec![], |ui| {
                if leaves_out.take() {
                    discards.ask(ui.ctx());
                    return;
                }
                Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| {
                    if open.get() {
                        Capture { common: Common::new(), props: menu_layer(), closed: &closed }.id_salt("menu").show(ui, |_, _| {});
                    }
                });
            })
        };
        let palette = builder_titled(&frame(), "tool").0;
        windows.focus(palette);
        after_frames(3, frame);
        open.set(true);
        let popup = popup_window(&after_frames(2, frame), palette);
        assert!(popup.is_some(), "late {late}: the menu opened in the palette shows in a popup window");
        // No window of the app reports the focus until the menu's does.
        windows.focus(ViewportId::from_hash_of("no window"));
        after_frames(2, frame);
        assert_eq!(*closed.borrow(), [], "late {late}: the focus is on its way");
        leaves_out.set(true);
        after_frames(3, frame);
        assert!(!leaves_out.get(), "late {late}: a pass left the palette out");
        assert_eq!(*closed.borrow(), [], "late {late}: the focus is still on its way");
    }
}

/// An egui window shown a second time in one pass closes only the windows its first run showed, and the ones opened from
/// those: another window shown between the two runs still counts while it has the focus.
#[trial]
fn an_egui_window_shown_twice_in_a_pass_closes_only_the_windows_inside_it() {
    let [nested, innermost, sibling] = ["nested", "innermost", "sibling"].map(ViewportId::from_hash_of);
    for (focused, after_the_second_run) in [
        (sibling, egui::WindowLevel::AlwaysOnTop),
        (child(), egui::WindowLevel::AlwaysOnTop),
        (nested, egui::WindowLevel::AlwaysOnBottom),
        (innermost, egui::WindowLevel::AlwaysOnBottom),
    ] {
        let windows = on_x11();
        windows.root_info(focus(false));
        windows.child_info(focus(false));
        windows.focus(focused);
        let twice = Cell::new(false);
        let frame = || {
            windows.frame(vec![], vec![], |ui| {
                ui.ctx().show_viewport_immediate(child(), ViewportBuilder::default(), |ui, _| {
                    ui.ctx().show_viewport_immediate(nested, ViewportBuilder::default(), |ui, _| {
                        ui.ctx().show_viewport_immediate(innermost, ViewportBuilder::default(), |_, _| {});
                    });
                });
                ui.ctx().show_viewport_immediate(sibling, ViewportBuilder::default(), |_, _| {});
                if twice.get() {
                    ui.ctx().show_viewport_immediate(child(), ViewportBuilder::default(), |_, _| {});
                }
                Palette::new("tool", Some(WindowSpec::tool().owned(false))).show(ui, |_, _| {});
            })
        };
        let level = |out: &Out| builder_titled(out, "tool").1.window_level;
        assert_eq!(level(&after_frames(4, frame)), Some(egui::WindowLevel::AlwaysOnTop), "{focused:?} has the focus, each window shown once");
        twice.set(true);
        assert_eq!(level(&after_frames(4, frame)), Some(after_the_second_run), "{focused:?} has the focus, the first window shown twice");
    }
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
    // An unowned palette, whose level tells whether the app counts as away (an owned one stands ordinary throughout).
    let spec = || WindowSpec::tool().owned(false);
    // A main window minimized and restored with one palette open; returns the windows, a frame and the palette.
    let restored = || {
        let windows =
            Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows)), Arc::new(FakeSystem::new())));
        let frame = |windows: &Windows, minimized: bool, root_focused: bool| {
            windows.root_info(ViewportInfo { minimized: Some(minimized), focused: Some(root_focused), ..ViewportInfo::default() });
            windows.frame(vec![], vec![], |ui| {
                Palette::new("tool", Some(spec())).show(ui, |_, _| {});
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
        Palette::new("tool", Some(spec())).show(ui, |_, _| {});
    });
    // The app takes the frame's output before the next frame, which acts on the fired Ctrl+F6.
    craft_ui::runtime::frame::take_output(&windows.ctx);
    let next = frame(&windows, false, true);
    assert!([cycled, next].iter().any(|out| out.commands.contains(&(tool, ViewportCommand::Focus))), "Ctrl+F6 focuses the palette");
    windows.focus(tool);
    let back: usize = (0..4).map(|_| focus_to_root(&frame(&windows, false, false))).sum();
    assert_eq!(back, 0, "a palette the user focused with Ctrl+F6 keeps the focus");

    // A native dialog opens as the palette takes the focus: the main window would come over it.
    let (windows, frame, tool) = restored();
    windows.external_modal(true);
    windows.focus(tool);
    let back: usize = (0..4).map(|_| focus_to_root(&frame(&windows, false, false))).sum();
    assert_eq!(back, 0, "the main window leaves the focus to the native dialog");
}

/// A palette shown again after a restore gives the focus back to the window that had it, one the app opened with egui
/// itself. While the document window that window's builder names as its owner is minimized, Windows hides it, and it gets no
/// focus. The document's own pass tells that it is minimized when it runs before the palette's. When it runs after, the
/// root's listing of it does.
#[trial]
fn a_window_hidden_by_its_minimized_owner_gets_no_focus_back_from_a_palette() {
    let window = ViewportId::from_hash_of("egui window");
    for (owned, minimized, document_first, asked) in
        [(true, true, true, 0), (true, true, false, 0), (true, false, true, 1), (true, false, false, 1), (false, true, true, 1)]
    {
        let case = format!("owned: {owned}, minimized: {minimized}, the document's pass first: {document_first}");
        let windows = windows_on(Os::Windows);
        let owner = Cell::new(None);
        let frame = |main_minimized: bool| {
            windows.root_info(ViewportInfo { minimized: Some(main_minimized), ..focus(false) });
            let document = |ui: &mut egui::Ui| {
                Palette::new("document", Some(WindowSpec::document())).show(ui, |ui, _| {
                    // The body can run in the main window before the document's window opens.
                    let document = ui.ctx().viewport_id();
                    if document != ViewportId::ROOT {
                        owner.set(Some(document));
                    }
                });
            };
            windows.frame(vec![], vec![], |ui| {
                if document_first {
                    document(ui);
                }
                Palette::new("host", Some(WindowSpec::document())).show(ui, |ui, _| {
                    let Some(document) = owner.get().filter(|_| ui.ctx().viewport_id() != ViewportId::ROOT) else { return };
                    let builder = ViewportBuilder::default().with_title("egui window");
                    let builder = if owned { builder.with_owner(document) } else { builder };
                    ui.ctx().show_viewport_immediate(window, builder, |_, _| {});
                });
                Palette::new("tool", Some(WindowSpec::tool().owned(false))).show(ui, |_, _| {});
                if !document_first {
                    document(ui);
                }
            })
        };
        windows.focus(window);
        let tool = builder_titled(&after_frames(4, || frame(false)), "tool").0;
        after_frames(3, || frame(true));
        let shown = (0..3).any(|_| frame(false).commands.contains(&(tool, ViewportCommand::Visible(true))));
        assert!(shown, "premise: {case}: the main window restored: the palette is shown again");
        // The windows opened from the main one share these facts, and the window nested in the host has its own.
        windows.child_info(ViewportInfo { minimized: Some(minimized), ..ViewportInfo::default() });
        if document_first {
            windows.child_listed(Some(ViewportInfo { minimized: Some(false), ..ViewportInfo::default() }));
        }
        assert_ne!(windows.facts(window).minimized, Some(true), "premise: {case}: the egui window itself is not minimized");
        windows.focus(tool);
        let back: usize = (0..4).map(|_| focus_requests(&frame(false), window)).sum();
        assert_eq!(back, asked, "{case}: how often the egui window asks for the focus");
    }
}

/// The document window that the builder of an egui window names as its owner is restored as a palette, shown again after a
/// restore of the main window, takes the focus. The palette's pass runs before the document's, whose last pass still told
/// that it is minimized. The egui window gets the focus back once the document's own pass tells that it is restored, but
/// not if it stays minimized, a modal blocks the egui window or the palette lost the focus meanwhile.
#[trial]
fn a_window_gets_the_focus_back_from_a_palette_once_its_owner_is_restored() {
    let window = ViewportId::from_hash_of("egui window");
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Owner {
        /// The root's input lists it as restored before its own pass runs.
        Restored,
        /// Its own pass runs restored while the root's input still lists it as minimized.
        ListedLate,
        /// It is restored a frame after the palette took the focus.
        RestoredLater,
        /// As `RestoredLater`, and the palette loses the focus as it is restored, and gets it again.
        FocusLost,
        /// As `RestoredLater`, and another window opens with an app modal in the same frame.
        BehindModal,
        /// The root's input lists it as restored, but its own passes find it minimized.
        StaysMinimized,
    }
    let cases = [
        (Owner::Restored, 1),
        (Owner::ListedLate, 1),
        (Owner::RestoredLater, 1),
        (Owner::FocusLost, 0),
        (Owner::BehindModal, 0),
        (Owner::StaysMinimized, 0),
    ];
    for host_first in [true, false] {
        for (case, asked) in cases {
            let windows = windows_on(Os::Windows);
            let owner = Cell::new(None);
            let modal = Cell::new(false);
            let frame = |main_minimized: bool| {
                windows.root_info(ViewportInfo { minimized: Some(main_minimized), ..focus(false) });
                let host = |ui: &mut egui::Ui| {
                    Palette::new("host", Some(WindowSpec::document())).show(ui, |ui, _| {
                        let Some(document) = owner.get().filter(|_| ui.ctx().viewport_id() != ViewportId::ROOT) else { return };
                        let builder = ViewportBuilder::default().with_title("egui window").with_owner(document);
                        ui.ctx().show_viewport_immediate(window, builder, |_, _| {});
                    });
                };
                windows.frame(vec![], vec![], |ui| {
                    if host_first {
                        host(ui);
                    }
                    Palette::new("tool", Some(WindowSpec::tool().owned(false))).show(ui, |_, _| {});
                    if !host_first {
                        host(ui);
                    }
                    Palette::new("document", Some(WindowSpec::document())).show(ui, |ui, _| {
                        // The body can run in the main window before the document's window opens.
                        let document = ui.ctx().viewport_id();
                        if document != ViewportId::ROOT {
                            owner.set(Some(document));
                        }
                    });
                    if modal.get() {
                        ui.ctx().show_viewport_immediate(child(), ViewportBuilder::default(), |cui, _| {
                            let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                            Modal { common: Common::new(), props }.id_salt("modal").show(cui, |_, _| {});
                        });
                    }
                })
            };
            let case_text = format!("{case:?}, the egui window's pass first: {host_first}");
            let minimized = |on: bool| ViewportInfo { minimized: Some(on), ..ViewportInfo::default() };
            windows.focus(window);
            let tool = builder_titled(&after_frames(4, || frame(false)), "tool").0;
            after_frames(3, || frame(true));
            let shown = (0..3).any(|_| frame(false).commands.contains(&(tool, ViewportCommand::Visible(true))));
            assert!(shown, "premise: {case_text}: the main window restored: the palette is shown again");
            windows.child_info(minimized(true));
            frame(false);
            assert_ne!(windows.facts(window).minimized, Some(true), "premise: {case_text}: the egui window itself is not minimized");

            let at_once = matches!(case, Owner::Restored | Owner::ListedLate);
            windows.child_info(minimized(!at_once));
            windows.child_listed(Some(minimized(!matches!(case, Owner::Restored | Owner::StaysMinimized))));
            windows.focus(tool);
            let mut back = focus_requests(&frame(false), window);
            assert_eq!(back, usize::from(at_once), "{case_text}: whether the egui window asks for the focus in the first frame");
            if case != Owner::StaysMinimized {
                windows.child_info(minimized(false));
                windows.child_listed(None);
            }
            if case == Owner::FocusLost {
                windows.focus(ViewportId::from_hash_of("no window"));
                back += focus_requests(&frame(false), window);
                windows.focus(tool);
            }
            modal.set(case == Owner::BehindModal);
            back += (0..4).map(|_| focus_requests(&frame(false), window)).sum::<usize>();
            assert_eq!(back, asked, "{case_text}: how often the egui window asks for the focus");
        }
    }
}

/// A palette shown again after a restore reports the focus while the system reports the app inactive: the main window does
/// not ask for a focus that another app may have, nor once the app is active again, which the user did by choosing the
/// palette. The same holds when the palette reports no focus until the app is active again. While the app stays active, the
/// main window asks unless the user pressed the palette.
#[trial]
fn a_palette_gives_no_focus_back_while_the_app_is_inactive() {
    for (left, late, pressed, asked) in [(true, false, false, 0), (true, true, false, 0), (false, false, false, 1), (false, false, true, 0)] {
        let system = Arc::new(FakeSystem::new());
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows)), system.clone()));
        let frame = |minimized: bool, root_focused: bool| {
            windows.root_info(ViewportInfo { minimized: Some(minimized), focused: Some(root_focused), ..ViewportInfo::default() });
            windows.frame(vec![], vec![], |ui| {
                Palette::new("tool", Some(WindowSpec::tool().owned(false))).show(ui, |_, _| {});
            })
        };
        system.set_app_active(Some(true));
        let tool = builder_titled(&after_frames(4, || frame(false, true)), "tool").0;
        after_frames(3, || frame(true, false));
        let shown = (0..3).any(|_| frame(false, true).commands.contains(&(tool, ViewportCommand::Visible(true))));
        assert!(shown, "premise: the main window restored: the palette is shown again");
        if !late {
            windows.focus(tool);
        }
        if left {
            system.set_app_active(Some(false));
            let away: usize = (0..2).map(|_| focus_requests(&frame(false, false), ViewportId::ROOT)).sum();
            assert_eq!(away, 0, "the app is inactive: the main window does not ask for the focus");
        }
        windows.focus(tool);
        system.set_app_active(Some(true));
        if pressed {
            let at = Pos2::new(10.0, 10.0);
            windows.send(tool, vec![moved(at), press(at), release(at)]);
        }
        let back: usize = (0..4).map(|_| focus_requests(&frame(false, false), ViewportId::ROOT)).sum();
        let case = format!("left the app: {left}, focused the palette late: {late}, pressed it: {pressed}");
        assert_eq!(back, asked, "{case}: how often the main window asks for the focus");
    }
}

/// The app becomes active in the pass that shows a palette again, after the main window's pass has read that it is not. That
/// older report ends no focus return: the main window asks for the focus once the palette has it. It also asks when the app
/// becomes active only in the pass in which the palette takes the focus. When the user leaves the app after the pass that
/// found it active, the return ends, and the main window does not ask once the app is active again, also when that is in
/// the pass in which the palette takes the focus.
#[trial]
fn a_report_from_before_a_palette_was_shown_again_ends_no_focus_return() {
    for (active_as_shown, takes_early, leaves, asked) in
        [(true, false, false, 1), (false, true, false, 1), (true, true, false, 0), (true, false, true, 0)]
    {
        let case = format!(
            "active in the pass that shows the palette: {active_as_shown}, the palette takes the focus under an inactive report: {takes_early}, \
             leaves the app: {leaves}"
        );
        let system = Arc::new(FakeSystem::new());
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows)), system.clone()));
        let activates = Cell::new(false);
        let frame = |minimized: bool, root_focused: bool| {
            windows.root_info(ViewportInfo { minimized: Some(minimized), ..focus(root_focused) });
            windows.frame(vec![], vec![], |ui| {
                if activates.get() {
                    system.set_app_active(Some(true));
                }
                Palette::new("tool", Some(WindowSpec::tool().owned(false))).show(ui, |_, _| {});
            })
        };
        system.set_app_active(Some(true));
        let tool = builder_titled(&after_frames(4, || frame(false, true)), "tool").0;
        after_frames(3, || frame(true, false));
        activates.set(active_as_shown);
        let shown = (0..3).any(|_| {
            system.set_app_active(Some(false));
            frame(false, true).commands.contains(&(tool, ViewportCommand::Visible(true)))
        });
        assert!(shown, "premise: {case}: the main window restored: the palette is shown again");
        let mut back = 0;
        if takes_early {
            activates.set(true);
            system.set_app_active(Some(false));
            windows.focus(tool);
            back += focus_requests(&frame(false, false), ViewportId::ROOT);
        }
        activates.set(false);
        if leaves {
            system.set_app_active(Some(false));
            assert_eq!(focus_requests(&frame(false, false), ViewportId::ROOT), 0, "{case}: the app is inactive: the main window does not ask");
        }
        system.set_app_active(Some(true));
        windows.focus(tool);
        back += (0..4).map(|_| focus_requests(&frame(false, false), ViewportId::ROOT)).sum::<usize>();
        assert_eq!(back, asked, "{case}: how often the main window asks for the focus");
    }
}

/// A popup window that has the focus closes in a pass that began with a report of an inactive app, and the app is active by
/// then. The window it was opened from asks for the focus once the next report finds the app active. It does not when that
/// report finds the app inactive, when a deferred window whose own pass has not run since has the focus by then, or when
/// the popup window opens again.
#[trial]
fn a_popup_window_closed_under_an_old_report_gives_its_focus_back_after_the_next_one() {
    let other = ViewportId::from_hash_of("deferred window");
    for (leaves, taken, reopens, asked) in [(false, false, false, 1), (true, false, false, 0), (false, true, false, 0), (false, false, true, 0)] {
        let case = format!("leaves the app: {leaves}, another window takes the focus: {taken}, the popup opens again: {reopens}");
        let system = Arc::new(FakeSystem::new());
        let shell = ShellInfo::default().os(Os::Windows).backend(Backend::X11).caps(Caps::native(Os::Windows));
        let windows = Windows::with(InstallSpec::new(shell, system.clone()));
        windows.child_info(focus(false));
        let (open, activates, deferred, closed) = (Cell::new(false), Cell::new(false), Cell::new(false), RefCell::new(Vec::new()));
        let frame = || {
            let mut is_open = open.get();
            windows.root_info(focus(false));
            windows.frame(vec![], vec![], |ui| {
                if activates.take() {
                    system.set_app_active(Some(true));
                }
                Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| {
                    let sheet = Sheet { common: Common::new(), props: menu_layer(), open: Some(Bind::bound(&mut is_open)), closed: &closed };
                    sheet.id_salt("popup").show(ui, |_, _| {});
                });
                // The root's input lists a window only once its own pass has run in a frame.
                if deferred.get() {
                    ui.ctx().show_viewport_deferred(other, ViewportBuilder::default(), |_, _| {});
                } else {
                    ui.ctx().show_viewport_immediate(other, ViewportBuilder::default(), |_, _| {});
                }
            })
        };
        system.set_app_active(Some(true));
        let palette = builder_titled(&after_frames(4, frame), "tool").0;
        let popup_in = |out: &Out| out.builders.iter().map(|(id, _)| *id).find(|id| ![ViewportId::ROOT, palette, other].contains(id));
        windows.focus(palette);
        after_frames(3, frame);
        open.set(true);
        let Some(popup) = popup_in(&after_frames(2, frame)) else { panic!("premise: {case}: the layer shows in a popup window") };
        windows.focus(popup);
        after_frames(2, frame);
        deferred.set(true);
        assert_eq!(popup_in(&after_frames(2, frame)), Some(popup), "premise: {case}: the popup window is open with the focus");
        open.set(false);
        activates.set(true);
        system.set_app_active(Some(false));
        let closing = frame();
        assert_eq!(popup_in(&closing), None, "premise: {case}: the popup window closed");
        assert_eq!(focus_requests(&closing, palette), 0, "{case}: the palette waits for the next report");
        if leaves {
            system.set_app_active(Some(false));
            assert_eq!(focus_requests(&frame(), palette), 0, "{case}: the app is inactive: the palette does not ask");
        }
        if taken {
            windows.focus(other);
        }
        open.set(reopens);
        system.set_app_active(Some(true));
        let outs: Vec<Out> = (0..4).map(|_| frame()).collect();
        assert_eq!(popup_in(&outs[0]).is_some(), reopens, "premise: {case}: whether the popup window shows");
        let back: usize = outs.iter().map(|out| focus_requests(out, palette)).sum();
        assert_eq!(back, asked, "{case}: how often the palette asks for the focus");
    }
}

/// A popup window that has the focus closes in a deferred window's pass. The app was active in the main window's last pass:
/// the palette it was opened from asks for the focus while the app still is, and not once the user has left the app.
#[trial]
fn a_popup_window_closed_in_a_deferred_windows_pass_gives_no_focus_back_after_the_app_was_left() {
    let panel = ViewportId::from_hash_of("panel");
    for (left, asked) in [(false, 1), (true, 0)] {
        let system = Arc::new(FakeSystem::new());
        let shell = ShellInfo::default().os(Os::Windows).backend(Backend::X11).caps(Caps::native(Os::Windows));
        let windows = Windows::with(InstallSpec::new(shell, system.clone()));
        system.set_app_active(Some(true));
        windows.child_info(focus(false));
        windows.root_info(focus(false));
        let (open, closed) = (Cell::new(false), RefCell::new(Vec::new()));
        let main_pass = || windows.frame(vec![], vec![], |ui| ui.ctx().show_viewport_deferred(panel, ViewportBuilder::default(), |_, _| {}));
        // Runs the panel's pass after the main window's, which sent out `last`, and returns the windows it shows with their
        // titles.
        let panel_pass = |last: &Out| -> Vec<(ViewportId, Option<String>)> {
            let mut viewports: egui::ViewportIdMap<ViewportInfo> = last.builders.iter().map(|(id, _)| (*id, windows.facts(*id))).collect();
            viewports.insert(ViewportId::ROOT, focus(false));
            viewports.insert(panel, ViewportInfo { parent: Some(ViewportId::ROOT), ..focus(false) });
            let time = Some(windows.ctx.input(|input| input.time));
            let mut is_open = open.get();
            let out = windows.ctx.run_ui(egui::RawInput { viewport_id: panel, viewports, time, ..Default::default() }, |ui| {
                Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| {
                    let sheet = Sheet { common: Common::new(), props: menu_layer(), open: Some(Bind::bound(&mut is_open)), closed: &closed };
                    sheet.id_salt("popup").show(ui, |_, _| {});
                });
            });
            let shown = out.viewport_output.iter().map(|(id, viewport)| (*id, viewport.builder.title.clone())).collect();
            out.drop_without_applying_deltas();
            shown
        };
        // The windows after `count` passes of each.
        let passes = |count: usize| (0..count).fold(Default::default(), |_, _| panel_pass(&main_pass()));
        let palette = passes(4).into_iter().find(|(_, title)| title.as_deref() == Some("tool"));
        let Some((palette, _)) = palette else { panic!("premise: left the app: {left}: the palette shows") };
        windows.focus(palette);
        passes(3);
        open.set(true);
        let others = [ViewportId::ROOT, panel, palette];
        let popup = passes(2).into_iter().map(|(id, _)| id).find(|id| !others.contains(id));
        let Some(popup) = popup else { panic!("premise: left the app: {left}: the layer shows in a popup window") };
        windows.focus(popup);
        assert!(passes(3).iter().any(|(id, _)| *id == popup), "premise: left the app: {left}: the popup window is open with the focus");
        open.set(false);
        let last = main_pass();
        system.set_app_active(Some(!left));
        panel_pass(&last);
        // The next frame of the main window hands out what the windows of the panel's pass were sent.
        let requests = focus_requests(&main_pass(), palette);
        assert_eq!(requests, asked, "left the app: {left}: how often the palette asks for the focus");
    }
}

/// A palette shown again takes the focus from a deferred window, whose own pass comes some frames later and gives it the
/// focus back. When the user pressed the palette meanwhile, the palette keeps the focus. The window does not ask either
/// when the system tells that the palette lost the focus, though no window's input shows it yet.
#[trial]
fn a_press_in_a_palette_ends_the_focus_return_of_a_window_whose_pass_comes_later() {
    let window = ViewportId::from_hash_of("deferred window");
    let (kept, renamed, taken) = (Some("tool"), Some("renamed tool"), Some("another window"));
    for (pressed, focused, asked) in [(false, None, 1), (false, kept, 1), (false, renamed, 1), (false, taken, 0), (true, None, 0)] {
        let system = Arc::new(FakeSystem::new());
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows)), system.clone()));
        let deferred = Cell::new(false);
        let frame = |minimized: bool| {
            windows.root_info(ViewportInfo { minimized: Some(minimized), ..focus(false) });
            windows.frame(vec![], vec![], |ui| {
                Palette::new("tool", Some(WindowSpec::tool().owned(false))).show(ui, |_, _| {});
                // The root's input lists a window only once its own pass has run in a frame.
                if deferred.get() {
                    ui.ctx().show_viewport_deferred(window, ViewportBuilder::default(), |_, _| {});
                } else {
                    ui.ctx().show_viewport_immediate(window, ViewportBuilder::default(), |_, _| {});
                }
            })
        };
        windows.focus(window);
        let tool = builder_titled(&after_frames(4, || frame(false)), "tool").0;
        after_frames(3, || frame(true));
        let shown = (0..3).any(|_| frame(false).commands.contains(&(tool, ViewportCommand::Visible(true))));
        assert!(shown, "premise: pressed: {pressed}: the main window restored: the palette is shown again");
        deferred.set(true);
        windows.focus(tool);
        frame(false);
        system.set_window_focused(focused);
        if focused == renamed {
            windows.child_info(ViewportInfo { title: renamed.map(str::to_owned), ..ViewportInfo::default() });
        }
        if pressed {
            let at = Pos2::new(10.0, 10.0);
            windows.send(tool, vec![moved(at), press(at), release(at)]);
        }
        let last = after_frames(4, || frame(false));
        let mut viewports: egui::ViewportIdMap<ViewportInfo> = last.builders.iter().map(|(id, _)| (*id, windows.facts(*id))).collect();
        viewports.insert(ViewportId::ROOT, focus(false));
        viewports.insert(window, ViewportInfo { parent: Some(ViewportId::ROOT), ..focus(false) });
        let time = Some(windows.ctx.input(|input| input.time));
        let out = windows.ctx.run_ui(egui::RawInput { viewport_id: window, viewports, time, ..Default::default() }, |_| {});
        let commands = out.viewport_output.get(&window).map(|viewport| viewport.commands.clone()).unwrap_or_default();
        out.drop_without_applying_deltas();
        let requests = commands.iter().filter(|command| **command == ViewportCommand::Focus).count();
        let case = format!("pressed: {pressed}, the system tells the focus in: {focused:?}");
        assert_eq!(requests, asked, "{case}: how often the deferred window asks for the focus in its own pass");
    }
}

/// A palette opened from a deferred window, shown again after a restore, reports the focus in a pass that runs without the
/// main window's. The app was active in the main window's last pass, and the user has switched to another app since: the
/// main window does not ask for the focus, then or once the app is active again. While the app stays active, it asks once.
#[trial]
fn a_palette_in_a_deferred_window_gives_no_focus_back_under_an_old_report_of_an_active_app() {
    let panel = ViewportId::from_hash_of("panel");
    for (left, asked) in [(false, 1), (true, 0)] {
        let system = Arc::new(FakeSystem::new());
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows)), system.clone()));
        system.set_app_active(Some(true));
        let frame = |minimized: bool, root_focused: bool| {
            windows.root_info(ViewportInfo { minimized: Some(minimized), ..focus(root_focused) });
            windows.frame(vec![], vec![], |ui| ui.ctx().show_viewport_deferred(panel, ViewportBuilder::default(), |_, _| {}))
        };
        // Runs the panel's pass after the main window's, which sent out `last`, and returns the commands it sends to `to`.
        let panel_pass = |last: &Out, root_focused: bool, to: ViewportId| -> Vec<ViewportCommand> {
            let mut viewports: egui::ViewportIdMap<ViewportInfo> = last.builders.iter().map(|(id, _)| (*id, windows.facts(*id))).collect();
            viewports.insert(ViewportId::ROOT, focus(root_focused));
            viewports.insert(panel, ViewportInfo { parent: Some(ViewportId::ROOT), ..focus(false) });
            let time = Some(windows.ctx.input(|input| input.time));
            let out = windows.ctx.run_ui(egui::RawInput { viewport_id: panel, viewports, time, ..Default::default() }, |ui| {
                Palette::new("tool", Some(WindowSpec::tool().owned(false))).show(ui, |_, _| {});
            });
            let commands = out.viewport_output.get(&to).map(|viewport| viewport.commands.clone()).unwrap_or_default();
            out.drop_without_applying_deltas();
            commands
        };
        windows.focus(ViewportId::from_hash_of("no window"));
        for _ in 0..4 {
            panel_pass(&frame(false, true), true, ViewportId::ROOT);
        }
        let tool = builder_titled(&frame(false, true), "tool").0;
        for _ in 0..3 {
            panel_pass(&frame(true, false), false, ViewportId::ROOT);
        }
        let shown = (0..3).any(|_| panel_pass(&frame(false, true), true, tool).contains(&ViewportCommand::Visible(true)));
        assert!(shown, "premise: left the app: {left}: the main window restored: the palette is shown again");
        let last = frame(false, true);
        windows.focus(tool);
        system.set_app_active(Some(!left));
        let requests = panel_pass(&last, false, ViewportId::ROOT).into_iter().filter(|command| *command == ViewportCommand::Focus).count();
        assert_eq!(requests, asked, "left the app: {left}: how often the main window asks for the focus in the panel's pass");
        if left {
            let away = focus_requests(&frame(false, false), ViewportId::ROOT);
            system.set_app_active(Some(true));
            let back: usize = (0..3).map(|_| focus_requests(&frame(false, false), ViewportId::ROOT)).sum();
            assert_eq!((away, back), (0, 0), "how often the main window asks while the app is inactive and once it is active again");
        }
    }
}

/// A palette shown again after a restore reports the focus, and a third window takes it before the pass of the window that
/// had it: that window does not ask for the focus. Without the third window it asks once.
#[trial]
fn a_window_that_takes_the_focus_before_the_recipient_runs_ends_the_focus_return() {
    let (window, third) = (ViewportId::from_hash_of("egui window"), ViewportId::from_hash_of("third window"));
    for (taken, asked) in [(false, 1), (true, 0)] {
        let windows = windows_on(Os::Windows);
        let takes = Cell::new(false);
        let frame = |minimized: bool| {
            windows.root_info(ViewportInfo { minimized: Some(minimized), ..focus(false) });
            windows.frame(vec![], vec![], |ui| {
                Palette::new("tool", Some(WindowSpec::tool().owned(false))).show(ui, |_, _| {});
                if takes.get() {
                    windows.focus(third);
                }
                ui.ctx().show_viewport_immediate(third, ViewportBuilder::default(), |_, _| {});
                ui.ctx().show_viewport_immediate(window, ViewportBuilder::default(), |_, _| {});
            })
        };
        windows.focus(window);
        let tool = builder_titled(&after_frames(4, || frame(false)), "tool").0;
        after_frames(3, || frame(true));
        let shown = (0..3).any(|_| frame(false).commands.contains(&(tool, ViewportCommand::Visible(true))));
        assert!(shown, "premise: a third window takes the focus: {taken}: the main window restored: the palette is shown again");
        windows.focus(tool);
        takes.set(taken);
        let back: usize = (0..3).map(|_| focus_requests(&frame(false), window)).sum();
        assert_eq!(back, asked, "a third window takes the focus: {taken}: how often the egui window asks for the focus");
    }
}

/// A palette opened from a deferred window takes the focus as it is shown again. Its own pass does not run with the main
/// window's. The egui window that had the focus gets it back once the document window that owns it is restored, but not
/// when the palette lost the focus by then, also where only the system tells so and the main window's input still lists the
/// palette with the focus, nor when the system reports the app inactive before the egui window's own pass takes the focus
/// back.
#[trial]
fn a_palette_in_a_deferred_window_gives_the_focus_back_while_only_the_main_window_runs() {
    let (window, panel) = (ViewportId::from_hash_of("egui window"), ViewportId::from_hash_of("panel"));
    for (leaves, moves, focused, asked) in [
        (false, false, None, 1),
        (false, false, Some("tool"), 1),
        (false, false, Some("another window"), 0),
        (false, true, None, 0),
        (true, false, None, 0),
    ] {
        let case = format!("the user leaves the app: {leaves}, focuses another window: {moves}, the system tells the focus in: {focused:?}");
        let system = Arc::new(FakeSystem::new());
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows)), system.clone()));
        let owner = Cell::new(None);
        let frame = |main_minimized: bool| {
            windows.root_info(ViewportInfo { minimized: Some(main_minimized), ..focus(false) });
            windows.frame(vec![], vec![], |ui| {
                Palette::new("document", Some(WindowSpec::document())).show(ui, |ui, _| {
                    // The body can run in the main window before the document's window opens.
                    let document = ui.ctx().viewport_id();
                    if document != ViewportId::ROOT {
                        owner.set(Some(document));
                    }
                });
                Palette::new("host", Some(WindowSpec::document())).show(ui, |ui, _| {
                    let Some(document) = owner.get().filter(|_| ui.ctx().viewport_id() != ViewportId::ROOT) else { return };
                    let builder = ViewportBuilder::default().with_title("egui window").with_owner(document);
                    ui.ctx().show_viewport_immediate(window, builder, |_, _| {});
                });
                ui.ctx().show_viewport_deferred(panel, ViewportBuilder::default(), |_, _| {});
            })
        };
        // Runs the panel's pass after the main window's, which sent out `last`, and tells whether it shows the palette again.
        let panel_pass = |last: &Out| {
            let mut viewports: egui::ViewportIdMap<ViewportInfo> = last.builders.iter().map(|(id, _)| (*id, windows.facts(*id))).collect();
            viewports.insert(ViewportId::ROOT, focus(false));
            viewports.insert(panel, ViewportInfo { parent: Some(ViewportId::ROOT), ..focus(false) });
            let time = Some(windows.ctx.input(|input| input.time));
            let out = windows.ctx.run_ui(egui::RawInput { viewport_id: panel, viewports, time, ..Default::default() }, |ui| {
                Palette::new("tool", Some(WindowSpec::tool().owned(false))).show(ui, |_, _| {});
            });
            let tool = out.viewport_output.values().find(|viewport| viewport.builder.title.as_deref() == Some("tool"));
            let shown = tool.is_some_and(|tool| tool.commands.contains(&ViewportCommand::Visible(true)));
            out.drop_without_applying_deltas();
            shown
        };
        let both = |main_minimized: bool| {
            let out = frame(main_minimized);
            (panel_pass(&out), out)
        };
        windows.focus(window);
        for _ in 0..4 {
            both(false);
        }
        let tool = builder_titled(&frame(false), "tool").0;
        for _ in 0..3 {
            both(true);
        }
        let shown = (0..3).any(|_| both(false).0);
        assert!(shown, "premise: {case}: the main window restored: the palette is shown again");
        windows.child_info(ViewportInfo { minimized: Some(!leaves), ..ViewportInfo::default() });
        let last = frame(false);
        windows.focus(tool);
        panel_pass(&last);
        if leaves {
            system.set_app_active(Some(false));
        }
        let first = focus_requests(&frame(false), window);
        assert_eq!(first, 0, "{case}: the owner is minimized or the app inactive: the egui window does not ask for the focus");
        if moves {
            windows.focus(ViewportId::from_hash_of("another window"));
        }
        system.set_window_focused(focused);
        windows.child_info(ViewportInfo { minimized: Some(false), ..ViewportInfo::default() });
        system.set_app_active(Some(true));
        let back: usize = (0..3).map(|_| focus_requests(&frame(false), window)).sum();
        assert_eq!(back, asked, "{case}: how often the egui window asks for the focus");
    }
}

/// Two palettes shown again after a restore: the one that takes the focus gives it back once, the other gives none
/// back when it takes the focus later, and a third window that takes the focus ends the wait for the main window.
#[trial]
fn a_third_window_taking_the_focus_ends_the_focus_return() {
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows)), Arc::new(FakeSystem::new())));
    let frame = |minimized: bool, root_focused: bool| {
        windows.root_info(ViewportInfo { minimized: Some(minimized), focused: Some(root_focused), ..ViewportInfo::default() });
        // Unowned palettes, whose level tells whether the app counts as away.
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool().owned(false))).show(ui, |_, _| {});
            Palette::new("other", Some(WindowSpec::tool().owned(false))).show(ui, |_, _| {});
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

/// On Windows, a tool palette opened from a windowless root has no OS owner. It stands above the focused document
/// and drops to the bottom when the app becomes inactive.
#[trial]
fn a_tool_palette_opened_from_a_windowless_root_drops_while_the_app_is_inactive() {
    let (windows, frame, doc, _) = windowless_palette_restored();
    let settled = |focused| {
        windows.focus(focused);
        for _ in 0..4 {
            frame(&windows);
        }
        frame(&windows)
    };

    let active = settled(doc);
    let builder = builder_titled(&active, "tool").1;
    assert_eq!(builder.owner, None, "the windowless root cannot own the tool palette");
    assert_eq!(builder.window_level, Some(egui::WindowLevel::AlwaysOnTop), "the palette stands above the focused document");

    let inactive = settled(ViewportId::from_hash_of("no window"));
    let builder = builder_titled(&inactive, "tool").1;
    assert_eq!(builder.window_level, Some(egui::WindowLevel::AlwaysOnBottom), "the inactive app's unowned palette goes to the bottom");
}

/// On Windows, a tool palette loses its OS owner when it moves from a document window to a windowless root.
/// It stands above the focused document and drops to the bottom when the app becomes inactive.
#[trial]
fn a_tool_palette_moved_to_a_windowless_root_drops_while_the_app_is_inactive() {
    let os = Os::Windows;
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())).windowless_root());
    let tool = egui::Id::unique("tool");
    let show_tool = |ui: &mut egui::Ui| {
        Palette::new("tool", Some(WindowSpec::tool())).id(tool).show(ui, |_, _| {});
    };
    let frame = |from_document: bool| {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("doc", Some(WindowSpec::document())).show(ui, |ui, _| {
                if from_document {
                    show_tool(ui);
                }
            });
            if !from_document {
                show_tool(ui);
            }
        })
    };
    windows.child_info(ViewportInfo { minimized: Some(false), ..ViewportInfo::default() });
    let first = frame(true);
    let doc = builder_titled(&first, "doc").0;
    let (id, builder) = builder_titled(&first, "tool");
    assert_eq!(builder.owner, Some(doc), "the document window owns the palette when it opens");

    let settled = |focused| {
        windows.focus(focused);
        for _ in 0..4 {
            frame(false);
        }
        frame(false)
    };
    let active = settled(doc);
    let (recreated_id, builder) = builder_titled(&active, "tool");
    assert_eq!(recreated_id, id, "the palette keeps its viewport ID");
    assert_eq!(builder.owner, Some(ViewportId::ROOT), "the builder keeps naming the current opener");
    assert_eq!(builder.window_level, Some(egui::WindowLevel::AlwaysOnTop), "the palette stands above the focused document");

    let inactive = settled(ViewportId::from_hash_of("no window"));
    let builder = builder_titled(&inactive, "tool").1;
    assert_eq!(builder.window_level, Some(egui::WindowLevel::AlwaysOnBottom), "the inactive app's unowned palette goes to the bottom");
}

/// On Windows, a palette that moves from a document window to a windowless root loses its OS owner, and no longer owns
/// the window of its open popover: the popover changes its level with the palette from then on.
#[trial]
fn a_popover_follows_its_palette_that_moves_to_a_windowless_root() {
    let os = Os::Windows;
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())).windowless_root());
    let (open, closed) = (Cell::new(false), RefCell::default());
    let tool = egui::Id::unique("tool");
    let show_tool = |ui: &mut egui::Ui| {
        Palette::new("tool", Some(WindowSpec::tool())).id(tool).show(ui, |ui, _| {
            let mut shown = open.get();
            let props = ContainerProps::new().mount(Mount::Layer(layer_at_the_menu(Overlay::popover())));
            let layer = Sheet { common: Common::new(), props, open: Some(Bind::bound(&mut shown)), closed: &closed };
            layer.id_salt("layer").show(ui, |_, _| {});
            open.set(shown);
        });
    };
    let frame = |from_document: bool| {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("doc", Some(WindowSpec::document())).show(ui, |ui, _| {
                if from_document {
                    show_tool(ui);
                }
            });
            if !from_document {
                show_tool(ui);
            }
        })
    };
    windows.child_info(focus(false));
    let first = after_frames(3, || frame(true));
    let (palette, doc) = (builder_titled(&first, "tool").0, builder_titled(&first, "doc").0);
    windows.focus(palette);
    after_frames(3, || frame(true));
    open.set(true);
    let opened = after_frames(3, || frame(true));
    let popup = opened.builders.iter().map(|(id, _)| *id).find(|id| ![ViewportId::ROOT, palette, doc].contains(id));
    let popup = popup.expect("the popover shows in a popup window");
    let settled = |focused, from_document| {
        windows.focus(focused);
        let out = after_frames(PAST_THE_WAIT, || frame(from_document));
        let builder = out.builders.iter().find(|(id, _)| *id == popup).map(|(_, builder)| (builder.owner, builder.window_level));
        builder.expect("the popover stays open")
    };
    assert_eq!(settled(popup, true), (Some(palette), Some(egui::WindowLevel::Normal)), "the owned palette owns the popover's window");
    // A window that lost its owner names itself.
    assert_eq!(settled(popup, false), (Some(popup), Some(egui::WindowLevel::AlwaysOnTop)), "the moved palette owns it no more");
    let away = settled(ViewportId::from_hash_of("another app"), false);
    assert_eq!(away, (Some(popup), Some(egui::WindowLevel::AlwaysOnBottom)), "the popover goes behind the other app with its palette");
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
        let windows = Windows::with(InstallSpec::new(linux_on(backend), Arc::new(FakeSystem::new())));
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

    let windows = Windows::with(InstallSpec::new(linux_on(Backend::X11), Arc::new(FakeSystem::new())));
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
        let windows = Windows::with(InstallSpec::new(linux_on(backend), Arc::new(FakeSystem::new())));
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

/// The resizable dialog window of `least` over a body of `content`, and what it asks the OS for.
struct SizedDialog {
    windows: Windows,
    content: Cell<Vec2>,
    least: Vec2,
}

impl SizedDialog {
    fn new(content: Vec2, least: Vec2) -> Self {
        Self { windows: Windows::new(), content: Cell::new(content), least }
    }

    fn frame(&self) -> Out {
        self.windows.frame(vec![], vec![], |ui| {
            Palette::resizable("sized", self.least).show(ui, |ui, _| {
                ui.allocate_exact_size(self.content.get(), egui::Sense::hover());
            });
        })
    }

    /// The window reports that it stands at `size`.
    fn report(&self, size: Vec2) {
        self.report_as(size, 1.0, false);
    }

    /// The window reports that it stands at `size` on a display of `scale`, and whether it is maximized.
    fn report_as(&self, size: Vec2, scale: f32, maximized: bool) {
        let rect = Some(Rect::from_min_size(Pos2::new(100.0, 100.0), size));
        let (scale, maximized) = (Some(scale), Some(maximized));
        let info = ViewportInfo { inner_rect: rect, outer_rect: rect, native_pixels_per_point: scale, maximized, ..ViewportInfo::default() };
        self.windows.child_info(info);
    }

    /// The window reports that, and runs a few frames.
    fn seen_at(&self, size: Vec2, scale: f32, maximized: bool) {
        self.report_as(size, scale, maximized);
        self.sent();
    }

    /// The last size the window is sent in a few frames.
    fn sent(&self) -> Option<Vec2> {
        (0..4).fold(None, |last, _| self.sent_in_a_frame().or(last))
    }

    /// The size the window is sent in one frame.
    fn sent_in_a_frame(&self) -> Option<Vec2> {
        let mut sizes = self.frame().commands.into_iter().filter_map(|(id, command)| match command {
            ViewportCommand::InnerSize(size) if id != ViewportId::ROOT => Some(size),
            _ => None,
        });
        sizes.next_back()
    }
}

/// A dialog window the user can resize follows its content's size until the user resizes it, and then keeps the size
/// the user gave it, also when its content changes.
#[trial]
fn a_resizable_dialog_window_keeps_the_size_the_user_gives_it() {
    let dialog = SizedDialog::new(Vec2::new(300.0, 200.0), Vec2::new(240.0, 120.0));
    dialog.frame();
    dialog.report(Vec2::new(800.0, 600.0));
    let opened = dialog.sent().expect("the window takes its content's size");
    dialog.report(opened);
    assert_eq!(dialog.sent(), None, "the window stands at its content's size");
    dialog.content.set(Vec2::new(320.0, 200.0));
    let grown = dialog.sent().expect("the window follows its content");
    assert!(grown.x > opened.x, "it grows with its content: {opened:?} to {grown:?}");
    dialog.report(grown);
    dialog.sent();
    dialog.report(grown + Vec2::splat(150.0));
    assert_eq!(dialog.sent(), None, "the window keeps the user's size");
    dialog.content.set(Vec2::new(340.0, 260.0));
    assert_eq!(dialog.sent(), None, "it keeps it when its content changes");
    dialog.report(grown);
    assert_eq!(dialog.sent(), None, "it stays the user's back at the size it was given");
}

/// Content that changes while nothing may be sent to a resizable dialog window sizes the window afterwards.
#[trial]
fn a_resizable_dialog_window_takes_a_content_size_that_had_to_wait() {
    let dialog = SizedDialog::new(Vec2::new(300.0, 200.0), Vec2::new(240.0, 120.0));
    dialog.frame();
    dialog.report(Vec2::new(800.0, 600.0));
    let opened = dialog.sent().expect("the window takes its content's size");
    dialog.report(opened);
    dialog.sent();
    dialog.report_as(opened, 1.0, true);
    dialog.content.set(Vec2::new(340.0, 240.0));
    assert_eq!(dialog.sent(), None, "nothing is sent to a maximized window");
    dialog.report(opened);
    let grown = dialog.sent().expect("the waiting size goes out");
    assert!(grown.x > opened.x, "it is the new content's size: {opened:?} to {grown:?}");
}

/// A size that is not the user's does not make a resizable dialog window the user's: the one the OS gives in place of
/// the size sent, the old one of a window that moves to a display of another scale, and the maximized one a restored
/// window still reports.
#[trial]
fn a_resizable_dialog_window_still_follows_its_content_after_a_size_not_the_users() {
    let follows_after = |reports: fn(&SizedDialog, Vec2), what: &str| {
        let dialog = SizedDialog::new(Vec2::new(300.0, 200.0), Vec2::new(240.0, 120.0));
        dialog.frame();
        dialog.report(Vec2::new(800.0, 600.0));
        let opened = (0..4).find_map(|_| dialog.sent_in_a_frame()).expect("the window takes its content's size");
        reports(&dialog, opened);
        dialog.report(opened);
        dialog.sent();
        dialog.content.set(Vec2::new(340.0, 240.0));
        assert!(dialog.sent().is_some_and(|grown| grown.x > opened.x), "{what}");
    };
    follows_after(|dialog, opened| dialog.seen_at(opened * 1.5, 1.0, false), "a size the OS gives in place of the one sent");
    follows_after(
        |dialog, opened| {
            dialog.seen_at(opened, 1.0, false);
            dialog.seen_at(opened * 2.0, 2.0, false);
        },
        "the old size on a display of another scale",
    );
    follows_after(
        |dialog, opened| {
            dialog.seen_at(opened, 1.0, false);
            dialog.seen_at(opened * 3.0, 1.0, true);
            dialog.seen_at(opened * 3.0, 1.0, false);
        },
        "the maximized size of a restored window",
    );
}

/// A change of the interface zoom is no resize by the user: the OS window keeps its pixels, so it reports fewer points
/// at the same native scale, and a resizable dialog window not yet resized by the user is sent its content's size again.
/// One the user resized stays the user's.
#[trial]
fn a_resizable_dialog_window_follows_its_content_through_a_change_of_the_interface_scale() {
    const ZOOM: f32 = 1.25;
    let after_zoom = |user_resizes: bool| {
        let dialog = SizedDialog::new(Vec2::new(300.0, 200.0), Vec2::new(240.0, 120.0));
        dialog.frame();
        dialog.report(Vec2::new(800.0, 600.0));
        let opened = (0..4).find_map(|_| dialog.sent_in_a_frame()).expect("the window takes its content's size");
        dialog.report(opened);
        assert_eq!(dialog.sent(), None, "the window stands at its content's size");
        if user_resizes {
            dialog.report(opened + Vec2::splat(100.0));
            assert_eq!(dialog.sent(), None, "the window keeps the user's size");
        }
        let stands = if user_resizes { opened + Vec2::splat(100.0) } else { opened };
        dialog.windows.root_env(RootEnv::default().scale(Scale::new(ZOOM)));
        // The OS window keeps its pixels, so it stands at fewer points.
        let shrunk = stands / ZOOM;
        dialog.report(shrunk);
        (shrunk, dialog.sent())
    };
    let (shrunk, sent) = after_zoom(false);
    let sent = sent.expect("the window is sent its content's size again");
    assert!(sent.x > shrunk.x, "the window is not left cut off at {shrunk:?}: it is sent {sent:?}");
    assert_eq!(after_zoom(true).1, None, "the size of a window the user resized is kept through a change of the scale");
}

/// A resizable dialog window with less content than the least size a resize leaves opens at its content's size: the
/// OS is never told a least size above it.
#[trial]
fn a_resizable_dialog_window_opens_at_a_content_size_below_its_least_size() {
    let dialog = SizedDialog::new(Vec2::new(150.0, 80.0), Vec2::new(500.0, 400.0));
    let least = || builder_titled(&dialog.frame(), "sized").1.min_inner_size;
    assert_eq!(least(), None, "no least size goes out before the content's size is known");
    dialog.report(Vec2::new(800.0, 600.0));
    let opened = dialog.sent().expect("the window takes its content's size");
    assert!(opened.x < dialog.least.x && opened.y < dialog.least.y, "the content is smaller than the least size: {opened:?}");
    let least = least().expect("a least size goes out");
    assert!(least.x <= opened.x && least.y <= opened.y, "the least size {least:?} leaves the window at {opened:?}");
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

/// #3580: a full-window container's first window, with nothing saved, opens at its opener's place with its size fitted
/// to the opener's monitor. A maximized opener's content size, given to a window with a native frame of its own, would
/// otherwise run off the work area; and the fitted place is no lasting rule: a window the user moves stays there.
#[trial]
fn a_full_window_viewports_first_window_fits_the_work_area_of_its_openers_monitor() {
    use craft_behavior::{Monitor, MonitorKey};
    let work = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 560.0));
    let system = Arc::new(FakeSystem::new());
    let monitor = Monitor::new(MonitorKey::new("only", [800, 600]), [0, 0], [800, 600], 1.0).with_work_px([0, 0], [800, 560]);
    system.set_monitors(vec![monitor]);
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system));
    // The opener is maximized: its frame hangs past the work area's edges, as the OS places a maximized window.
    let outer = Rect::from_min_size(Pos2::new(-8.0, -8.0), Vec2::new(816.0, 576.0));
    let inner = Rect::from_min_max(Pos2::new(0.0, 30.0), Pos2::new(800.0, 560.0));
    windows.root_info(ViewportInfo {
        inner_rect: Some(inner),
        outer_rect: Some(outer),
        native_pixels_per_point: Some(1.0),
        maximized: Some(true),
        ..ViewportInfo::default()
    });
    let frame = || {
        windows.frame(vec![], vec![], |ui| {
            Palette::full_window_with("Workspace", WindowSpec::dialog().chrome(WindowChrome::Native)).show(ui, |_, _| {});
        })
    };
    frame();
    let out = frame();
    let (dialog, builder) = builder_titled(&out, "Workspace");
    let size = builder.inner_size.expect("the window opens at a size");
    let corner = builder.position.expect("the window opens at a place on the opener's monitor");
    let decoration = outer.size() - inner.size();
    let opened = Rect::from_min_size(corner, size + decoration);
    assert!(work.contains_rect(opened), "the window and its frame open inside the work area {work:?}: {opened:?}");

    let moved = Rect::from_min_size(Pos2::new(300.0, 200.0), size);
    windows.child_info(ViewportInfo {
        inner_rect: Some(moved),
        outer_rect: Some(moved.expand2(decoration / 2.0)),
        native_pixels_per_point: Some(1.0),
        ..ViewportInfo::default()
    });
    let placed: Vec<ViewportCommand> = (0..4)
        .flat_map(|_| frame().commands)
        .filter(|(id, command)| *id == dialog && matches!(command, ViewportCommand::OuterPosition(_)))
        .map(|(_, command)| command)
        .collect();
    assert_eq!(placed, Vec::<ViewportCommand>::new(), "a window the user moved is not put back");
}

/// #3580 on Wayland: the opener reports no rect there and the platform gives no window positions, so a full-window
/// container's first window is fitted in size alone, to the work area of the monitor of the opener's scale, and is
/// sent to no place. At interface zoom 2 its size in points is half the area's.
#[trial]
fn a_full_window_viewports_first_window_without_an_opener_rect_fits_the_work_area_in_size() {
    use craft_behavior::{Monitor, MonitorKey};
    use craft_ui::runtime::env::{RootEnv, Scale};
    let work = Vec2::new(800.0, 500.0);
    for zoom in [1.0, 2.0] {
        let system = Arc::new(FakeSystem::new());
        let monitor = Monitor::new(MonitorKey::new("only", [800, 600]), [0, 0], [800, 600], 1.0).with_work_px([0, 0], [800, 500]);
        system.set_monitors(vec![monitor]);
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Linux).backend(Backend::Wayland), system));
        windows.root_env(RootEnv::new().scale(Scale::new(zoom)));
        windows.root_info(ViewportInfo { native_pixels_per_point: Some(1.0), ..ViewportInfo::default() });
        // The zoom applies before the window opens.
        windows.frame(vec![], vec![], |_| {});
        let out = windows.frame(vec![], vec![], |ui| {
            Palette::full_window("Workspace").show(ui, |_, _| {});
        });
        let (_, builder) = builder_titled(&out, "Workspace");
        let size = builder.inner_size.expect("the window opens at a size") * zoom;
        assert!(size.x <= work.x && size.y <= work.y, "the window opens inside the work area {work:?} at zoom {zoom}: {size:?}");
        assert_eq!(builder.position, None, "no place is asked of a platform that keeps window positions to itself");
    }
}

/// #3580 on Wayland, with two monitors: the window can open on either, so a size that fits one of them is left as it
/// is, whichever the platform lists first; a size no monitor holds is shrunk to the largest.
#[trial]
fn a_full_window_viewports_size_without_an_opener_rect_shrinks_only_when_no_monitor_holds_it() {
    use craft_behavior::{Monitor, MonitorKey};
    let first_size = |monitors: Vec<Monitor>| {
        let system = Arc::new(FakeSystem::new());
        system.set_monitors(monitors);
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Linux).backend(Backend::Wayland), system));
        windows.root_info(ViewportInfo { native_pixels_per_point: Some(1.0), ..ViewportInfo::default() });
        let frame = || {
            windows.frame(vec![], vec![], |ui| {
                Palette::full_window("Workspace").show(ui, |_, _| {});
            })
        };
        let out = frame();
        builder_titled(&out, "Workspace").1.inner_size.expect("the window opens at a size")
    };
    let small = Monitor::new(MonitorKey::new("small", [320, 200]), [0, 0], [320, 200], 1.0);
    let large = Monitor::new(MonitorKey::new("large", [8000, 6000]), [320, 0], [8000, 6000], 1.0);
    let natural = first_size(vec![large.clone()]);
    assert!(natural.x > 320.0 && natural.y > 200.0, "the opening size is past the small monitor: {natural:?}");
    for monitors in [vec![small.clone(), large.clone()], vec![large, small.clone()]] {
        assert_eq!(first_size(monitors), natural, "a size the large monitor holds is kept");
    }
    let shrunk = first_size(vec![small]);
    assert!(shrunk.x <= 320.0 && shrunk.y <= 200.0, "a size no monitor holds is shrunk to the monitor: {shrunk:?}");
}

/// #3580: a maximized opener that draws its own frame reports only the overhang of a maximized window, no title bar.
/// The dialog's native frame has a title bar all the same: it and its frame open inside the work area.
#[trial]
fn a_native_dialog_from_a_maximized_opener_that_draws_its_own_frame_keeps_room_for_its_title_bar() {
    // A native title bar and borders take about 39 pixels of height at 100 %, whatever the interface zoom.
    first_dialogs_of_maximized_opener(&WindowSpec::dialog(), Vec2::new(16.0, 39.0));
}

/// #3580: a dialog that draws its own frame has no native frame to overhang with, so it does not start at the corner
/// of a maximized Windows opener, which lies past the work area.
#[trial]
fn a_dialog_that_draws_its_own_frame_opens_inside_the_work_area_from_a_maximized_opener() {
    first_dialogs_of_maximized_opener(&WindowSpec::dialog().chrome(WindowChrome::Integrated), Vec2::ZERO);
}

/// Checks that a full-window container's first window opened as `spec` tells lies inside the work area with `frame`
/// pixels around it, and covers as many pixels at interface zoom 2 as at zoom 1, also when it opens in the pass that
/// changes the zoom.
fn first_dialogs_of_maximized_opener(spec: &WindowSpec, frame: Vec2) {
    let (work, opened, size) = first_dialog_of_maximized_opener(spec, 1.0, 1.0);
    let outer = Rect::from_min_size(opened, size + frame);
    assert!(work.contains_rect(outer), "the window and its frame open inside the work area {work:?}: {outer:?}");
    for before in [2.0, 1.0] {
        let (_, corner, zoomed) = first_dialog_of_maximized_opener(spec, before, 2.0);
        assert_eq!((corner, zoomed), (opened, size), "the window takes the same pixels at zoom 2, opened from zoom {before}");
    }
}

/// The corner and inner size a full-window container's first window opens at, from a maximized opener on Windows that
/// draws its own frame, on an 800x600 work area: `(work area, corner, size)`, all in pixels. The interface zoom goes
/// from `before` to `zoom` in the pass that opens the window. A lower monitor lies to the left, where the opener's
/// corner in points at zoom 2 would be if they were pixels.
fn first_dialog_of_maximized_opener(spec: &WindowSpec, before: f32, zoom: f32) -> (Rect, Pos2, Vec2) {
    use craft_behavior::{Monitor, MonitorKey};
    use craft_ui::runtime::env::{RootEnv, Scale};
    let work = Rect::from_min_size(Pos2::new(1000.0, 0.0), Vec2::new(800.0, 600.0));
    let system = Arc::new(FakeSystem::new());
    system.set_monitors(vec![
        Monitor::new(MonitorKey::new("left", [1000, 400]), [0, 0], [1000, 400], 1.0).with_work_px([0, 0], [1000, 400]),
        Monitor::new(MonitorKey::new("right", [800, 600]), [1000, 0], [800, 600], 1.0).with_work_px([1000, 0], [800, 600]),
    ]);
    let shell = ShellInfo::default()
        .os(Os::Windows)
        .caps(Caps::native(Os::Windows))
        .window(WindowInfo::new(WindowKind::Main).chrome(WindowChrome::Integrated));
    let windows = Windows::with(InstallSpec::new(shell, system));
    windows.root_env(RootEnv::new().scale(Scale::new(before)));
    windows.root_info(ViewportInfo {
        inner_rect: Some(work / before),
        outer_rect: Some(work.expand(8.0) / before),
        native_pixels_per_point: Some(1.0),
        maximized: Some(true),
        ..ViewportInfo::default()
    });
    windows.frame(vec![], vec![], |_| {});
    windows.frame(vec![], vec![], |_| {});
    windows.root_env(RootEnv::new().scale(Scale::new(zoom)));
    let out = windows.frame(vec![], vec![], |ui| {
        Palette::full_window_with("Workspace", spec.clone()).show(ui, |_, _| {});
    });
    let (_, builder) = builder_titled(&out, "Workspace");
    let corner = builder.position.expect("the window opens at a place") * zoom;
    (work, corner, builder.inner_size.expect("the window opens at a size") * zoom)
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
    let windows = Windows::with(InstallSpec::new(linux_on(Backend::X11), system));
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

/// A dialog saved wholly on a scale-1 monitor reopens centered over its owner on a scale-2 monitor. Saved at pixel 1500
/// it ended 120 pixels before the second monitor. Its 300 points take 600 pixels there, and still do not count as an
/// overlap with it.
#[trial]
fn a_saved_dialog_on_a_monitor_with_a_different_scale_reopens_over_its_owner() {
    for left in [800, 1500] {
        let (dialog, owner) = saved_dialog_from_a_scale_1_monitor(left, 300.0);
        assert_eq!(dialog.center(), owner.center(), "saved at pixel {left}");
    }
}

/// A dialog saved partly on its owner's monitor moves onto it from its saved place, also when a smaller largest size no
/// longer reaches that monitor. The 500-pixel dialog saved at pixel 1500 reached 80 pixels into the monitor at 1920,
/// which begins at point 960 at its scale 2.
#[trial]
fn a_dialog_saved_across_two_monitors_moves_onto_its_owners_at_a_smaller_limit() {
    let (dialog, _) = saved_dialog_from_a_scale_1_monitor(1500, 500.0);
    assert_eq!((dialog.min, dialog.width()), (Pos2::new(960.0, 50.0), 300.0));
}

/// Where a dialog at most 300 points wide, saved `left` pixels into a scale-1 monitor at `width` by 200, opens from an
/// owner on the scale-2 monitor beside it, and the owner's rect, both in points at scale 2.
fn saved_dialog_from_a_scale_1_monitor(left: i32, width: f32) -> (Rect, Rect) {
    use craft_behavior::{Monitor, MonitorKey};
    use craft_ui::contract::SaveKey;
    use craft_ui::contract::overlay::OverlayFit;

    const KEY: &str = "craft_ui_tests.dialog";
    let system = Arc::new(FakeSystem::new());
    let first = Monitor::new(MonitorKey::new("first", [1920, 1080]), [0, 0], [1920, 1080], 1.0);
    let second = Monitor::new(MonitorKey::new("second", [1920, 1080]), [1920, 0], [1920, 1080], 2.0);
    let mut saved = Placement::new([width, 200.0], 1.0);
    saved.position_px = Some([left, 100]);
    saved.monitor = Some(first.key.clone());
    let store = Arc::new(Mutex::new(Store::in_memory()));
    store.lock().unwrap().set(KEY, &saved);
    system.set_monitors(vec![first, second]);
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Linux).backend(Backend::X11), system).placement(store));
    let owner = Rect::from_min_size(Pos2::new(1050.0, 100.0), Vec2::new(500.0, 300.0));
    windows.root_info(ViewportInfo {
        inner_rect: Some(owner),
        outer_rect: Some(owner),
        native_pixels_per_point: Some(2.0),
        ..ViewportInfo::default()
    });
    windows.frame(vec![], vec![], |_| {});
    let out = windows.frame(vec![], vec![], |ui| {
        let limits = craft_ui::contract::overlay::SizeLimits::at_most(Vec2::new(300.0, 1000.0));
        let mount = Mount::viewport_with(Overlay::floating().fit(OverlayFit::Resizable).size_limits(limits), WindowSpec::dialog());
        let props = ContainerProps::new().mount(mount).save(SaveKey::new(KEY));
        Palette { common: Common::new(), props }.label("dialog").id_salt("dialog").show(ui, |_, _| {});
    });
    let (_, builder) = builder_titled(&out, "dialog");
    let corner = builder.position.expect("the dialog opens at a position");
    let size = builder.inner_size.expect("the dialog opens with a size");
    (Rect::from_min_size(corner, size), owner)
}

/// A dialog opened over an owner that reaches the monitor's taskbar is placed within the monitor's work area, with its
/// native frame. The scale-1 monitor is 1080 pixels tall with an 80-pixel taskbar at its bottom; the 80-point dialog
/// centered on the owner would end at 1030 points, below the work area's 1000. The frame counts as the owner's own: no
/// frame, then one 30 points tall. A dialog that draws its own frame has none around it.
#[trial]
fn a_dialog_opened_over_its_owner_stays_above_the_taskbar() {
    use WindowChrome::{Integrated, Native};
    let corner = |title, dialog| dialog_above_the_taskbar((Native, title), dialog, 1.0);
    assert_eq!(corner(0.0, Native), Pos2::new(910.0, 920.0), "the dialog keeps its middle across");
    assert_eq!(corner(30.0, Native), Pos2::new(910.0, 890.0), "the owner's title bar counts for the dialog");
    assert_eq!(corner(30.0, Integrated), Pos2::new(910.0, 920.0), "no title bar counts for a dialog without one");
}

/// An owner that draws its frame itself has no native one to measure. A dialog with a native frame leaves room for one
/// all the same, as many pixels at interface zoom 2 as at zoom 1.
#[trial]
fn a_native_dialog_of_an_owner_with_its_own_frame_leaves_room_for_a_title_bar() {
    use WindowChrome::{Integrated, Native};
    let room = |zoom: f32| {
        let corner = |dialog| dialog_above_the_taskbar((Integrated, 0.0), dialog, zoom);
        (corner(Integrated).y - corner(Native).y) * zoom
    };
    let title = room(1.0);
    assert!((20.0..60.0).contains(&title), "the height of a title bar: {title}");
    assert!((room(2.0) - title).abs() < 0.01, "the zoom does not scale the title bar");
}

/// The corner a 100 by 80 dialog drawn as `dialog` opens at, at interface zoom `zoom`, on a scale-1 monitor whose work
/// area ends at pixel 1000. Its owner covers the monitor from pixel 900 down, drawn as `chrome` with a title bar
/// `title` pixels tall above that.
fn dialog_above_the_taskbar((chrome, title): (WindowChrome, f32), dialog: WindowChrome, zoom: f32) -> Pos2 {
    use craft_behavior::{Monitor, MonitorKey};
    use craft_ui::runtime::env::{RootEnv, Scale};
    let system = Arc::new(FakeSystem::new());
    let monitor = Monitor::new(MonitorKey::new("only", [1920, 1080]), [0, 0], [1920, 1080], 1.0).with_work_px([0, 0], [1920, 1000]);
    system.set_monitors(vec![monitor]);
    let shell = linux_on(Backend::X11).window(WindowInfo::new(WindowKind::Main).chrome(chrome));
    let windows = Windows::with(InstallSpec::new(shell, system));
    windows.root_env(RootEnv::new().scale(Scale::new(zoom)));
    let owner = Rect::from_min_max(Pos2::new(0.0, 900.0), Pos2::new(1920.0, 1080.0));
    let outer = Rect::from_min_max(Pos2::new(0.0, 900.0 - title), owner.max);
    windows.root_info(ViewportInfo {
        inner_rect: Some(owner / zoom),
        outer_rect: Some(outer / zoom),
        native_pixels_per_point: Some(1.0),
        ..ViewportInfo::default()
    });
    let show = std::cell::Cell::new(false);
    let frame = || {
        windows.frame(vec![], vec![], |ui| {
            if show.get() {
                let mount = Mount::viewport_with(
                    Overlay::floating().fit(craft_ui::contract::overlay::OverlayFit::Resizable).size(Vec2::new(100.0, 80.0)),
                    WindowSpec::dialog().chrome(dialog),
                );
                Palette { common: Common::new(), props: ContainerProps::new().mount(mount) }.label("dialog").id_salt("dialog").show(ui, |_, _| {});
            }
        })
    };
    frame();
    frame();
    show.set(true);
    let out = frame();
    let (_, builder) = builder_titled(&out, "dialog");
    builder.position.expect("the dialog was placed")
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
    let windows = Windows::with(InstallSpec::new(linux_on(Backend::X11), system));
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
/// point, and the palette's window is not listed. On Windows only a modal that fills the main window hides the palette;
/// under a dialog it stays shown, and stays the window under the point.
#[trial]
fn a_hidden_or_minimized_window_is_under_no_point() {
    for os in [Os::Windows, Os::Linux, Os::Mac] {
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())));
        let main = Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 800.0));
        let placed = Rect::from_min_size(Pos2::new(200.0, 100.0), Vec2::new(300.0, 200.0));
        windows.root_info(ViewportInfo { inner_rect: Some(main), outer_rect: Some(main), ..ViewportInfo::default() });
        let frame = |modal: Option<&Overlay>| {
            windows.frame(vec![], vec![], |ui| {
                Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| {
                    ui.allocate_exact_size(placed.size(), egui::Sense::hover());
                });
                if let Some(overlay) = modal {
                    let props = ContainerProps::new().mount(Mount::Layer(overlay.clone()));
                    Modal { common: Common::new(), props }.id_salt("modal").show(ui, |_, _| {});
                }
            })
        };
        let (id, _) = builder_titled(&frame(None), "tool");
        windows.child_info(ViewportInfo { inner_rect: Some(placed), outer_rect: Some(placed), ..ViewportInfo::default() });
        let host = WindowHost::of(&windows.ctx);
        let under = |modal: Option<&Overlay>| {
            for _ in 0..3 {
                frame(modal);
            }
            let point = windows.facts(id).outer_rect.map_or(placed.center(), |rect| rect.center());
            (host.viewport_at(point), host.viewports_at(point).contains(&id))
        };
        let (shown, hidden) = ((Some(id), true), (Some(ViewportId::ROOT), false));
        assert_eq!(under(None), shown, "{os:?}: the shown palette is under its own center");
        let facts = windows.facts(id);
        assert!(
            facts.outer_rect.is_some_and(|rect| rect.width() > 0.0 && rect.height() > 0.0 && main.contains_rect(rect)),
            "{os:?}: the palette lies over the main window: {facts:?}"
        );
        let under_dialog = if os == Os::Windows { shown } else { hidden };
        assert_eq!(under(Some(&Overlay::modal())), under_dialog, "{os:?}: a dialog of the main window hides the palette except on Windows");
        assert_eq!(under(None), shown, "{os:?}: the dialog closed: the palette is under the point");
        let filling = Overlay::full_window(FocusPolicy::DIALOG);
        assert_eq!(under(Some(&filling)), hidden, "{os:?}: the palette hidden under the modal: the main window is under the point");
        assert_eq!(under(None), shown, "{os:?}: the modal closed: the palette is under the point again");
        windows.child_info(ViewportInfo { minimized: Some(true), ..windows.facts(id) });
        assert_eq!(under(None), hidden, "{os:?}: the palette minimized: the main window is under the point");
    }
}

/// A window that passes the pointer to the windows behind it (a tooltip's) is under no point: the main window's points
/// behind it are not covered. The same window that takes the pointer covers them.
#[trial]
fn a_window_that_passes_the_pointer_covers_nothing() {
    for passes_pointer in [true, false] {
        let windows = Windows::new();
        let main = Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 800.0));
        let placed = Rect::from_min_size(Pos2::new(200.0, 100.0), Vec2::new(300.0, 200.0));
        windows.root_info(ViewportInfo { inner_rect: Some(main), outer_rect: Some(main), ..ViewportInfo::default() });
        let frame = || {
            windows.frame(vec![], vec![], |ui| {
                Palette::new("tool", Some(WindowSpec::tool().passes_pointer(passes_pointer))).show(ui, |ui, _| {
                    ui.allocate_exact_size(placed.size(), egui::Sense::hover());
                });
            })
        };
        let (id, _) = builder_titled(&frame(), "tool");
        windows.child_info(ViewportInfo { inner_rect: Some(placed), outer_rect: Some(placed), ..ViewportInfo::default() });
        for _ in 0..3 {
            frame();
        }
        let shown = windows.facts(id).outer_rect.expect("the palette's window has a place");
        let host = WindowHost::of(&windows.ctx);
        assert_eq!(host.viewports_at(shown.center()).contains(&id), !passes_pointer, "listed (passes the pointer: {passes_pointer})");
        assert_eq!(host.covered_at(ViewportId::ROOT, shown.center()), !passes_pointer, "covered (passes the pointer: {passes_pointer})");
    }
}

/// A window the app opens with egui itself stands as its builder says: one that stays on top, or on Windows one the main
/// window owns, lies over the focused main window. A hidden one, one that passes the pointer and one whose owner Windows
/// minimized are not listed. Raising a window that stays on top leaves it there, until its builder names another level.
#[trial]
fn a_window_opened_with_egui_lies_where_its_builder_puts_it() {
    let other = ViewportId::from_hash_of("other");
    let top = || ViewportBuilder::default().with_window_level(egui::WindowLevel::AlwaysOnTop);
    let windows_on = |os: Os| {
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())));
        let at = |rect: Rect, focused: bool| ViewportInfo {
            inner_rect: Some(rect),
            outer_rect: Some(rect),
            focused: Some(focused),
            ..ViewportInfo::default()
        };
        windows.root_info(at(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0)), true));
        windows.child_info(at(Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(200.0, 150.0)), false));
        windows
    };
    let frame = |windows: &Windows, builder: &ViewportBuilder| {
        windows.frame(vec![], vec![], |ui| {
            ui.ctx().show_viewport_immediate(other, builder.clone(), |_, _| {});
        })
    };
    let under = |windows: &Windows, builder: &ViewportBuilder| {
        after_frames(3, || frame(windows, builder));
        WindowHost::of(&windows.ctx).viewports_under(ViewportId::ROOT, Pos2::new(150.0, 150.0))
    };
    let owned = ViewportBuilder::default().with_owner(ViewportId::ROOT);
    let passes = top().with_mouse_passthrough(true);
    for (case, os, builder, expected) in [
        ("an ordinary window", Os::Linux, ViewportBuilder::default(), vec![ViewportId::ROOT, other]),
        ("a window that stays on top", Os::Linux, top(), vec![other, ViewportId::ROOT]),
        ("a window that passes the pointer", Os::Linux, passes, vec![ViewportId::ROOT]),
        ("a hidden window", Os::Linux, top().with_visible(false), vec![ViewportId::ROOT]),
        ("an owned window on Windows", Os::Windows, owned.clone(), vec![other, ViewportId::ROOT]),
        ("an owned window on Linux", Os::Linux, owned.clone(), vec![ViewportId::ROOT, other]),
    ] {
        assert_eq!(under(&windows_on(os), &builder), expected, "{case}");
    }
    let main = Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0)));
    for (os, listed) in [(Os::Windows, vec![]), (Os::Linux, vec![other])] {
        let windows = windows_on(os);
        windows.root_info(ViewportInfo { inner_rect: main, outer_rect: main, minimized: Some(true), ..ViewportInfo::default() });
        assert_eq!(under(&windows, &owned), listed, "the owner is minimized on {os:?}");
    }

    let windows = windows_on(Os::Linux);
    under(&windows, &top());
    assert!(WindowHost::of(&windows.ctx).act(other, WindowAction::Raise), "the window is raised");
    let sent = frame(&windows, &top()).commands.into_iter().filter_map(|(id, command)| match command {
        ViewportCommand::WindowLevel(level) if id == other => Some(level),
        _ => None,
    });
    // A window system ignores the level a window has, so the window leaves it first.
    let levels: Vec<_> = sent.collect();
    assert_eq!(levels, [egui::WindowLevel::Normal, egui::WindowLevel::AlwaysOnTop], "the raised window comes back to its level");
    assert_eq!(under(&windows, &top()), [other, ViewportId::ROOT], "after the raise");
    let ordinary = ViewportBuilder::default().with_window_level(egui::WindowLevel::Normal);
    assert_eq!(under(&windows, &ordinary), [ViewportId::ROOT, other], "once its builder makes it ordinary");
}

/// An egui command the app sends to a window it opened itself counts over the window's builder, which egui does not
/// change with it, until the builder names another value or the backend replaces the window. Made ordinary, the window
/// lies in front of the focused main window on Windows and behind it on Linux.
#[trial]
fn a_command_to_a_window_opened_with_egui_counts_over_its_builder() {
    let other = ViewportId::from_hash_of("other");
    for (os, ordinary) in [(Os::Windows, vec![other, ViewportId::ROOT]), (Os::Linux, vec![ViewportId::ROOT, other])] {
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())));
        let at = |rect: Rect, focused: bool| ViewportInfo {
            inner_rect: Some(rect),
            outer_rect: Some(rect),
            focused: Some(focused),
            ..ViewportInfo::default()
        };
        windows.root_info(at(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0)), true));
        windows.child_info(at(Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(200.0, 150.0)), false));
        let top = ViewportBuilder::default().with_window_level(egui::WindowLevel::AlwaysOnTop);
        let hidden = top.with_visible(false).with_mouse_passthrough(false);
        let frame = |builder: &ViewportBuilder, command: Option<ViewportCommand>| {
            windows.frame(vec![], vec![], |ui| {
                ui.ctx().show_viewport_immediate(other, builder.clone(), |_, _| {});
                if let Some(command) = command.clone() {
                    ui.ctx().send_viewport_cmd_to(other, command);
                }
            })
        };
        let under = |builder: &ViewportBuilder, command: Option<ViewportCommand>| {
            frame(builder, command);
            after_frames(2, || frame(builder, None));
            WindowHost::of(&windows.ctx).viewports_under(ViewportId::ROOT, Pos2::new(150.0, 150.0))
        };
        assert_eq!(under(&hidden, None), [ViewportId::ROOT], "the builder hides the window on {os:?}");
        for (command, expected, case) in [
            (ViewportCommand::Visible(true), vec![other, ViewportId::ROOT], "shown by a command"),
            (ViewportCommand::MousePassthrough(true), vec![ViewportId::ROOT], "made to pass the pointer by a command"),
            (ViewportCommand::MousePassthrough(false), vec![other, ViewportId::ROOT], "made to take the pointer by a command"),
            (ViewportCommand::WindowLevel(egui::WindowLevel::Normal), ordinary.clone(), "made ordinary by a command"),
            (ViewportCommand::Visible(false), vec![ViewportId::ROOT], "hidden by a command"),
        ] {
            assert_eq!(under(&hidden, Some(command)), expected, "{case} on {os:?}");
        }
        let shown = hidden.with_visible(true);
        assert_eq!(under(&shown, None), ordinary, "shown by its builder, at the level the command gave it on {os:?}");
        let replaced = shown.with_taskbar(false);
        assert_eq!(under(&replaced, None), [other, ViewportId::ROOT], "replaced by a window at the builder's level on {os:?}");
    }
}

/// A window hidden by a command and shown again by one that no pass put out, as eframe takes the commands of a hidden
/// main window, is listed from the time it reports the focus, also once it loses it.
#[trial]
fn a_hidden_window_that_reports_the_focus_is_shown() {
    let windows = Windows::new();
    let (other, another) = (ViewportId::from_hash_of("other"), ViewportId::from_hash_of("another"));
    let info = |size: f32| {
        let rect = Some(Rect::from_min_size(Pos2::ZERO, Vec2::splat(size)));
        ViewportInfo { inner_rect: rect, outer_rect: rect, focused: Some(false), ..ViewportInfo::default() }
    };
    windows.root_info(info(600.0));
    windows.child_info(info(300.0));
    let listed = |hide: bool| {
        let hide = Cell::new(hide);
        after_frames(3, || {
            windows.frame(vec![], vec![], |ui| {
                for window in [other, another] {
                    ui.ctx().show_viewport_immediate(window, ViewportBuilder::default(), |_, _| {});
                }
                if hide.take() {
                    ui.ctx().send_viewport_cmd_to(other, ViewportCommand::Visible(false));
                }
            })
        });
        WindowHost::of(&windows.ctx).viewports_under(ViewportId::ROOT, Pos2::new(100.0, 100.0)).contains(&other)
    };
    assert!(!listed(true), "hidden by the command");
    windows.focus(other);
    assert!(listed(false), "with the focus");
    windows.focus(another);
    assert!(listed(false), "after another window took the focus");
}

/// A window raised without the focus lies in front of the others at its level, the focused one included, until a window
/// takes the focus, the focused one is pressed or moves, or another window is raised.
#[trial]
fn a_raised_window_lies_in_front_until_the_focus_moves() {
    let shell = ShellInfo::default().os(Os::Linux).caps(Caps::native(Os::Linux));
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
    let (first, second) = (ViewportId::from_hash_of("first"), ViewportId::from_hash_of("second"));
    let info = |size: f32, focused: bool| {
        let rect = Some(Rect::from_min_size(Pos2::ZERO, Vec2::splat(size)));
        ViewportInfo { inner_rect: rect, outer_rect: rect, focused: Some(focused), ..ViewportInfo::default() }
    };
    windows.root_info(info(600.0, false));
    windows.child_info(info(300.0, false));
    let top = ViewportBuilder::default().with_window_level(egui::WindowLevel::AlwaysOnTop);
    let under = || {
        after_frames(3, || {
            windows.frame(vec![], vec![], |ui| {
                for window in [first, second] {
                    ui.ctx().show_viewport_immediate(window, top.clone(), |_, _| {});
                }
            })
        });
        WindowHost::of(&windows.ctx).viewports_under(ViewportId::ROOT, Pos2::new(100.0, 100.0))
    };
    let raise = |window: ViewportId| assert!(WindowHost::of(&windows.ctx).act(window, WindowAction::Raise), "the window is raised");
    under();
    // The windows are of one size and none had the focus: only the raise tells their order.
    for (raised, behind) in [(first, second), (second, first)] {
        raise(raised);
        assert_eq!(under(), [raised, behind, ViewportId::ROOT], "without the focus in either window");
    }
    windows.focus(first);
    assert_eq!(under(), [first, second, ViewportId::ROOT], "after the first window took the focus");
    raise(second);
    assert_eq!(under(), [second, first, ViewportId::ROOT], "the second window raised over the focused first one");
    windows.send(first, vec![press(Pos2::new(20.0, 20.0)), release(Pos2::new(20.0, 20.0))]);
    assert_eq!(under(), [first, second, ViewportId::ROOT], "after a press in the focused first window");
    raise(second);
    assert_eq!(under(), [second, first, ViewportId::ROOT], "the second window raised again");
    let moved_to = Some(Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::splat(300.0)));
    windows.child_info(ViewportInfo { inner_rect: moved_to, outer_rect: moved_to, ..info(300.0, false) });
    assert_eq!(under(), [first, second, ViewportId::ROOT], "after the focused first window moved");
}

/// The facts of an unfocused window that covers a square of the desktop, `size` wide, with its corner at (`at`, `at`).
fn square(at: f32, size: f32) -> ViewportInfo {
    let rect = Some(Rect::from_min_size(Pos2::new(at, at), Vec2::splat(size)));
    ViewportInfo { inner_rect: rect, outer_rect: rect, focused: Some(false), ..ViewportInfo::default() }
}

/// The windows under a point of the main window, the topmost first, after a few frames that open `opened` with egui. The
/// app sends `command` in the first one.
fn opened_under(windows: &Windows, opened: &[(ViewportId, ViewportBuilder)], command: Option<(ViewportId, ViewportCommand)>) -> Vec<ViewportId> {
    let command = Cell::new(command);
    after_frames(3, || {
        windows.frame(vec![], vec![], |ui| {
            for (window, builder) in opened {
                ui.ctx().show_viewport_immediate(*window, builder.clone(), |_, _| {});
            }
            if let Some((window, command)) = command.take() {
                ui.ctx().send_viewport_cmd_to(window, command);
            }
        })
    });
    WindowHost::of(&windows.ctx).viewports_under(ViewportId::ROOT, Pos2::new(100.0, 100.0))
}

/// A window that stops staying on top comes in front of the focused window on Windows and macOS, until a press in the
/// focused one, whether a command, its builder or `SetLevel` changes its level. On Linux it lies behind it.
#[trial]
fn a_window_that_stops_staying_on_top_lies_in_front_of_the_focused_one() {
    enum By {
        Command,
        Builder,
        SetLevel,
    }
    let (first, second) = (ViewportId::from_hash_of("first"), ViewportId::from_hash_of("second"));
    let top = || ViewportBuilder::default().with_window_level(egui::WindowLevel::AlwaysOnTop);
    let ordinary = || ViewportBuilder::default().with_window_level(egui::WindowLevel::Normal);
    for (os, comes) in [(Os::Windows, true), (Os::Mac, true), (Os::Linux, false)] {
        for (by, name) in [(By::Command, "a command"), (By::Builder, "its builder"), (By::SetLevel, "SetLevel")] {
            let windows = windows_on(os);
            windows.root_info(square(0.0, 600.0));
            windows.child_info(square(0.0, 300.0));
            let mut opened = [(first, ViewportBuilder::default()), (second, top())];
            opened_under(&windows, &opened, None);
            windows.focus(first);
            assert_eq!(opened_under(&windows, &opened, None), [second, first, ViewportId::ROOT], "the second window stays on top on {os:?}");
            let mut command = None;
            match by {
                By::Command => command = Some((second, ViewportCommand::WindowLevel(egui::WindowLevel::Normal))),
                By::Builder => opened[1].1 = ordinary(),
                By::SetLevel => {
                    let set = WindowHost::of(&windows.ctx).act(second, WindowAction::SetLevel(WindowLevel::Normal));
                    assert!(set, "the level is set on {os:?}");
                }
            }
            let expected = if comes { [second, first, ViewportId::ROOT] } else { [first, second, ViewportId::ROOT] };
            assert_eq!(opened_under(&windows, &opened, command), expected, "made ordinary by {name} on {os:?}");
            windows.send(first, vec![press(Pos2::new(20.0, 20.0)), release(Pos2::new(20.0, 20.0))]);
            assert_eq!(opened_under(&windows, &opened, None), [first, second, ViewportId::ROOT], "after a press in the focused window on {os:?}");
        }
    }
}

/// A window whose builder puts it on top in the frame that `SetLevel` makes it ordinary takes the builder's level first, so
/// it comes in front of the focused one as it leaves that level.
#[trial]
fn a_level_set_as_the_builder_changes_it_counts_from_the_builders_level() {
    let (first, second) = (ViewportId::from_hash_of("first"), ViewportId::from_hash_of("second"));
    for os in [Os::Windows, Os::Mac] {
        let windows = windows_on(os);
        windows.root_info(square(0.0, 600.0));
        windows.child_info(square(0.0, 300.0));
        let mut opened = [(first, ViewportBuilder::default()), (second, ViewportBuilder::default())];
        opened_under(&windows, &opened, None);
        windows.focus(first);
        assert_eq!(opened_under(&windows, &opened, None), [first, second, ViewportId::ROOT], "both ordinary on {os:?}");
        opened[1].1 = ViewportBuilder::default().with_window_level(egui::WindowLevel::AlwaysOnTop);
        assert!(WindowHost::of(&windows.ctx).act(second, WindowAction::SetLevel(WindowLevel::Normal)), "the level is set on {os:?}");
        assert_eq!(opened_under(&windows, &opened, None), [second, first, ViewportId::ROOT], "through the topmost level on {os:?}");
    }
}

/// Two windows that stop staying on top in one output come in front in the order the output lists them in, also where the
/// builder of the later one makes it ordinary together with `SetLevel`.
#[trial]
fn a_level_that_the_builder_and_set_level_change_keeps_the_outputs_order() {
    let mut ids = ["one", "other"].map(ViewportId::from_hash_of);
    ids.sort();
    let [first, last] = ids;
    let at = |level| ViewportBuilder::default().with_window_level(level);
    for os in [Os::Windows, Os::Mac] {
        let windows = windows_on(os);
        windows.root_info(square(0.0, 600.0));
        windows.child_info(square(0.0, 300.0));
        let shown = |builder: ViewportBuilder| {
            windows.frame(vec![], vec![], |ui| {
                ui.ctx().show_viewport_deferred(first, at(egui::WindowLevel::AlwaysOnTop), |_, _| {});
                ui.ctx().show_viewport_deferred(last, builder.clone(), |_, _| {});
            });
            WindowHost::of(&windows.ctx).viewports_under(ViewportId::ROOT, Pos2::new(100.0, 100.0))
        };
        // The windows report their places in passes of their own, which only windows shown inside the main one's run here.
        opened_under(&windows, &[first, last].map(|window| (window, at(egui::WindowLevel::AlwaysOnTop))), None);
        shown(at(egui::WindowLevel::AlwaysOnTop));
        for window in [last, first] {
            assert!(WindowHost::of(&windows.ctx).act(window, WindowAction::SetLevel(WindowLevel::Normal)), "the level is set on {os:?}");
        }
        assert_eq!(shown(at(egui::WindowLevel::Normal)), [last, first, ViewportId::ROOT], "the later one in front on {os:?}");
    }
}

/// A command sent to a deferred window in the frame that replaces its owner on Windows reaches the window that goes, so
/// its replacement has the level and the pointer passthrough its builder names. The commands of the next frame, and those
/// of a window shown inside its owner's pass, which is replaced before them, reach the new window.
#[trial]
fn a_command_sent_as_the_owner_is_replaced_reaches_the_old_deferred_window() {
    let (owner, owned) = (ViewportId::from_hash_of("owner"), ViewportId::from_hash_of("owned"));
    for command in [ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop), ViewportCommand::MousePassthrough(true)] {
        for (deferred, kept) in [(true, false), (false, true)] {
            let windows = windows_on(Os::Windows);
            windows.root_info(ViewportInfo { focused: Some(true), ..square(0.0, 600.0) });
            windows.child_info(square(0.0, 300.0));
            let ordinary = |taskbar: bool, command: Option<ViewportCommand>| {
                windows.frame(vec![], vec![], |ui| {
                    ui.ctx().show_viewport_immediate(owner, ViewportBuilder::default().with_taskbar(taskbar), |_, _| {});
                    let builder = ViewportBuilder::default().with_owner(owner);
                    if deferred {
                        ui.ctx().show_viewport_deferred(owned, builder, |_, _| {});
                    } else {
                        ui.ctx().show_viewport_immediate(owned, builder, |_, _| {});
                    }
                    if let Some(command) = command.clone() {
                        ui.ctx().send_viewport_cmd_to(owned, command);
                    }
                });
                let under = WindowHost::of(&windows.ctx).viewports_under(ViewportId::ROOT, Pos2::new(100.0, 100.0));
                under.first() == Some(&ViewportId::ROOT) && under.contains(&owned)
            };
            // The windows report their places in passes of their own, which only windows shown inside the main one's run here.
            let opened = [(owner, ViewportBuilder::default().with_taskbar(true)), (owned, ViewportBuilder::default().with_owner(owner))];
            opened_under(&windows, &opened, None);
            assert!(ordinary(true, None), "an ordinary window, deferred: {deferred}");
            ordinary(false, Some(command.clone()));
            assert_eq!(ordinary(false, None), !kept, "{command:?} as the owner is replaced, deferred: {deferred}");
            ordinary(false, Some(command.clone()));
            assert!(!ordinary(false, None), "{command:?} in a later frame, deferred: {deferred}");
        }
    }
}

/// On Windows a focused window sent to the bottom and back to the ordinary level lies behind the others until it is
/// pressed or takes the focus again. On macOS it comes back in front of them.
#[trial]
fn a_focused_window_sent_to_the_bottom_and_back_lies_behind_on_windows() {
    let (first, second) = (ViewportId::from_hash_of("first"), ViewportId::from_hash_of("second"));
    let opened = [(first, ViewportBuilder::default()), (second, ViewportBuilder::default())];
    let (in_front, behind) = ([first, second, ViewportId::ROOT], [second, ViewportId::ROOT, first]);
    for (os, back) in [(Os::Windows, behind), (Os::Mac, in_front)] {
        let windows = windows_on(os);
        windows.root_info(square(0.0, 600.0));
        windows.child_info(square(0.0, 300.0));
        opened_under(&windows, &opened, None);
        windows.focus(first);
        assert_eq!(opened_under(&windows, &opened, None), in_front, "with the focus on {os:?}");
        let there_and_back = || {
            let level = |level| Some((first, ViewportCommand::WindowLevel(level)));
            assert_eq!(opened_under(&windows, &opened, level(egui::WindowLevel::AlwaysOnBottom)), behind, "at the bottom on {os:?}");
            assert_eq!(opened_under(&windows, &opened, level(egui::WindowLevel::Normal)), back, "back at the ordinary level on {os:?}");
        };
        there_and_back();
        windows.send(first, vec![press(Pos2::new(20.0, 20.0)), release(Pos2::new(20.0, 20.0))]);
        assert_eq!(opened_under(&windows, &opened, None), in_front, "after a press in it on {os:?}");
        there_and_back();
        windows.focus(second);
        opened_under(&windows, &opened, None);
        windows.focus(first);
        assert_eq!(opened_under(&windows, &opened, None), in_front, "after it took the focus again on {os:?}");
    }
}

/// The commands an app sends from its logic while no pass runs, as eframe runs it while every window is hidden, count like
/// those a pass puts out: they show a window, put it on top and let the pointer through.
#[trial]
fn a_command_sent_from_the_apps_logic_without_a_pass_counts() {
    let windows = Windows::new();
    let other = ViewportId::from_hash_of("other");
    let opened = [(other, ViewportBuilder::default().with_visible(false))];
    let main = ViewportInfo { focused: Some(true), ..square(0.0, 600.0) };
    windows.root_info(main.clone());
    windows.child_info(square(0.0, 300.0));
    assert_eq!(opened_under(&windows, &opened, None), [ViewportId::ROOT], "its builder hides the other window");
    let from_logic = |commands: &[ViewportCommand]| {
        let viewports = [(ViewportId::ROOT, main.clone()), (other, windows.facts(other))].into_iter().collect();
        let output = windows.ctx.run_logic(&egui::RawInput { viewports, ..egui::RawInput::default() }, |ctx| {
            for command in commands {
                ctx.send_viewport_cmd_to(other, command.clone());
            }
            craft_ui::runtime::windows::logic(ctx);
        });
        assert_eq!(output.viewport_commands.get(&other).map(Vec::as_slice), Some(commands), "the commands reach the window");
        WindowHost::of(&windows.ctx).viewports_under(ViewportId::ROOT, Pos2::new(100.0, 100.0))
    };
    let shown = from_logic(&[ViewportCommand::Visible(true), ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop)]);
    assert_eq!(shown, [other, ViewportId::ROOT], "shown on top");
    assert_eq!(opened_under(&windows, &opened, None), [other, ViewportId::ROOT], "in the frames after it");
    assert_eq!(from_logic(&[ViewportCommand::MousePassthrough(true)]), [ViewportId::ROOT], "made to pass the pointer");
}

/// Windows replaces a window opened with egui when the window that owns it is replaced: the new one has the level and the
/// pointer passthrough its builder names, not those a command gave the one before. On Linux the window stays.
#[trial]
fn a_window_replaced_with_its_owner_loses_what_commands_gave_it_on_windows() {
    let (owner, owned) = (ViewportId::from_hash_of("owner"), ViewportId::from_hash_of("owned"));
    let top = ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop);
    for os in [Os::Windows, Os::Linux] {
        for command in [top.clone(), ViewportCommand::MousePassthrough(true)] {
            let windows = windows_on(os);
            windows.root_info(ViewportInfo { focused: Some(true), ..square(0.0, 600.0) });
            windows.child_info(square(0.0, 300.0));
            let mut opened = [(owner, ViewportBuilder::default()), (owned, ViewportBuilder::default().with_owner(owner))];
            let ordinary = |under: &[ViewportId]| under.first() == Some(&ViewportId::ROOT) && under.contains(&owned);
            assert!(ordinary(&opened_under(&windows, &opened, None)), "an ordinary window on {os:?}");
            assert!(!ordinary(&opened_under(&windows, &opened, Some((owned, command.clone())))), "after {command:?} on {os:?}");
            opened[0].1 = ViewportBuilder::default().with_taskbar(false);
            let under = opened_under(&windows, &opened, None);
            assert_eq!(ordinary(&under), os == Os::Windows, "{command:?}, then its owner is replaced on {os:?}: {under:?}");
        }
    }
}

/// A focused window that the app moves or resizes, by a command or in its builder, does not come in front of a window
/// raised over it. One that the user resizes does.
#[trial]
fn a_focused_window_the_app_moves_stays_behind_a_raised_one() {
    let windows = windows_on(Os::Linux);
    let (first, second) = (ViewportId::from_hash_of("first"), ViewportId::from_hash_of("second"));
    windows.root_info(square(0.0, 600.0));
    windows.child_info(square(0.0, 300.0));
    let mut opened = [(first, ViewportBuilder::default()), (second, ViewportBuilder::default())];
    opened_under(&windows, &opened, None);
    windows.focus(first);
    opened_under(&windows, &opened, None);
    assert!(WindowHost::of(&windows.ctx).act(second, WindowAction::Raise), "the window is raised");
    let raised = [second, first, ViewportId::ROOT];
    assert_eq!(opened_under(&windows, &opened, None), raised, "after the raise");
    let place = |min: f32, size: f32| Some(Rect::from_min_size(Pos2::new(min, min), Vec2::splat(size)));
    let to = Some((first, ViewportCommand::OuterPosition(Pos2::new(40.0, 40.0))));
    assert_eq!(opened_under(&windows, &opened, to), raised, "moved by a command");
    assert_eq!(windows.facts(first).outer_rect, place(40.0, 300.0), "the command moved the window");
    let to = Some((first, ViewportCommand::InnerSize(Vec2::splat(250.0))));
    assert_eq!(opened_under(&windows, &opened, to), raised, "resized by a command");
    assert_eq!(windows.facts(first).outer_rect, place(40.0, 250.0), "the command resized the window");
    opened[0].1 = ViewportBuilder::default().with_position(Pos2::new(60.0, 60.0));
    assert_eq!(opened_under(&windows, &opened, None), raised, "moved by its builder");
    assert_eq!(windows.facts(first).outer_rect, place(60.0, 250.0), "the builder moved the window");
    // The window system resizes a window that is smaller than its new least size.
    let to = Some((first, ViewportCommand::MinInnerSize(Vec2::splat(280.0))));
    assert_eq!(opened_under(&windows, &opened, to), raised, "given a least size");
    windows.child_info(square(60.0, 280.0));
    assert_eq!(opened_under(&windows, &opened, None), raised, "resized to its least size");
    // A size and the one before it, sent together, leave the window as it is: no size stays on its way.
    let queue = |size: f32| windows.ctx.send_viewport_cmd_to(first, ViewportCommand::InnerSize(Vec2::splat(size)));
    queue(200.0);
    queue(280.0);
    assert_eq!(opened_under(&windows, &opened, None), raised, "resized there and back");
    windows.child_info(square(60.0, 200.0));
    assert_eq!(opened_under(&windows, &opened, None), [first, second, ViewportId::ROOT], "resized by the user");
}

/// A focused window that runs its passes apart from the main window's, and another window that is raised over it. Both
/// lie at the main window's corner, 300 points wide.
struct RaisedOver {
    windows: Windows,
    focused: ViewportId,
    raised: ViewportId,
    builder: ViewportBuilder,
    /// The app's root values of the passes from now on.
    root: RootEnv,
}

impl RaisedOver {
    fn new(builder: ViewportBuilder) -> Self {
        Self::on(Os::Linux, builder)
    }

    fn on(os: Os, builder: ViewportBuilder) -> Self {
        let (focused, raised) = (ViewportId::from_hash_of("focused"), ViewportId::from_hash_of("raised"));
        let over = Self { windows: windows_on(os), focused, raised, builder, root: RootEnv::new() };
        over.windows.root_info(square(0.0, 600.0));
        over.windows.child_info(square(0.0, 300.0));
        let opened = [(focused, over.builder.clone()), (raised, ViewportBuilder::default())];
        opened_under(&over.windows, &opened, None);
        over.windows.focus(focused);
        opened_under(&over.windows, &opened, None);
        over
    }

    /// Shows the interface at `zoom` from the next pass on.
    fn set_zoom(&mut self, zoom: f32) {
        self.root = RootEnv::new().scale(Scale::new(zoom));
        self.windows.root_env(self.root.clone());
    }

    /// A pass of the main window that sends the focused one `command`.
    fn main_pass(&self, command: Option<ViewportCommand>) {
        self.main_pass_of(command.as_slice());
    }

    /// A pass of the main window that sends the focused one `commands`, in order.
    fn main_pass_of(&self, commands: &[ViewportCommand]) {
        // The fake window system gives every child the place of a command to one. The raised window keeps its own.
        self.windows.child_info(square(0.0, 300.0));
        self.windows.frame(vec![], vec![], |ui| {
            ui.ctx().show_viewport_deferred(self.focused, self.builder.clone(), |_, _| {});
            ui.ctx().show_viewport_immediate(self.raised, ViewportBuilder::default(), |_, _| {});
            for command in commands {
                ui.ctx().send_viewport_cmd_to(self.focused, command.clone());
            }
        });
    }

    /// A pass of the focused window's own at `time` seconds, which finds it `size` wide with its corner at (`at`, `at`).
    fn own_pass(&self, time: f64, at: f32, size: f32) {
        self.own_pass_of(time, square(at, size));
    }

    /// A pass of the focused window's own at `time` seconds, which finds it as `own` says.
    fn own_pass_of(&self, time: f64, own: ViewportInfo) {
        use craft_ui::runtime::frame::{FrameInput, set_input};
        set_input(&self.windows.ctx, FrameInput::new(self.root.clone()));
        let own = ViewportInfo { focused: Some(true), ..own };
        let viewports = [(ViewportId::ROOT, square(0.0, 600.0)), (self.focused, own), (self.raised, square(0.0, 300.0))].into_iter().collect();
        let input = egui::RawInput { viewport_id: self.focused, viewports, time: Some(time), ..egui::RawInput::default() };
        self.windows.ctx.run_ui(input, |_| {}).textures_delta.clear();
    }

    /// Raises the other window over the focused one.
    fn raise(&self) {
        assert!(WindowHost::of(&self.windows.ctx).act(self.raised, WindowAction::Raise), "the window is raised");
        // The first of these passes puts the raise out, so the second is the first that a move could end it in.
        self.main_pass(None);
        self.main_pass(None);
        assert_eq!(self.front(), Some(self.raised), "after the raise");
    }

    fn front(&self) -> Option<ViewportId> {
        WindowHost::of(&self.windows.ctx).viewports_under(ViewportId::ROOT, Pos2::new(100.0, 100.0)).first().copied()
    }
}

/// A focused window that the app gives a size outside its limits stays behind a window raised over it, whether the window
/// system keeps it within the limits or gives it that size, and whether a command or its builder set them.
#[trial]
fn a_focused_window_sized_past_its_limits_by_the_app_stays_behind_a_raised_one() {
    let limited = ViewportBuilder::default().with_min_inner_size([280.0, 280.0]).with_max_inner_size([320.0, 320.0]);
    for (builder, commands, by) in [
        (limited, vec![], "its builder"),
        (
            ViewportBuilder::default(),
            vec![ViewportCommand::MinInnerSize(Vec2::splat(280.0)), ViewportCommand::MaxInnerSize(Vec2::splat(320.0))],
            "commands",
        ),
    ] {
        for (asked, limit) in [(250.0, 280.0), (400.0, 320.0)] {
            for got in [limit, asked] {
                let over = RaisedOver::new(builder.clone());
                over.main_pass(None);
                over.own_pass(1.0, 0.0, 300.0);
                for command in &commands {
                    over.main_pass(Some(command.clone()));
                }
                over.raise();
                over.main_pass(Some(ViewportCommand::InnerSize(Vec2::splat(asked))));
                over.own_pass(1.1, 0.0, got);
                assert_eq!(over.front(), Some(over.raised), "sent to {asked} and found at {got}, with limits set by {by}");
                over.own_pass(1.2, 0.0, 300.0);
                assert_eq!(over.front(), Some(over.focused), "then resized by the user, with limits set by {by}");
            }
        }
    }
    // Where the window system does not hold the limits, the window can come to one before it comes to a size past it.
    let over = RaisedOver::new(ViewportBuilder::default().with_max_inner_size([320.0, 320.0]));
    over.main_pass(None);
    over.own_pass(1.0, 0.0, 300.0);
    over.raise();
    for size in [320.0, 400.0] {
        over.main_pass(Some(ViewportCommand::InnerSize(Vec2::splat(size))));
    }
    for (time, size) in [(1.1, 320.0), (1.2, 400.0)] {
        over.own_pass(time, 0.0, size);
        assert_eq!(over.front(), Some(over.raised), "sent to its limit and past it, found at {size}");
    }
}

/// The backend keeps a window's size limits in pixels, so they stay as they are on the desktop when the window's scale
/// changes: a focused window that the app gives a size outside a limit from before the change stays behind a window raised
/// over it when it comes to that limit.
#[trial]
fn a_focused_window_held_to_a_limit_from_another_scale_stays_behind_a_raised_one() {
    let least = (ViewportBuilder::default().with_min_inner_size([280.0, 280.0]), ViewportCommand::MinInnerSize(Vec2::splat(280.0)), 120.0, 140.0);
    let greatest = (ViewportBuilder::default().with_max_inner_size([320.0, 320.0]), ViewportCommand::MaxInnerSize(Vec2::splat(320.0)), 200.0, 160.0);
    for (limited, limit, asked, held) in [least, greatest] {
        for (builder, command) in [(limited, None), (ViewportBuilder::default(), Some(limit.clone()))] {
            let case = format!("{limit:?}, set by a command: {}", command.is_some());
            let over = RaisedOver::new(builder);
            // At two pixels per point.
            let found = |time: f64, size: f32| over.own_pass_of(time, ViewportInfo { native_pixels_per_point: Some(2.0), ..square(0.0, size) });
            over.main_pass(None);
            over.own_pass(1.0, 0.0, 300.0);
            over.main_pass(command);
            found(1.1, 150.0);
            over.raise();
            over.main_pass(Some(ViewportCommand::InnerSize(Vec2::splat(asked))));
            found(1.2, held);
            assert_eq!(over.front(), Some(over.raised), "{case}: sent to {asked} and held to the limit");
            found(1.3, 150.0);
            assert_eq!(over.front(), Some(over.focused), "{case}: then resized by the user");
        }
    }
}

/// A size or a limit that the app sends a window right after a change of the interface zoom, before a pass of the window's
/// own, counts at the new zoom: a focused window that comes to it stays behind a window raised over it.
#[trial]
fn a_size_sent_right_after_a_zoom_change_leaves_a_raised_window_in_front() {
    let settled = || {
        let over = RaisedOver::new(ViewportBuilder::default());
        over.main_pass(None);
        over.own_pass(1.0, 0.0, 300.0);
        over.raise();
        over
    };
    let mut over = settled();
    over.set_zoom(2.0);
    over.main_pass(Some(ViewportCommand::InnerSize(Vec2::splat(200.0))));
    over.own_pass(1.1, 0.0, 150.0);
    over.own_pass(1.2, 0.0, 200.0);
    assert_eq!(over.front(), Some(over.raised), "at the sent size");
    over.own_pass(1.3, 0.0, 150.0);
    assert_eq!(over.front(), Some(over.focused), "then resized by the user");
    let mut over = settled();
    over.set_zoom(2.0);
    over.main_pass(Some(ViewportCommand::MaxInnerSize(Vec2::splat(160.0))));
    over.own_pass(1.1, 0.0, 150.0);
    over.main_pass(Some(ViewportCommand::InnerSize(Vec2::splat(200.0))));
    over.own_pass(1.2, 0.0, 160.0);
    assert_eq!(over.front(), Some(over.raised), "held to the sent limit");
    over.own_pass(1.3, 0.0, 150.0);
    assert_eq!(over.front(), Some(over.focused), "then resized by the user from the limit");
}

/// A window that is replaced in the frame its builder changes its size is held to the limit its builder names, not to one
/// a command gave the window before it: a focused window stays behind one raised over it when it comes to that limit.
#[trial]
fn a_focused_window_replaced_with_a_size_past_its_limit_stays_behind_a_raised_one() {
    let limited = ViewportBuilder::default().with_max_inner_size([320.0, 320.0]);
    let mut over = RaisedOver::new(limited.clone());
    over.main_pass(None);
    over.own_pass(1.0, 0.0, 300.0);
    over.main_pass(Some(ViewportCommand::MaxInnerSize(Vec2::splat(500.0))));
    over.raise();
    over.builder = limited.with_inner_size([400.0, 400.0]).with_taskbar(false);
    over.main_pass(None);
    over.own_pass(1.1, 0.0, 320.0);
    assert_eq!(over.front(), Some(over.raised), "replaced, and held to its builder's limit");
    over.own_pass(1.2, 0.0, 300.0);
    assert_eq!(over.front(), Some(over.focused), "then resized by the user");
}

/// A limit that is not finite on both axes takes the window's limit away and resizes nothing: a focused window comes in
/// front of one raised over it when the user gives it the size the finite axis names.
#[trial]
fn a_focused_window_given_a_limit_with_one_finite_axis_comes_in_front_when_the_user_resizes_it() {
    for (command, height) in [
        (ViewportCommand::MaxInnerSize(Vec2::new(f32::INFINITY, 250.0)), 250.0),
        (ViewportCommand::MinInnerSize(Vec2::new(f32::NEG_INFINITY, 350.0)), 350.0),
    ] {
        let over = RaisedOver::new(ViewportBuilder::default());
        over.main_pass(None);
        over.own_pass(1.0, 0.0, 300.0);
        over.raise();
        over.main_pass(Some(command.clone()));
        over.own_pass(1.1, 0.0, 300.0);
        assert_eq!(over.front(), Some(over.raised), "after {command:?}");
        let rect = Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, height)));
        over.own_pass_of(1.2, ViewportInfo { inner_rect: rect, outer_rect: rect, ..square(0.0, 300.0) });
        assert_eq!(over.front(), Some(over.focused), "resized by the user after {command:?}");
    }
}

/// A focused window that the app gives no size gets the size of a point from the backend, and stays behind a window raised
/// over it there and once the app gives it its size back.
#[trial]
fn a_focused_window_given_no_size_by_the_app_stays_behind_a_raised_one() {
    let over = RaisedOver::new(ViewportBuilder::default());
    // At two desktop units a point, a point is more than the rounding a sent size allows for.
    let found = |time, size| over.own_pass_of(time, ViewportInfo { native_pixels_per_point: Some(2.0), ..square(0.0, size) });
    over.main_pass(None);
    found(1.0, 300.0);
    over.raise();
    for (time, asked, got) in [(1.1, 0.0, 1.0), (1.2, 300.0, 300.0)] {
        over.main_pass(Some(ViewportCommand::InnerSize(Vec2::splat(asked))));
        found(time, got);
    }
    assert_eq!(over.front(), Some(over.raised), "back at its size");
    found(1.3, 290.0);
    assert_eq!(over.front(), Some(over.focused), "then resized by the user");
}

/// A focused window that the app sends away and back in separate passes stays behind a window raised over it while it
/// reports the way there and back. Once it has lain for a while at the place it was sent back to, or a unit from it, the
/// user can move it or resize it to the place it was first sent to, and it comes in front.
#[trial]
fn a_focused_window_sent_away_and_back_comes_in_front_when_the_user_takes_it_there() {
    let corner = |at: f32| ViewportCommand::OuterPosition(Pos2::new(at, at));
    let inner = |size: f32| ViewportCommand::InnerSize(Vec2::splat(size));
    for (away, back, (at, size), (rest_at, rest_size)) in [
        (corner(10.0), corner(0.0), (10.0, 300.0), (0.0, 300.0)),
        (corner(10.0), corner(0.0), (10.0, 300.0), (1.0, 300.0)),
        (inner(200.0), inner(300.0), (0.0, 200.0), (0.0, 300.0)),
        (inner(200.0), inner(300.0), (0.0, 200.0), (0.0, 301.0)),
    ] {
        let over = RaisedOver::new(ViewportBuilder::default());
        over.main_pass(None);
        over.own_pass(1.0, rest_at, rest_size);
        over.raise();
        let there_and_back = || {
            over.main_pass(Some(away.clone()));
            over.main_pass(Some(back.clone()));
        };
        there_and_back();
        // The window's next pass can come late and find it on its way.
        over.own_pass(1.1, rest_at, rest_size);
        over.own_pass(2.0, at, size);
        assert_eq!(over.front(), Some(over.raised), "on its way by {away:?}");
        over.own_pass(2.1, rest_at, rest_size);
        assert_eq!(over.front(), Some(over.raised), "back by {back:?}");
        there_and_back();
        over.own_pass(3.0, rest_at, rest_size);
        over.own_pass(4.0, rest_at, rest_size);
        assert_eq!(over.front(), Some(over.raised), "at rest at {rest_at}, {rest_size} wide, after {back:?}");
        over.own_pass(4.1, at, size);
        assert_eq!(over.front(), Some(over.focused), "taken from {rest_at}, {rest_size} wide, by the user where {away:?} sent it");
    }
}

/// A focused window stays behind a window raised over it when the app moves or resizes it by a unit or less on each axis.
#[trial]
fn a_focused_window_moved_or_resized_by_a_unit_or_less_by_the_app_stays_behind_a_raised_one() {
    for (command, at, size) in [
        (ViewportCommand::OuterPosition(Pos2::new(1.0, 1.0)), 1.0, 300.0),
        (ViewportCommand::OuterPosition(Pos2::new(0.5, 0.5)), 0.5, 300.0),
        (ViewportCommand::InnerSize(Vec2::splat(301.0)), 0.0, 301.0),
    ] {
        let over = RaisedOver::new(ViewportBuilder::default());
        over.main_pass(None);
        over.own_pass(1.0, 0.0, 300.0);
        over.raise();
        over.main_pass(Some(command.clone()));
        over.own_pass(1.1, at, size);
        assert_eq!(over.front(), Some(over.raised), "after reporting the place set by {command:?}");
    }
}

/// A focused window that the user drags or resizes by less than half a unit a pass comes in front of a window raised over
/// it once the steps add up to more.
#[trial]
fn a_slow_user_move_or_resize_brings_the_focused_window_in_front() {
    for (by, size_by, action) in [(0.25, 0.0, "drag"), (0.0, 0.25, "resize")] {
        let over = RaisedOver::new(ViewportBuilder::default());
        over.main_pass(None);
        over.own_pass(1.0, 0.0, 300.0);
        over.raise();
        over.own_pass(1.1, by, 300.0 + size_by);
        assert_eq!(over.front(), Some(over.raised), "after the first step of the user {action}");
        over.own_pass(1.2, 2.0 * by, 300.0 + 2.0 * size_by);
        assert_eq!(over.front(), Some(over.focused), "after the second step of the user {action}");
    }
}

/// A focused window that the app sends to two places a unit apart stays behind a window raised over it while it reports the
/// one and then the other: at the first it has yet to come to the second.
#[trial]
fn a_focused_window_that_reports_two_nearby_sent_places_stays_behind() {
    let corner = |at| ViewportCommand::OuterPosition(Pos2::new(at, at));
    let inner = |size| ViewportCommand::InnerSize(Vec2::splat(size));
    let moved = ([corner(1.0), corner(2.0)], [(1.0, 300.0), (2.0, 300.0)], "move");
    let resized = ([inner(301.0), inner(302.0)], [(0.0, 301.0), (0.0, 302.0)], "resize");
    for (commands, places, action) in [moved, resized] {
        let over = RaisedOver::new(ViewportBuilder::default());
        over.main_pass(None);
        over.own_pass(1.0, 0.0, 300.0);
        over.raise();
        for command in commands {
            over.main_pass(Some(command));
        }
        for ((time, step), (at, size)) in [(1.1, "first"), (1.2, "second")].into_iter().zip(places) {
            over.own_pass(time, at, size);
            assert_eq!(over.front(), Some(over.raised), "after reporting the {step} app {action}");
        }
    }
}

/// A step of less than half a unit that the app sent a window does not count toward a move by the user once the window has
/// come to rest there.
#[trial]
fn a_small_settled_app_move_does_not_add_to_a_later_user_move() {
    let over = RaisedOver::new(ViewportBuilder::default());
    over.main_pass(None);
    over.own_pass(1.0, 0.0, 300.0);
    over.raise();
    over.main_pass(Some(ViewportCommand::OuterPosition(Pos2::new(0.25, 0.25))));
    over.own_pass(1.1, 0.25, 300.0);
    assert_eq!(over.front(), Some(over.raised), "after reporting the small app move");
    over.own_pass(2.0, 0.25, 300.0);
    assert_eq!(over.front(), Some(over.raised), "after the small app move settles");
    over.own_pass(2.1, 0.5, 300.0);
    assert_eq!(over.front(), Some(over.raised), "after a small user move from the settled app position");
}

/// An app that sends a focused window the place it has in every frame does not keep a size it sent before on its way: once
/// the window has rested, the user can give it that size, and it comes in front of a window raised over it.
#[trial]
fn a_place_sent_in_every_frame_does_not_keep_an_earlier_size_on_its_way() {
    let over = RaisedOver::new(ViewportBuilder::default());
    over.main_pass(None);
    over.own_pass(1.0, 0.0, 300.0);
    over.raise();
    for size in [200.0, 300.0] {
        over.main_pass(Some(ViewportCommand::InnerSize(Vec2::splat(size))));
    }
    for time in [1.1, 1.3, 1.5, 1.7] {
        over.main_pass(Some(ViewportCommand::OuterPosition(Pos2::ZERO)));
        over.own_pass(time, 0.0, 300.0);
        assert_eq!(over.front(), Some(over.raised), "at rest at {time} seconds");
    }
    over.own_pass(1.8, 0.0, 200.0);
    assert_eq!(over.front(), Some(over.focused), "resized by the user to the earlier size");
}

/// A size or corner that the app sent a focused window can arrive after the user moved or resized the window: a window
/// raised in between stays in front. One that has not come for a while, though the user drags on, was refused, and the
/// user can take the window there. One sent again has its time again.
#[trial]
fn a_sent_place_that_comes_after_a_user_move_leaves_a_raised_window_in_front() {
    let inner = ViewportCommand::InnerSize(Vec2::splat(200.0));
    let corner = ViewportCommand::OuterPosition(Pos2::new(40.0, 40.0));
    // The place at the start of the user's action, at its end, and once the sent size or corner came.
    let sized = (inner, (10.0, 300.0), (20.0, 300.0), (20.0, 200.0));
    let moved = (corner, (0.0, 280.0), (0.0, 260.0), (40.0, 260.0));
    for (command, first, second, sent) in [sized, moved] {
        for (time, again, stays) in [(1.4, false, true), (1.8, false, false), (1.8, true, true)] {
            let over = RaisedOver::new(ViewportBuilder::default());
            over.main_pass(None);
            over.own_pass(1.0, 0.0, 300.0);
            over.main_pass(Some(command.clone()));
            over.own_pass(1.1, first.0, first.1);
            over.own_pass(1.3, second.0, second.1);
            assert_eq!(over.front(), Some(over.focused), "moved or resized by the user after {command:?}");
            over.raise();
            if again {
                over.main_pass(Some(command.clone()));
            }
            over.own_pass(time, sent.0, sent.1);
            let expected = if stays { over.raised } else { over.focused };
            assert_eq!(over.front(), Some(expected), "at {time} seconds after {command:?}, sent again: {again}");
        }
    }
}

/// A size the window system refused is no longer on its way half a second after the user moved the focused window: a limit
/// that allows it does not send it again, and a later limit resizes the window from the size it has.
#[trial]
fn a_refused_size_is_forgotten_after_a_user_move_whatever_limit_follows() {
    let dragged = || {
        let over = RaisedOver::new(ViewportBuilder::default());
        over.main_pass(None);
        over.own_pass(1.0, 0.0, 300.0);
        over.main_pass(Some(ViewportCommand::InnerSize(Vec2::splat(200.0))));
        over.own_pass(1.1, 10.0, 300.0);
        over.raise();
        over
    };
    let over = dragged();
    over.main_pass(Some(ViewportCommand::MinInnerSize(Vec2::splat(100.0))));
    over.own_pass(1.8, 10.0, 200.0);
    assert_eq!(over.front(), Some(over.focused), "resized by the user to the refused size, which the limit allows");
    let over = dragged();
    // The main window's passes come to a time past the wait.
    for _ in 0..120 {
        over.main_pass(None);
    }
    over.main_pass(Some(ViewportCommand::MaxInnerSize(Vec2::splat(250.0))));
    over.own_pass(2.5, 10.0, 250.0);
    assert_eq!(over.front(), Some(over.raised), "resized from its own size by a later limit");
}

/// A limit sent while the window can still come to an earlier size, which the limit allows, resizes a window that did not
/// take that size from the size it has: a window raised over it stays in front. The earlier size keeps its time.
#[trial]
fn a_limit_sent_while_an_earlier_size_is_on_its_way_leaves_a_raised_window_in_front() {
    let limit = Vec2::splat(250.0);
    for by_builder in [false, true] {
        for (time, stays) in [(1.4, true), (1.8, false)] {
            let mut over = RaisedOver::new(ViewportBuilder::default());
            over.main_pass(None);
            over.own_pass(1.0, 0.0, 300.0);
            over.main_pass(Some(ViewportCommand::InnerSize(Vec2::splat(200.0))));
            over.own_pass(1.1, 10.0, 300.0);
            over.raise();
            if by_builder {
                over.builder = ViewportBuilder::default().with_max_inner_size(limit);
                over.main_pass(None);
            } else {
                over.main_pass(Some(ViewportCommand::MaxInnerSize(limit)));
            }
            over.own_pass(1.3, 10.0, 250.0);
            assert_eq!(over.front(), Some(over.raised), "resized by the limit, set by its builder: {by_builder}");
            over.own_pass(time, 10.0, 200.0);
            let expected = if stays { over.raised } else { over.focused };
            assert_eq!(over.front(), Some(expected), "at the earlier size at {time} seconds, limit set by its builder: {by_builder}");
        }
    }
}

/// A focused window that a limit resized from the size it had did not take the size sent before the limit. That size can
/// still come for half a second, also when the user moved nothing. After that the user can give the window that size, and it
/// comes in front of a window raised over it. A size sent after the limit, the same one or another, is not given up.
#[trial]
fn a_size_refused_before_a_limit_is_forgotten_after_the_limit_resized_the_window() {
    let sized = |size: f32| ViewportCommand::InnerSize(Vec2::splat(size));
    // The sizes sent before and after the window reports the limit's size, then the size it reports last, and when.
    for (before, after, size, time, stays) in [
        (None, None, 200.0, 1.7, true),
        (None, None, 200.0, 1.9, false),
        (None, Some(200.0), 200.0, 1.9, true),
        (Some(200.0), None, 200.0, 1.9, true),
        (Some(230.0), None, 230.0, 1.9, true),
        (Some(230.0), None, 200.0, 1.9, false),
    ] {
        let over = RaisedOver::new(ViewportBuilder::default());
        over.main_pass(None);
        over.own_pass(1.0, 0.0, 300.0);
        over.main_pass(Some(sized(200.0)));
        over.own_pass(1.1, 0.0, 300.0);
        over.raise();
        over.main_pass(Some(ViewportCommand::MaxInnerSize(Vec2::splat(250.0))));
        over.main_pass(before.map(sized));
        over.own_pass(1.3, 0.0, 250.0);
        assert_eq!(over.front(), Some(over.raised), "resized by the limit");
        over.main_pass(after.map(sized));
        over.own_pass(time, 0.0, size);
        let expected = if stays { over.raised } else { over.focused };
        assert_eq!(over.front(), Some(expected), "at {size} at {time} seconds, sent before and after the report: {before:?}, {after:?}");
    }
}

/// A limit can resize a focused window by little, or by less than counts as a resize. The size sent before the limit, which
/// the window refused, still has only half a second to come, from when the limit resized the window and not from an earlier
/// report of the size it had. The limit's small step does not add to a later one by the user. Where the window system rounds
/// the limit to the size the window has, the time counts from the first report, and a limit that comes later than that is
/// still the app's.
#[trial]
fn a_size_refused_before_a_limit_is_forgotten_after_a_limit_that_hardly_resizes_the_window() {
    // The limit, the size the window reports at 1.3 seconds, then the size it reports last, and when.
    for (limit, got, size, time, stays) in [
        (299.8, 299.8, 200.0, 1.75, true),
        (299.8, 299.8, 200.0, 1.9, false),
        (299.8, 299.8, 299.6, 1.9, true),
        (298.6, 298.6, 200.0, 1.75, true),
        (298.6, 298.6, 200.0, 1.9, false),
        (299.8, 300.0, 200.0, 1.65, true),
        (299.8, 300.0, 200.0, 1.75, false),
        (298.6, 300.0, 298.6, 1.8, true),
    ] {
        let over = RaisedOver::new(ViewportBuilder::default());
        over.main_pass(None);
        over.own_pass(1.0, 0.0, 300.0);
        over.main_pass(Some(ViewportCommand::InnerSize(Vec2::splat(200.0))));
        over.own_pass(1.1, 0.0, 300.0);
        over.raise();
        over.main_pass(Some(ViewportCommand::MaxInnerSize(Vec2::splat(limit))));
        over.own_pass(1.2, 0.0, 300.0);
        over.own_pass(1.3, 0.0, got);
        assert_eq!(over.front(), Some(over.raised), "at {got} after the limit of {limit}");
        over.own_pass(time, 0.0, size);
        let expected = if stays { over.raised } else { over.focused };
        assert_eq!(over.front(), Some(expected), "at {size} at {time} seconds, at {got} before, after the limit of {limit}");
    }
}

/// A size the window refused has half a second to come from a move by the user, also when the window lay near a limit
/// before the move and the limit resizes it after the move.
#[trial]
fn a_limit_that_comes_after_a_user_move_gives_a_refused_size_no_more_time() {
    for (time, stays) in [(1.75, true), (1.9, false)] {
        let over = RaisedOver::new(ViewportBuilder::default());
        over.main_pass(None);
        over.own_pass(1.0, 0.0, 300.0);
        over.main_pass(Some(ViewportCommand::InnerSize(Vec2::splat(200.0))));
        over.own_pass(1.1, 0.0, 300.0);
        over.main_pass(Some(ViewportCommand::MaxInnerSize(Vec2::splat(298.6))));
        over.own_pass(1.2, 0.0, 300.0);
        over.own_pass(1.3, 10.0, 300.0);
        assert_eq!(over.front(), Some(over.focused), "moved by the user");
        over.raise();
        over.own_pass(1.6, 10.0, 298.6);
        assert_eq!(over.front(), Some(over.raised), "resized by the limit");
        over.own_pass(time, 10.0, 200.0);
        let expected = if stays { over.raised } else { over.focused };
        assert_eq!(over.front(), Some(expected), "at the refused size at {time} seconds");
    }
}

/// A corner or size that a focused window has not come to two seconds after its first report since the app sent it was
/// refused, also when the user moved nothing, and also a corner sent before a size the window came to. After that the user
/// can take the window there, and it comes in front of a window raised over it. A place sent again has its time again, and
/// a window that reports nothing for longer than that can still come to the place in its first report.
#[trial]
fn a_place_refused_without_a_user_move_is_forgotten() {
    let corner = ViewportCommand::OuterPosition(Pos2::new(40.0, 40.0));
    let inner = ViewportCommand::InnerSize(Vec2::splat(200.0));
    let sent = |commands: &[ViewportCommand]| {
        let over = RaisedOver::new(ViewportBuilder::default());
        over.main_pass(None);
        over.own_pass(1.0, 0.0, 300.0);
        over.raise();
        for command in commands {
            over.main_pass(Some(command.clone()));
        }
        over
    };
    // What the app sends, the size the window reports after that, and the place it reports last.
    for (commands, size, last) in
        [(vec![corner.clone()], 300.0, (40.0, 300.0)), (vec![inner.clone()], 300.0, (0.0, 200.0)), (vec![corner, inner], 200.0, (40.0, 200.0))]
    {
        for (time, again, stays) in [(3.0, false, true), (3.2, false, false), (3.2, true, true)] {
            let over = sent(&commands);
            over.own_pass(1.1, 0.0, size);
            assert_eq!(over.front(), Some(over.raised), "{size} wide after {commands:?}");
            if again {
                over.main_pass(commands.first().cloned());
            }
            over.own_pass(time, last.0, last.1);
            let expected = if stays { over.raised } else { over.focused };
            assert_eq!(over.front(), Some(expected), "at {last:?} at {time} seconds after {commands:?}, sent again: {again}");
        }
        let over = sent(&commands);
        over.own_pass(9.0, last.0, last.1);
        assert_eq!(over.front(), Some(over.raised), "at {last:?} in the first report after {commands:?}");
    }
    // A report that does not tell the corner of the window's frame starts no time for a sent corner.
    let over = sent(&[ViewportCommand::OuterPosition(Pos2::new(40.0, 40.0))]);
    over.own_pass_of(1.1, ViewportInfo { outer_rect: None, ..square(0.0, 300.0) });
    over.own_pass(3.2, 40.0, 300.0);
    assert_eq!(over.front(), Some(over.raised), "at the corner in the first report that tells one");
}

/// A focused window that the app moves to a display of another scale stays behind a window raised over it, also where the
/// lower title bar there leaves its content where it was on the desktop.
#[trial]
fn a_window_sent_to_a_display_of_another_scale_stays_behind_where_only_its_frame_moves() {
    let over = RaisedOver::new(ViewportBuilder::default());
    let found = |time: f64, scale: f32, frame: f32, content: f32| {
        let rect = |top: f32| Some(Rect::from_min_max(Pos2::new(0.0, top), Pos2::new(300.0, content + 300.0)));
        let info = ViewportInfo { native_pixels_per_point: Some(scale), inner_rect: rect(content), outer_rect: rect(frame), ..square(0.0, 300.0) };
        over.own_pass_of(time, info);
    };
    over.main_pass(None);
    found(1.0, 2.0, 0.0, 30.0);
    over.raise();
    // In points of the first display: 30 desktop units.
    over.main_pass(Some(ViewportCommand::OuterPosition(Pos2::new(0.0, 15.0))));
    found(1.1, 1.0, 30.0, 60.0);
    assert_eq!(over.front(), Some(over.raised), "moved by the app");
    found(1.2, 1.0, 50.0, 80.0);
    assert_eq!(over.front(), Some(over.focused), "then moved by the user");
}

/// A corner and a size sent together can arrive one after the other. The one that has not come yet is still on its way,
/// also when it is only a unit from where the window lies: a window raised over the focused one stays in front.
#[trial]
fn a_nearby_sent_place_is_not_taken_for_reached_when_another_arrives() {
    let corner = |at: f32| ViewportCommand::OuterPosition(Pos2::new(at, at));
    let inner = |size: f32| ViewportCommand::InnerSize(Vec2::splat(size));
    let corner_first = ([corner(40.0), inner(301.0)], [(40.0, 300.0), (40.0, 301.0)]);
    let size_first = ([inner(200.0), corner(1.0)], [(0.0, 200.0), (1.0, 200.0)]);
    for (commands, places) in [corner_first, size_first] {
        let over = RaisedOver::new(ViewportBuilder::default());
        over.main_pass(None);
        over.own_pass(1.0, 0.0, 300.0);
        over.raise();
        for command in &commands {
            over.main_pass(Some(command.clone()));
        }
        for ((time, step), (at, size)) in [(1.1, "first"), (1.2, "second")].into_iter().zip(places) {
            over.own_pass(time, at, size);
            assert_eq!(over.front(), Some(over.raised), "after the {step} arrival of {commands:?}");
        }
    }
}

/// Steps by which the user moves a focused window, each too small to count, add up while a size the app sent arrives, is
/// given up, comes to rest or is sent again: the window comes in front of one raised over it.
#[trial]
fn small_user_moves_add_up_across_the_end_of_a_sent_size() {
    let inner = |size: f32| ViewportCommand::InnerSize(Vec2::splat(size));
    let limited = [Some(inner(200.0)), Some(ViewportCommand::MaxInnerSize(Vec2::splat(299.8)))];
    let sized = [Some(inner(299.8)), None];
    // The commands, whether the size is sent again between the steps, and when the second step comes.
    for (commands, again, time) in [(&limited, false, 1.9), (&limited, false, 1.4), (&sized, false, 1.9), (&sized, true, 1.4)] {
        let over = RaisedOver::new(ViewportBuilder::default());
        over.main_pass(None);
        over.own_pass(1.0, 0.0, 300.0);
        over.raise();
        for command in commands {
            over.main_pass(command.clone());
        }
        over.own_pass(1.1, 0.0, 299.8);
        over.own_pass(1.2, 0.3, 299.8);
        if again {
            over.main_pass(Some(inner(299.8)));
        }
        if time > 1.8 {
            // This pass finds the size given up or at rest.
            over.own_pass(1.8, 0.3, 299.8);
        }
        assert_eq!(over.front(), Some(over.raised), "after the first step, with {commands:?}");
        over.own_pass(time, 0.6, 299.8);
        assert_eq!(over.front(), Some(over.focused), "after the second step at {time} seconds, with {commands:?}, sent again: {again}");
    }
}

/// AppKit keeps the bottom-left corner of a window that gets a size, so a focused window that the app moves and then sizes
/// comes to a corner the app never sent. It stays behind the window raised over it. A window the user moved elsewhere as
/// it got that size comes in front, and so does one at that corner where a window keeps its top-left corner.
#[trial]
fn a_window_moved_and_then_sized_from_its_foot_stays_behind_a_raised_one() {
    let cases = [(Os::Mac, 250.0, 60.0, true), (Os::Mac, 350.0, -40.0, true), (Os::Mac, 250.0, 80.0, false), (Os::Windows, 250.0, 60.0, false)];
    for (os, size, top, raised_stays) in cases {
        let over = RaisedOver::on(os, ViewportBuilder::default());
        over.main_pass(None);
        over.own_pass(1.0, 0.0, 300.0);
        over.raise();
        over.main_pass(Some(ViewportCommand::OuterPosition(Pos2::new(10.0, 10.0))));
        over.main_pass(Some(ViewportCommand::InnerSize(Vec2::splat(size))));
        let rect = Some(Rect::from_min_size(Pos2::new(10.0, top), Vec2::splat(size)));
        over.own_pass_of(1.1, ViewportInfo { inner_rect: rect, outer_rect: rect, ..square(0.0, size) });
        let front = if raised_stays { over.raised } else { over.focused };
        assert_eq!(over.front(), Some(front), "{size} wide, with its top at {top} on {os:?}");
        over.own_pass(1.2, 10.0, size);
        assert_eq!(over.front(), Some(over.focused), "{size} wide on {os:?}, once the user moves it to the corner the app sent it to");
    }
    // Sized first and then sent back to the corner it had, the window reports the size before it moves.
    let over = RaisedOver::on(Os::Mac, ViewportBuilder::default());
    over.main_pass(None);
    over.own_pass(1.0, 0.0, 300.0);
    over.raise();
    over.main_pass(Some(ViewportCommand::InnerSize(Vec2::splat(250.0))));
    over.main_pass(Some(ViewportCommand::OuterPosition(Pos2::ZERO)));
    let rect = Some(Rect::from_min_size(Pos2::new(0.0, 50.0), Vec2::splat(250.0)));
    over.own_pass_of(1.1, ViewportInfo { inner_rect: rect, outer_rect: rect, ..square(0.0, 250.0) });
    assert_eq!(over.front(), Some(over.raised), "sized from its foot");
    over.own_pass(1.2, 0.0, 250.0);
    assert_eq!(over.front(), Some(over.raised), "then moved back by the app");
}

/// AppKit moves the top edge of a window only for a size that comes after the move, by how much it changes the height the
/// window had then. A focused window that lies elsewhere was moved by the user, so it comes in front of the raised one.
#[trial]
fn a_window_sized_from_its_foot_is_the_users_where_the_order_of_the_commands_does_not_put_it() {
    let moved = || ViewportCommand::OuterPosition(Pos2::new(10.0, 10.0));
    let sized = |size: f32| ViewportCommand::InnerSize(Vec2::splat(size));
    let at_most = |size: f32| ViewportCommand::MaxInnerSize(Vec2::splat(size));
    // The commands of each output, with the size of the window at the end and the tops where the app and the user put it.
    let cases = [
        (vec![vec![moved()], vec![sized(250.0)]], 250.0, 60.0, 80.0),
        (vec![vec![moved(), sized(250.0)]], 250.0, 60.0, 80.0),
        (vec![vec![sized(250.0)], vec![moved()]], 250.0, 10.0, 60.0),
        (vec![vec![sized(250.0), moved()]], 250.0, 10.0, 60.0),
        (vec![vec![sized(250.0)], vec![moved()], vec![sized(240.0)]], 240.0, 20.0, 70.0),
        // A limit after the move counts where it resizes the window.
        (vec![vec![moved(), at_most(250.0)]], 250.0, 60.0, 80.0),
        (vec![vec![sized(250.0), moved(), at_most(400.0)]], 250.0, 10.0, 60.0),
        // The corner sent again does not take back that the window can have been sized from it.
        (vec![vec![moved()], vec![sized(250.0)], vec![moved()]], 250.0, 60.0, 80.0),
    ];
    for (outputs, size, by_app, by_user) in cases {
        for (top, by_app) in [(by_app, true), (by_user, false)] {
            let over = RaisedOver::on(Os::Mac, ViewportBuilder::default());
            over.main_pass(None);
            over.own_pass(1.0, 0.0, 300.0);
            over.raise();
            for commands in &outputs {
                over.main_pass_of(commands);
            }
            let rect = Some(Rect::from_min_size(Pos2::new(10.0, top), Vec2::splat(size)));
            over.own_pass_of(1.1, ViewportInfo { inner_rect: rect, outer_rect: rect, ..square(0.0, size) });
            let front = if by_app { over.raised } else { over.focused };
            assert_eq!(over.front(), Some(front), "{outputs:?}, then the top at {top}");
        }
    }
}

/// What a window's builder and a command of the same output give it is one place, the command's: a focused window that the
/// user moves or resizes to the builder's comes in front of a window raised over it.
#[trial]
fn a_place_from_the_builder_that_a_command_replaces_is_the_users() {
    let placed = ViewportBuilder::default().with_position([0.0, 0.0]).with_inner_size([300.0, 300.0]);
    let cases = [
        (placed.clone().with_position([50.0, 50.0]), ViewportCommand::OuterPosition(Pos2::ZERO), (50.0, 300.0)),
        (placed.clone().with_inner_size([200.0, 200.0]), ViewportCommand::InnerSize(Vec2::splat(300.0)), (0.0, 200.0)),
    ];
    for (builder, command, (at, size)) in cases {
        let mut over = RaisedOver::new(placed.clone());
        over.main_pass(None);
        over.own_pass(1.0, 0.0, 300.0);
        over.raise();
        over.builder = builder;
        over.main_pass(Some(command.clone()));
        over.own_pass(1.1, 0.0, 300.0);
        assert_eq!(over.front(), Some(over.raised), "{command:?} leaves the window where it was");
        over.own_pass(1.2, at, size);
        assert_eq!(over.front(), Some(over.focused), "{command:?}, then the user goes to the builder's place");
    }
    // A command from the app's logic after that output comes after it, so the window goes to both places.
    let mut over = RaisedOver::new(placed.clone());
    over.main_pass(None);
    over.own_pass(1.0, 0.0, 300.0);
    over.raise();
    over.builder = placed.with_position([50.0, 50.0]);
    over.main_pass(None);
    let own = ViewportInfo { focused: Some(true), ..square(0.0, 300.0) };
    let viewports = [(ViewportId::ROOT, square(0.0, 600.0)), (over.focused, own), (over.raised, square(0.0, 300.0))].into_iter().collect();
    let later = ViewportCommand::OuterPosition(Pos2::new(20.0, 20.0));
    let output = over.windows.ctx.run_logic(&egui::RawInput { viewports, ..egui::RawInput::default() }, |ctx| {
        ctx.send_viewport_cmd_to(over.focused, later.clone());
        craft_ui::runtime::windows::logic(ctx);
    });
    assert_eq!(output.viewport_commands.get(&over.focused).map(Vec::as_slice), Some([later].as_slice()), "the command reaches the window");
    for (time, at) in [(1.1, 50.0), (1.2, 20.0)] {
        over.own_pass(time, at, 300.0);
        assert_eq!(over.front(), Some(over.raised), "the app moved the window to {at}");
    }
}

/// AppKit keeps the bottom-left corner of a window that gets a size. The small step of its top edge is the app's then, and
/// does not add to a later one by the user.
#[trial]
fn a_small_sent_size_that_moves_the_top_edge_does_not_add_to_a_later_user_move() {
    let over = RaisedOver::new(ViewportBuilder::default());
    let found = |time: f64, top: f32| {
        let rect = Some(Rect::from_min_size(Pos2::new(0.0, top), Vec2::splat(299.8)));
        over.own_pass_of(time, ViewportInfo { inner_rect: rect, outer_rect: rect, ..square(0.0, 299.8) });
    };
    over.main_pass(None);
    over.own_pass(1.0, 0.0, 300.0);
    over.raise();
    over.main_pass(Some(ViewportCommand::InnerSize(Vec2::splat(299.8))));
    found(1.1, 0.2);
    found(1.8, 0.2);
    found(1.9, 0.55);
    assert_eq!(over.front(), Some(over.raised), "after a small user move");
    found(2.0, 0.8);
    assert_eq!(over.front(), Some(over.focused), "once the user's steps add up");
}

/// A focused window shown inside a deferred window's pass comes in front of a window raised before that pass when the user
/// moves it, also before the main window's next pass. A window raised in that pass stays in front.
#[trial]
fn a_move_of_a_window_inside_a_deferred_one_ends_an_earlier_raise() {
    use craft_ui::runtime::frame::{FrameInput, set_input};
    let windows = windows_on(Os::Linux);
    let [host, focused, raised] = ["host", "focused", "raised"].map(ViewportId::from_hash_of);
    windows.root_info(square(0.0, 600.0));
    windows.child_info(square(0.0, 300.0));
    let opened = [host, focused, raised].map(|window| (window, ViewportBuilder::default()));
    opened_under(&windows, &opened, None);
    windows.focus(focused);
    opened_under(&windows, &opened, None);
    let raise = |ui: &egui::Ui| assert!(WindowHost::of(ui.ctx()).act(raised, WindowAction::Raise), "the window is raised");
    let main_pass = |raises: bool| {
        windows.frame(vec![], vec![], |ui| {
            ui.ctx().show_viewport_deferred(host, ViewportBuilder::default(), |_, _| {});
            ui.ctx().show_viewport_immediate(raised, ViewportBuilder::default(), |_, _| {});
            if raises {
                raise(ui);
            }
        });
    };
    let host_pass = |at: f32, raises: bool| {
        windows.child_info(square(at, 300.0));
        set_input(&windows.ctx, FrameInput::new(RootEnv::new()));
        let viewports = [ViewportId::ROOT, host, focused, raised].map(|window| (window, windows.facts(window))).into_iter().collect();
        let input = egui::RawInput { viewport_id: host, viewports, ..egui::RawInput::default() };
        let mut output = windows.ctx.run_ui(input, |ui| {
            ui.ctx().show_viewport_immediate(focused, ViewportBuilder::default(), |_, _| {});
            if raises {
                raise(ui);
            }
        });
        output.textures_delta.clear();
    };
    let front = || WindowHost::of(&windows.ctx).viewports_under(ViewportId::ROOT, Pos2::new(100.0, 100.0)).first().copied();
    host_pass(0.0, false);
    main_pass(false);
    host_pass(0.0, false);
    main_pass(true);
    assert_eq!(front(), Some(raised), "after the raise");
    host_pass(0.0, false);
    assert_eq!(front(), Some(raised), "after a pass that reports no move");
    host_pass(10.0, false);
    assert_eq!(front(), Some(focused), "in the pass that reports the move");
    main_pass(false);
    assert_eq!(front(), Some(focused), "after the main window's next pass");
    host_pass(20.0, true);
    assert_eq!(front(), Some(raised), "raised in the pass that reports a move");
    main_pass(false);
    assert_eq!(front(), Some(raised), "after the main window's pass that follows it");
    windows.focus(raised);
    host_pass(20.0, false);
    main_pass(false);
    windows.focus(focused);
    host_pass(20.0, true);
    assert_eq!(front(), Some(raised), "raised in the pass in which the window takes the focus");
    main_pass(false);
    assert_eq!(front(), Some(raised), "after the main window's pass that follows that one");
}

/// A move of the focused window ends only the raises before it: a window raised after it stays in front, also where the
/// main window's listing of the moved window is older than that window's own pass.
#[trial]
fn a_window_raised_after_a_move_of_the_focused_one_stays_in_front() {
    use craft_ui::runtime::frame::{FrameInput, set_input};
    let windows = windows_on(Os::Linux);
    let (first, second) = (ViewportId::from_hash_of("first"), ViewportId::from_hash_of("second"));
    windows.root_info(square(0.0, 600.0));
    windows.child_info(square(0.0, 300.0));
    let opened = [(first, ViewportBuilder::default()), (second, ViewportBuilder::default())];
    opened_under(&windows, &opened, None);
    windows.focus(first);
    opened_under(&windows, &opened, None);
    // From here on the first window runs its passes apart from the main window's, whose input lists it where it was.
    let main_pass_with = |builder: &ViewportBuilder| {
        windows.frame(vec![], vec![], |ui| {
            ui.ctx().show_viewport_deferred(first, builder.clone(), |_, _| {});
            ui.ctx().show_viewport_immediate(second, ViewportBuilder::default(), |_, _| {});
        });
    };
    let main_pass = || main_pass_with(&ViewportBuilder::default());
    let own_pass_sized = |at: f32, size: f32| {
        set_input(&windows.ctx, FrameInput::new(RootEnv::new()));
        let own = ViewportInfo { focused: Some(true), ..square(at, size) };
        let viewports = [(ViewportId::ROOT, square(0.0, 600.0)), (first, own), (second, square(0.0, 300.0))].into_iter().collect();
        let mut output = windows.ctx.run_ui(egui::RawInput { viewport_id: first, viewports, ..egui::RawInput::default() }, |_| {});
        output.textures_delta.clear();
    };
    let own_pass = |at: f32| own_pass_sized(at, 300.0);
    let front = || WindowHost::of(&windows.ctx).viewports_under(ViewportId::ROOT, Pos2::new(100.0, 100.0)).first().copied();
    main_pass();
    own_pass(0.0);
    own_pass(10.0);
    assert_eq!(front(), Some(first), "the focused window lies in front");
    assert!(WindowHost::of(&windows.ctx).act(second, WindowAction::Raise), "the window is raised");
    // The first of these passes puts the raise out, so the second is the first that a move could end it in.
    main_pass();
    main_pass();
    assert_eq!(front(), Some(second), "after the raise");
    own_pass(10.0);
    assert_eq!(front(), Some(second), "after the moved window's next pass");
    own_pass(20.0);
    assert_eq!(front(), Some(first), "after another move");
    assert!(WindowHost::of(&windows.ctx).act(second, WindowAction::Raise), "the window is raised again");
    main_pass();
    main_pass();
    // The backend resizes the window as its builder says before the window's own pass runs with that builder.
    main_pass_with(&ViewportBuilder::default().with_inner_size([200.0, 200.0]));
    own_pass_sized(20.0, 200.0);
    assert_eq!(front(), Some(second), "after its builder resized the focused window");
    own_pass_sized(30.0, 200.0);
    assert_eq!(front(), Some(first), "after a move of the resized window");
    // A pass puts a raise out as it ends, so a move that the first window's next pass reports came after it.
    windows.frame(vec![], vec![], |ui| {
        ui.ctx().show_viewport_deferred(first, ViewportBuilder::default(), |_, _| {});
        ui.ctx().show_viewport_immediate(second, ViewportBuilder::default(), |_, _| {});
        WindowHost::of(ui.ctx()).act(second, WindowAction::Raise);
    });
    assert_eq!(front(), Some(second), "raised in the main window's pass");
    own_pass_sized(40.0, 200.0);
    assert_eq!(front(), Some(first), "after a move before the main window's next pass");
    // The builder's level reaches the window without a pass of its own.
    main_pass_with(&ViewportBuilder::default().with_window_level(egui::WindowLevel::AlwaysOnBottom));
    assert_ne!(front(), Some(first), "sent to the bottom by its builder");
}

/// A deferred window moves, or takes the focus, and raises another window in the same pass of its own. The other window
/// stays in front while the main window's input lists the deferred one as it was before, and once the listing follows.
#[trial]
fn a_raise_after_a_move_or_the_focus_of_a_deferred_window_outlasts_a_late_listing() {
    use craft_ui::runtime::frame::{FrameInput, set_input};
    let (first, second) = (ViewportId::from_hash_of("first"), ViewportId::from_hash_of("second"));
    for moves in [true, false] {
        let windows = windows_on(Os::Linux);
        windows.root_info(square(0.0, 600.0));
        windows.child_info(square(0.0, 300.0));
        opened_under(&windows, &[(first, ViewportBuilder::default()), (second, ViewportBuilder::default())], None);
        let main_pass = || {
            windows.frame(vec![], vec![], |ui| {
                ui.ctx().show_viewport_deferred(first, ViewportBuilder::default(), |_, _| {});
                ui.ctx().show_viewport_immediate(second, ViewportBuilder::default(), |_, _| {});
            });
        };
        let own_pass = |at: f32, focused: bool, raises: bool| {
            set_input(&windows.ctx, FrameInput::new(RootEnv::new()));
            let own = ViewportInfo { focused: Some(focused), ..square(at, 300.0) };
            let viewports = [(ViewportId::ROOT, square(0.0, 600.0)), (first, own), (second, square(0.0, 300.0))].into_iter().collect();
            let mut output = windows.ctx.run_ui(egui::RawInput { viewport_id: first, viewports, ..egui::RawInput::default() }, |ui| {
                if raises {
                    assert!(WindowHost::of(ui.ctx()).act(second, WindowAction::Raise), "the window is raised");
                }
            });
            output.textures_delta.clear();
        };
        let front = || WindowHost::of(&windows.ctx).viewports_under(ViewportId::ROOT, Pos2::new(100.0, 100.0)).first().copied();
        if moves {
            windows.focus(first);
        }
        main_pass();
        own_pass(0.0, moves, false);
        main_pass();
        let at = if moves { 10.0 } else { 0.0 };
        own_pass(at, true, true);
        assert_eq!(front(), Some(second), "moves: {moves}: after the raise");
        for pass in 0..3 {
            main_pass();
            assert_eq!(front(), Some(second), "moves: {moves}: with the old listing in pass {pass}");
        }
        windows.child_info(square(at, 300.0));
        windows.focus(first);
        for pass in 0..3 {
            main_pass();
            assert_eq!(front(), Some(second), "moves: {moves}: with the new listing in pass {pass}");
        }
        own_pass(at, true, false);
        main_pass();
        assert_eq!(front(), Some(second), "moves: {moves}: after another pass of its own");
        own_pass(at + 10.0, true, false);
        assert_eq!(front(), Some(first), "moves: {moves}: once the user moves it again");
    }
}

/// A deferred window takes the focus in a pass of its own and loses it to another window before the main window's input
/// lists it. When that input shows the focus back at the deferred window, it comes in front of a raise made meanwhile.
#[trial]
fn a_deferred_window_that_takes_the_focus_back_from_another_window_ends_a_raise() {
    use craft_ui::runtime::frame::{FrameInput, set_input};
    let (first, second) = (ViewportId::from_hash_of("first"), ViewportId::from_hash_of("second"));
    // The other window runs its passes inside the main window's, apart from them, or none while the test looks.
    for (immediate, own_passes) in [(true, false), (false, true), (false, false)] {
        let case = format!("immediate: {immediate}, passes of its own: {own_passes}");
        let windows = windows_on(Os::Linux);
        windows.root_info(square(0.0, 600.0));
        windows.child_info(square(0.0, 300.0));
        opened_under(&windows, &[(first, ViewportBuilder::default()), (second, ViewportBuilder::default())], None);
        let main_passes = || {
            for _ in 0..3 {
                windows.frame(vec![], vec![], |ui| {
                    ui.ctx().show_viewport_deferred(first, ViewportBuilder::default(), |_, _| {});
                    if immediate {
                        ui.ctx().show_viewport_immediate(second, ViewportBuilder::default(), |_, _| {});
                    } else {
                        ui.ctx().show_viewport_deferred(second, ViewportBuilder::default(), |_, _| {});
                    }
                });
            }
        };
        let own_pass = |window: ViewportId| {
            set_input(&windows.ctx, FrameInput::new(RootEnv::new()));
            let info = |of: ViewportId| ViewportInfo { focused: Some(of == window), ..square(0.0, 300.0) };
            let viewports = [(ViewportId::ROOT, square(0.0, 600.0)), (first, info(first)), (second, info(second))].into_iter().collect();
            let mut output = windows.ctx.run_ui(egui::RawInput { viewport_id: window, viewports, ..egui::RawInput::default() }, |_| {});
            output.textures_delta.clear();
        };
        let front = || WindowHost::of(&windows.ctx).viewports_under(ViewportId::ROOT, Pos2::new(100.0, 100.0)).first().copied();
        main_passes();
        own_pass(first);
        windows.focus(second);
        if own_passes {
            own_pass(second);
        }
        main_passes();
        assert!(WindowHost::of(&windows.ctx).act(second, WindowAction::Raise), "the window is raised");
        main_passes();
        assert_eq!(front(), Some(second), "{case}: the other window has the focus and the raise");
        windows.focus(first);
        main_passes();
        assert_eq!(front(), Some(first), "{case}: the focus is back at the deferred window");
    }
}

/// Of two deferred windows, the first had the focus before the second, loses it and takes it back, all in passes of their
/// own. The main window's input lists the first with it, then the second, which ends a raise of the first made meanwhile:
/// the second has taken the focus since the first took it back.
#[trial]
fn a_deferred_windows_listed_focus_ends_a_raise_after_another_took_the_focus_back() {
    use craft_ui::runtime::frame::{FrameInput, set_input};
    let (first, second) = (ViewportId::from_hash_of("first"), ViewportId::from_hash_of("second"));
    let windows = windows_on(Os::Linux);
    windows.root_info(square(0.0, 600.0));
    windows.child_info(square(0.0, 300.0));
    opened_under(&windows, &[(first, ViewportBuilder::default()), (second, ViewportBuilder::default())], None);
    let main_passes = || {
        for _ in 0..3 {
            // As an app does before each pass of its main window: the listing takes the place of what the last own pass told.
            set_input(&windows.ctx, FrameInput::new(RootEnv::new()));
            windows.frame(vec![], vec![], |ui| {
                ui.ctx().show_viewport_deferred(first, ViewportBuilder::default(), |_, _| {});
                ui.ctx().show_viewport_deferred(second, ViewportBuilder::default(), |_, _| {});
            });
        }
    };
    let own_pass = |window: ViewportId, focused: bool| {
        set_input(&windows.ctx, FrameInput::new(RootEnv::new()));
        let info = |of: ViewportId| ViewportInfo { focused: Some(focused && of == window), ..square(0.0, 300.0) };
        let viewports = [(ViewportId::ROOT, square(0.0, 600.0)), (first, info(first)), (second, info(second))].into_iter().collect();
        let mut output = windows.ctx.run_ui(egui::RawInput { viewport_id: window, viewports, ..egui::RawInput::default() }, |_| {});
        output.textures_delta.clear();
    };
    let front = || WindowHost::of(&windows.ctx).viewports_under(ViewportId::ROOT, Pos2::new(100.0, 100.0)).first().copied();
    windows.focus(first);
    main_passes();
    own_pass(first, true);
    own_pass(second, true);
    assert_eq!(front(), Some(second), "the second window takes the focus");
    own_pass(first, false);
    own_pass(first, true);
    assert_eq!(front(), Some(first), "the first window takes it back");
    main_passes();
    assert!(WindowHost::of(&windows.ctx).act(first, WindowAction::Raise), "the window is raised");
    main_passes();
    assert_eq!(front(), Some(first), "the first window has the focus and the raise");
    windows.focus(second);
    main_passes();
    assert_eq!(front(), Some(second), "the second window has the focus again");
}

/// A focused window that was sent to the bottom and back, and loses and takes the focus in passes of its own, comes in
/// front of the others though the main window's pass never saw it without the focus.
#[trial]
fn a_window_sent_behind_comes_in_front_when_its_own_passes_take_the_focus_again() {
    use craft_ui::runtime::frame::{FrameInput, set_input};
    let windows = windows_on(Os::Windows);
    let (first, second) = (ViewportId::from_hash_of("first"), ViewportId::from_hash_of("second"));
    windows.root_info(square(0.0, 600.0));
    windows.child_info(square(0.0, 300.0));
    let opened = [(first, ViewportBuilder::default()), (second, ViewportBuilder::default())];
    opened_under(&windows, &opened, None);
    windows.focus(first);
    opened_under(&windows, &opened, None);
    // From here on the first window runs its passes apart from the main window's.
    let main_pass = |level: Option<egui::WindowLevel>| {
        windows.frame(vec![], vec![], |ui| {
            ui.ctx().show_viewport_deferred(first, ViewportBuilder::default(), |_, _| {});
            ui.ctx().show_viewport_immediate(second, ViewportBuilder::default(), |_, _| {});
            if let Some(level) = level {
                ui.ctx().send_viewport_cmd_to(first, ViewportCommand::WindowLevel(level));
            }
        });
    };
    let own_pass = |focused: bool| {
        set_input(&windows.ctx, FrameInput::new(RootEnv::new()));
        let own = ViewportInfo { focused: Some(focused), ..square(0.0, 300.0) };
        let viewports = [(ViewportId::ROOT, square(0.0, 600.0)), (first, own), (second, square(0.0, 300.0))].into_iter().collect();
        let mut output = windows.ctx.run_ui(egui::RawInput { viewport_id: first, viewports, ..egui::RawInput::default() }, |_| {});
        output.textures_delta.clear();
    };
    let front = || WindowHost::of(&windows.ctx).viewports_under(ViewportId::ROOT, Pos2::new(100.0, 100.0)).first().copied();
    main_pass(Some(egui::WindowLevel::AlwaysOnBottom));
    main_pass(Some(egui::WindowLevel::Normal));
    own_pass(true);
    main_pass(None);
    assert_eq!(front(), Some(second), "back at the ordinary level with the focus it kept");
    own_pass(false);
    own_pass(true);
    assert_eq!(front(), Some(first), "as its own pass takes the focus again");
    main_pass(None);
    assert_eq!(front(), Some(first), "after the main window's next pass");
}

/// A deferred window that takes the focus and, in the same pass of its own, sends itself to the bottom and back or raises
/// another window lies behind that window from then on, until the user moves it: what the pass sends comes after the focus.
#[trial]
fn a_deferred_window_that_takes_the_focus_lies_behind_what_its_own_pass_puts_in_front() {
    use craft_ui::runtime::frame::{FrameInput, set_input};
    let (first, second) = (ViewportId::from_hash_of("first"), ViewportId::from_hash_of("second"));
    for raises in [false, true] {
        let windows = windows_on(Os::Windows);
        windows.root_info(square(0.0, 600.0));
        windows.child_info(square(0.0, 300.0));
        opened_under(&windows, &[(first, ViewportBuilder::default()), (second, ViewportBuilder::default())], None);
        let main_pass = || {
            windows.frame(vec![], vec![], |ui| {
                ui.ctx().show_viewport_deferred(first, ViewportBuilder::default(), |_, _| {});
                ui.ctx().show_viewport_immediate(second, ViewportBuilder::default(), |_, _| {});
            });
        };
        let own_pass = |at: f32, focused: bool, acts: bool| {
            set_input(&windows.ctx, FrameInput::new(RootEnv::new()));
            let own = ViewportInfo { focused: Some(focused), ..square(at, 300.0) };
            let viewports = [(ViewportId::ROOT, square(0.0, 600.0)), (first, own), (second, square(0.0, 300.0))].into_iter().collect();
            let mut output = windows.ctx.run_ui(egui::RawInput { viewport_id: first, viewports, ..egui::RawInput::default() }, |ui| {
                if acts && raises {
                    assert!(WindowHost::of(ui.ctx()).act(second, WindowAction::Raise), "the window is raised");
                } else if acts {
                    for level in [egui::WindowLevel::AlwaysOnBottom, egui::WindowLevel::Normal] {
                        ui.ctx().send_viewport_cmd(ViewportCommand::WindowLevel(level));
                    }
                }
            });
            output.textures_delta.clear();
        };
        let front = || WindowHost::of(&windows.ctx).viewports_under(ViewportId::ROOT, Pos2::new(100.0, 100.0)).first().copied();
        main_pass();
        own_pass(0.0, false, false);
        windows.focus(first);
        own_pass(0.0, true, true);
        assert_eq!(front(), Some(second), "raises the other window: {raises}: after its own pass");
        for _ in 0..2 {
            main_pass();
            assert_eq!(front(), Some(second), "raises the other window: {raises}: after the main window's pass");
        }
        own_pass(10.0, true, false);
        assert_eq!(front(), Some(first), "raises the other window: {raises}: once the user moves it");
    }
}

/// A press in the focused window, and a move of it, ends another window's raise from the focused window's own pass on:
/// what it asks in that pass already sees itself in front.
#[trial]
fn a_press_or_a_move_ends_a_raise_in_the_focused_windows_own_pass() {
    let shell = ShellInfo::default().os(Os::Linux).caps(Caps::native(Os::Linux));
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
    let (first, second) = (ViewportId::from_hash_of("first"), ViewportId::from_hash_of("second"));
    let info = |at: f32, size: f32| {
        let rect = Some(Rect::from_min_size(Pos2::new(at, at), Vec2::splat(size)));
        ViewportInfo { inner_rect: rect, outer_rect: rect, focused: Some(false), ..ViewportInfo::default() }
    };
    windows.root_info(info(0.0, 600.0));
    windows.child_info(info(0.0, 300.0));
    // The front window at a point both cover, as the first window's own pass finds it.
    let front_in_pass = || {
        let front = Cell::new(None);
        windows.frame(vec![], vec![], |ui| {
            for window in [first, second] {
                ui.ctx().show_viewport_immediate(window, ViewportBuilder::default(), |ui, _| {
                    if window == first {
                        front.set(WindowHost::of(ui.ctx()).viewports_under(ViewportId::ROOT, Pos2::new(100.0, 100.0)).first().copied());
                    }
                });
            }
        });
        front.get()
    };
    let raise_second = || {
        assert!(WindowHost::of(&windows.ctx).act(second, WindowAction::Raise), "the window is raised");
        front_in_pass();
        assert_eq!(front_in_pass(), Some(second), "the raised window lies over the focused first one");
    };
    front_in_pass();
    windows.focus(first);
    front_in_pass();
    raise_second();
    windows.send(first, vec![press(Pos2::new(20.0, 20.0)), release(Pos2::new(20.0, 20.0))]);
    assert_eq!(front_in_pass(), Some(first), "in the pass that brings the press");
    raise_second();
    windows.child_info(info(10.0, 300.0));
    assert_eq!(front_in_pass(), Some(first), "in the pass that reports the move");
}

/// A focused window that moves to a display of another scale comes in front of a window raised over it. One whose scale
/// changes while the corner of its frame stays where it is on the desktop does not, though its rects in points, its size
/// and the height of its title bar change.
#[trial]
fn a_focused_window_moved_to_a_display_of_another_scale_ends_a_raise() {
    let shell = ShellInfo::default().os(Os::Linux).caps(Caps::native(Os::Linux));
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
    let (first, second) = (ViewportId::from_hash_of("first"), ViewportId::from_hash_of("second"));
    // The frame's corner is at the pixel `corner` of the desktop, with a title bar 30 points high.
    let info = |corner: f32, size: f32, scale: f32| {
        let outer = Rect::from_min_size(Pos2::new(corner, corner) / scale, Vec2::splat(size));
        let inner = Rect::from_min_max(outer.min + Vec2::new(0.0, 30.0), outer.max);
        ViewportInfo {
            inner_rect: Some(inner),
            outer_rect: Some(outer),
            native_pixels_per_point: Some(scale),
            focused: Some(false),
            ..ViewportInfo::default()
        }
    };
    windows.root_info(info(0.0, 900.0, 1.0));
    windows.child_info(info(40.0, 300.0, 1.0));
    let under = || {
        after_frames(3, || {
            windows.frame(vec![], vec![], |ui| {
                for window in [first, second] {
                    ui.ctx().show_viewport_immediate(window, ViewportBuilder::default(), |_, _| {});
                }
            })
        });
        WindowHost::of(&windows.ctx).viewports_under(ViewportId::ROOT, Pos2::new(200.0, 200.0)).first().copied()
    };
    let raise_second = || {
        assert!(WindowHost::of(&windows.ctx).act(second, WindowAction::Raise), "the window is raised");
        assert_eq!(under(), Some(second), "the raised window lies over the focused first one");
    };
    under();
    windows.focus(first);
    under();
    raise_second();
    // Without the frame, the content's corner alone does not tell a move: the title bar's height follows the scale.
    for (scale, framed) in [(2.0, true), (2.0, false), (1.0, false), (1.0, true)] {
        let placed = info(40.0, 300.0, scale);
        windows.child_info(ViewportInfo { outer_rect: placed.outer_rect.filter(|_| framed), ..placed });
        assert_eq!(under(), Some(second), "the corner stayed at scale {scale} (frame reported: {framed})");
    }
    windows.child_info(info(120.0, 300.0, 2.0));
    assert_eq!(under(), Some(first), "the corner moved with the scale");
    // A maximized window's frame starts 8 points outside its display.
    windows.child_info(info(-8.0, 300.0, 1.0));
    under();
    raise_second();
    windows.child_info(info(-16.0, 300.0, 2.0));
    assert_eq!(under(), Some(second), "only the border around the maximized window grew with the scale");
}

/// On Windows a window raised without the focus brings the windows it owns to the front with it, over the focused main
/// window. On Linux it comes to the front alone.
#[trial]
fn a_raised_window_brings_the_windows_it_owns_on_windows() {
    let (raised, owned) = (ViewportId::from_hash_of("raised"), ViewportId::from_hash_of("owned"));
    for (os, expected) in [(Os::Windows, [owned, raised, ViewportId::ROOT]), (Os::Linux, [raised, ViewportId::ROOT, owned])] {
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())));
        let info = |size: f32, focused: bool| {
            let rect = Some(Rect::from_min_size(Pos2::ZERO, Vec2::splat(size)));
            ViewportInfo { inner_rect: rect, outer_rect: rect, focused: Some(focused), ..ViewportInfo::default() }
        };
        windows.root_info(info(600.0, true));
        windows.child_info(info(300.0, false));
        let under = || {
            after_frames(3, || {
                windows.frame(vec![], vec![], |ui| {
                    ui.ctx().show_viewport_immediate(raised, ViewportBuilder::default(), |_, _| {});
                    ui.ctx().show_viewport_immediate(owned, ViewportBuilder::default().with_owner(raised), |_, _| {});
                })
            });
            WindowHost::of(&windows.ctx).viewports_under(ViewportId::ROOT, Pos2::new(100.0, 100.0))
        };
        assert_eq!(under().first(), Some(&ViewportId::ROOT), "the focused main window lies in front on {os:?}");
        assert!(WindowHost::of(&windows.ctx).act(raised, WindowAction::Raise), "the window is raised on {os:?}");
        assert_eq!(under(), expected, "after the raise on {os:?}");
    }
}

/// A window the app opens with egui itself, larger than the main window and without the focus, lies in front of the main
/// window while it is the one that had the focus last.
#[trial]
fn a_window_opened_with_egui_that_had_the_focus_last_lies_in_front() {
    let windows = Windows::new();
    let other = ViewportId::from_hash_of("other");
    let info = |size: f32, focused: bool| {
        let rect = Some(Rect::from_min_size(Pos2::ZERO, Vec2::splat(size)));
        ViewportInfo { inner_rect: rect, outer_rect: rect, focused: Some(focused), ..ViewportInfo::default() }
    };
    let under = |main_focused: bool, other_focused: bool| {
        windows.root_info(info(300.0, main_focused));
        windows.child_info(info(500.0, other_focused));
        for _ in 0..3 {
            windows.frame(vec![], vec![], |ui| {
                ui.ctx().show_viewport_immediate(other, ViewportBuilder::default(), |_, _| {});
            });
        }
        WindowHost::of(&windows.ctx).viewports_under(ViewportId::ROOT, Pos2::new(100.0, 100.0))
    };
    under(false, true);
    assert_eq!(under(false, false), [other, ViewportId::ROOT], "after the other window had the focus");
    under(true, false);
    assert_eq!(under(false, false), [ViewportId::ROOT, other], "after the main window had the focus");
}

/// The windows under a point of a window are found at each window's own scale: outside macOS a window's points are its
/// physical pixels over that scale. A window that reports no place on the desktop has none under its points.
#[trial]
fn the_windows_under_a_point_of_a_window_are_found_at_their_own_scales() {
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Windows), Arc::new(FakeSystem::new())));
    let at = |rect: Rect, scale: f32, focused: bool| ViewportInfo {
        inner_rect: Some(rect),
        outer_rect: Some(rect),
        native_pixels_per_point: Some(scale),
        focused: Some(focused),
        ..ViewportInfo::default()
    };
    let main = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
    // At 2 pixels per point the window covers the pixels from (500, 200) to (900, 500).
    let child = Rect::from_min_size(Pos2::new(250.0, 100.0), Vec2::new(200.0, 150.0));
    let other = ViewportId::from_hash_of("other");
    let frame = || {
        windows.frame(vec![], vec![], |ui| {
            ui.ctx().show_viewport_immediate(other, ViewportBuilder::default(), |_, _| {});
        })
    };
    windows.root_info(at(main, 1.0, false));
    windows.child_info(at(child, 2.0, true));
    for _ in 0..3 {
        frame();
    }
    let host = WindowHost::of(&windows.ctx);
    assert_eq!(host.viewports_under(ViewportId::ROOT, Pos2::new(700.0, 400.0)), [other, ViewportId::ROOT], "the focused window lies in front");
    assert_eq!(host.viewports_under(ViewportId::ROOT, Pos2::new(300.0, 150.0)), [ViewportId::ROOT], "the other window's pixels start further right");
    assert_eq!(host.viewports_under(other, Pos2::new(100.0, 100.0)), [other, ViewportId::ROOT], "a point of the other window lies over the main one");
    assert_eq!(host.viewports_under(other, Pos2::new(180.0, 20.0)), [other], "past the main window's right edge only the other window lies there");
    windows.root_info(ViewportInfo { focused: Some(false), ..ViewportInfo::default() });
    frame();
    assert!(host.viewports_under(ViewportId::ROOT, Pos2::new(700.0, 400.0)).is_empty(), "the main window reports no place");
}

/// Of overlapping windows none of which had the focus, the smallest on the desktop lies in front. A window's size in its
/// own points does not tell: the main window has fewer points here and covers more pixels.
#[trial]
fn the_smallest_of_overlapping_windows_is_found_in_pixels() {
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Windows), Arc::new(FakeSystem::new())));
    let at = |size: Vec2, scale: f32| {
        let rect = Some(Rect::from_min_size(Pos2::ZERO, size));
        ViewportInfo { inner_rect: rect, outer_rect: rect, native_pixels_per_point: Some(scale), focused: Some(false), ..ViewportInfo::default() }
    };
    windows.root_info(at(Vec2::splat(300.0), 2.0));
    windows.child_info(at(Vec2::splat(500.0), 1.0));
    let other = ViewportId::from_hash_of("other");
    for _ in 0..3 {
        windows.frame(vec![], vec![], |ui| {
            ui.ctx().show_viewport_immediate(other, ViewportBuilder::default(), |_, _| {});
        });
    }
    let under = WindowHost::of(&windows.ctx).viewports_under(ViewportId::ROOT, Pos2::new(100.0, 100.0));
    assert_eq!(under, [other, ViewportId::ROOT], "500 pixels wide lies in front of 600 pixels wide");
}

/// On Windows a tool palette's window comes to the front with the main window that owns it, and lies over the main
/// window that has the focus, so a document window that had the focus before lies behind both; one that has the focus
/// lies over both. On Linux a palette stays on top and the other windows come to the front alone.
#[trial]
fn a_window_comes_to_the_front_with_its_owner_on_windows() {
    let (main_window, palette_window, document_window) = ("main", "palette", "document");
    for (os, focused_palette, focused_document) in [
        (Os::Windows, [palette_window, main_window, document_window], [document_window, palette_window, main_window]),
        (Os::Linux, [palette_window, document_window, main_window], [palette_window, document_window, main_window]),
    ] {
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())));
        let size = Vec2::new(400.0, 300.0);
        let info = |min: Pos2, size: Vec2, focused: bool| {
            let rect = Some(Rect::from_min_size(min, size));
            ViewportInfo { inner_rect: rect, outer_rect: rect, focused: Some(focused), ..ViewportInfo::default() }
        };
        let main = |focused: bool| windows.root_info(info(Pos2::ZERO, Vec2::new(1200.0, 800.0), focused));
        main(false);
        let frame = || {
            windows.frame(vec![], vec![], |ui| {
                for (title, spec) in [(palette_window, WindowSpec::tool()), (document_window, WindowSpec::document())] {
                    Palette::new(title, Some(spec)).show(ui, |ui, _| {
                        ui.allocate_exact_size(size, egui::Sense::hover());
                    });
                }
            })
        };
        let first = frame();
        let (palette, document) = (builder_titled(&first, palette_window).0, builder_titled(&first, document_window).0);
        windows.child_info(info(Pos2::new(200.0, 100.0), size, false));
        let under = || {
            for _ in 0..3 {
                frame();
            }
            let shared = windows.facts(palette).outer_rect.expect("the child windows report one place");
            let host = WindowHost::of(&windows.ctx);
            let name = |viewport: ViewportId| match viewport {
                ViewportId::ROOT => main_window,
                viewport if viewport == palette => palette_window,
                viewport => {
                    assert_eq!(viewport, document, "one of the three windows");
                    document_window
                }
            };
            host.viewports_at(shared.center()).into_iter().map(name).collect::<Vec<_>>()
        };
        windows.focus(document);
        assert_eq!(under(), focused_document, "with the focus in the document window on {os:?}");
        windows.focus(palette);
        assert_eq!(under(), focused_palette, "with the focus in the palette on {os:?}");
        windows.focus(ViewportId::ROOT);
        main(true);
        assert_eq!(under(), [palette_window, main_window, document_window], "with the focus in the main window on {os:?}");
    }
}

/// On Windows a tool palette that opens while another app has the focus lies over the main window that owns it, though
/// only the main window had the focus before.
#[trial]
fn a_palette_opened_without_the_focus_lies_over_its_owner_on_windows() {
    let shell = ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows));
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
    let info = |size: f32, focused: bool| {
        let rect = Some(Rect::from_min_size(Pos2::ZERO, Vec2::splat(size)));
        ViewportInfo { inner_rect: rect, outer_rect: rect, focused: Some(focused), ..ViewportInfo::default() }
    };
    let frame = |open: bool| {
        windows.frame(vec![], vec![], |ui| {
            if open {
                Palette::new("palette", Some(WindowSpec::tool())).show(ui, |ui, _| {
                    ui.allocate_exact_size(Vec2::splat(300.0), egui::Sense::hover());
                });
            }
        })
    };
    windows.root_info(info(600.0, true));
    after_frames(3, || frame(false));
    windows.root_info(info(600.0, false));
    windows.child_info(info(300.0, false));
    windows.focus(ViewportId::from_hash_of("another app's window"));
    let palette = builder_titled(&frame(true), "palette").0;
    after_frames(3, || frame(true));
    let under = WindowHost::of(&windows.ctx).viewports_under(ViewportId::ROOT, Pos2::new(100.0, 100.0));
    assert_eq!(under, [palette, ViewportId::ROOT], "the owned palette lies over the main window that had the focus");
}

/// The facts of a window of `size` at the desktop's corner, at scale 1: the search for its X11 window needs its place in
/// pixels.
fn x11_info(size: f32, focused: bool) -> ViewportInfo {
    let rect = Some(Rect::from_min_size(Pos2::ZERO, Vec2::splat(size)));
    ViewportInfo { inner_rect: rect, outer_rect: rect, focused: Some(focused), native_pixels_per_point: Some(1.0), ..ViewportInfo::default() }
}

/// A document window that belongs to the main window, at the palette level.
fn floating_document() -> WindowSpec {
    WindowSpec::document().level(WindowLevel::Palette).owned(true)
}

#[trial]
fn an_owned_x11_tool_window_stays_with_its_owner_when_the_app_loses_focus() {
    let shell = ShellInfo::default().os(Os::Linux).backend(Backend::X11).caps(Caps::native(Os::Linux));
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
    windows.root_info(x11_info(600.0, true));
    windows.child_info(x11_info(300.0, false));
    let settle = || {
        after_frames(8, || {
            windows.frame(vec![], vec![], |ui| {
                Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
            })
        })
    };
    let level = |out: &Out| builder_titled(out, "tool").1.window_level;
    assert_eq!(level(&settle()), Some(egui::WindowLevel::AlwaysOnTop));

    own_windows_on_x11(&windows.ctx);
    assert_eq!(level(&settle()), Some(egui::WindowLevel::AlwaysOnTop));
    windows.root_info(x11_info(600.0, false));
    assert_eq!(level(&settle()), Some(egui::WindowLevel::Normal));
    windows.root_info(x11_info(600.0, true));
    assert_eq!(level(&settle()), Some(egui::WindowLevel::AlwaysOnTop));
}

/// A main window on X11 with ordinary document windows and one titled "floating", which the window manager keeps above
/// the main window once it is marked as belonging to it. All of them overlap.
struct DocumentsOnX11 {
    windows: Windows,
    documents: &'static [&'static str],
    /// The windows by title.
    titled: Vec<(&'static str, ViewportId)>,
}

impl DocumentsOnX11 {
    /// The floating window and `documents`, open and not marked.
    fn open(documents: &'static [&'static str]) -> Self {
        let shell = ShellInfo::default().os(Os::Linux).backend(Backend::X11).caps(Caps::native(Os::Linux));
        let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
        windows.root_info(x11_info(600.0, false));
        windows.child_info(x11_info(300.0, false));
        let mut bed = DocumentsOnX11 { windows, documents, titled: vec![("main", ViewportId::ROOT)] };
        let first = bed.frame();
        bed.titled.extend(documents.iter().chain(&["floating"]).map(|title| (*title, builder_titled(&first, title).0)));
        bed
    }

    fn frame(&self) -> Out {
        self.windows.frame(vec![], vec![], |ui| self.show(ui))
    }

    /// The windows beside the main one.
    fn show(&self, ui: &mut egui::Ui) {
        let ordinary = self.documents.iter().map(|title| (*title, WindowSpec::document()));
        for (title, spec) in ordinary.chain([("floating", floating_document())]) {
            Palette::new(title, Some(spec)).show(ui, |ui, _| {
                ui.allocate_exact_size(Vec2::splat(300.0), egui::Sense::hover());
            });
        }
    }

    fn window(&self, title: &str) -> ViewportId {
        self.titled.iter().find(|(held, _)| *held == title).expect("the window is open").1
    }

    /// Focuses the windows titled `titles`, one after the other.
    fn focus(&self, titles: &[&str]) {
        for title in titles {
            let window = self.window(title);
            self.windows.focus(window);
            self.windows.root_info(x11_info(600.0, window == ViewportId::ROOT));
            after_frames(3, || self.frame());
        }
    }

    /// The window manager takes the marks from now on.
    fn mark(&self) {
        own_windows_on_x11(&self.windows.ctx);
        let out = after_frames(3, || self.frame());
        let level = builder_titled(&out, "floating").1.window_level;
        assert_eq!(level, Some(egui::WindowLevel::Normal), "a marked window stands among the ordinary ones");
    }

    /// The titles of the windows under a point all of them lie at, the topmost first.
    fn under(&self) -> Vec<&'static str> {
        let shared = self.windows.facts(self.window("floating")).outer_rect.expect("the child windows report one place");
        let under = WindowHost::of(&self.windows.ctx).viewports_at(shared.center());
        let title = |viewport: ViewportId| self.titled.iter().find(|(_, held)| *held == viewport).expect("a window of the bed").0;
        under.into_iter().map(title).collect()
    }
}

/// On X11 a floating document window marked as belonging to the main window comes to the front with it and lies over it,
/// whichever of the two takes the focus. An ordinary document window comes to the front alone.
#[trial]
fn a_document_window_marked_on_x11_comes_to_the_front_with_the_main_window() {
    let bed = DocumentsOnX11::open(&["document"]);
    bed.mark();
    bed.focus(&["document"]);
    assert_eq!(bed.under(), ["document", "floating", "main"], "with the focus in the ordinary document window");
    bed.focus(&["floating"]);
    assert_eq!(bed.under(), ["floating", "main", "document"], "with the focus in the floating window");
    bed.focus(&["document", "main"]);
    assert_eq!(bed.under(), ["floating", "main", "document"], "with the focus in the main window");
}

/// The mark on X11 comes some time after the window opened. It moves neither the window in front nor its owner, and a
/// window behind its owner then lies over it.
#[trial]
fn a_mark_on_x11_leaves_the_window_in_front_where_it_is() {
    let bed = DocumentsOnX11::open(&["document"]);
    bed.focus(&["main", "document", "floating"]);
    bed.mark();
    assert_eq!(bed.under(), ["floating", "document", "main"], "the main window stays behind the document window");

    let bed = DocumentsOnX11::open(&["document"]);
    bed.focus(&["floating", "document", "main"]);
    bed.mark();
    assert_eq!(bed.under(), ["floating", "main", "document"], "the marked window lies over the main window in front");
}

/// On X11 a window raised over the focused one, which was marked as belonging to the main window while it had the focus,
/// does not bring the main window in front of the windows between the two.
#[trial]
fn a_raise_over_a_window_marked_on_x11_leaves_its_owner_where_it_is() {
    let bed = DocumentsOnX11::open(&["document", "other"]);
    bed.focus(&["main", "document", "floating"]);
    bed.mark();
    assert!(WindowHost::of(&bed.windows.ctx).act(bed.window("other"), WindowAction::Raise), "the window is raised");
    after_frames(3, || bed.frame());
    assert_eq!(bed.under(), ["other", "floating", "document", "main"], "only the raised window moved");
}

/// On X11 a window that comes forward behind the focused one, which was marked as belonging to the main window while it
/// had the focus, does not bring the main window in front of the windows between the two: a palette that opens, and an
/// ordinary document window that is pressed.
#[trial]
fn a_window_that_comes_behind_one_marked_on_x11_leaves_its_owner_where_it_is() {
    let bed = DocumentsOnX11::open(&["document", "other"]);
    bed.focus(&["main", "other", "document", "floating"]);
    bed.mark();
    let palette = Cell::new(false);
    let frame = || {
        bed.windows.frame(vec![], vec![], |ui| {
            bed.show(ui);
            if palette.get() {
                Palette::new("palette", Some(WindowSpec::tool())).show(ui, |ui, _| {
                    ui.allocate_exact_size(Vec2::splat(300.0), egui::Sense::hover());
                });
            }
        })
    };
    let under = |palette: ViewportId| {
        let shared = Pos2::new(100.0, 100.0);
        let under = WindowHost::of(&bed.windows.ctx).viewports_under(ViewportId::ROOT, shared).into_iter().filter(|window| *window != palette);
        under.map(|window| bed.titled.iter().find(|(_, held)| *held == window).expect("a window of the bed").0).collect::<Vec<_>>()
    };
    assert_eq!(bed.under(), ["floating", "document", "other", "main"], "before");
    // An X server lists a window only once it is open, so the palette is marked as belonging to the main window later.
    bed.windows.child_info(ViewportInfo { native_pixels_per_point: None, ..x11_info(300.0, false) });
    palette.set(true);
    let id = builder_titled(&frame(), "palette").0;
    assert_eq!(under(id), ["floating", "document", "other", "main"], "as the palette opens");
    bed.windows.child_info(x11_info(300.0, false));
    after_frames(2, frame);
    assert_eq!(under(id), ["floating", "document", "other", "main"], "once the palette belongs to the main window");
    let at = Pos2::new(100.0, 100.0);
    bed.windows.send(bed.window("other"), vec![moved(at), press(at), release(at)]);
    after_frames(3, frame);
    assert_eq!(under(id), ["floating", "other", "document", "main"], "once the document window was pressed");
}

/// On X11 a focused document window and one raised over it, which belongs to the main window, stay in front with the main
/// window between them as another window opens behind them.
#[trial]
fn a_raised_window_on_x11_keeps_its_owner_over_the_focused_one_as_another_opens() {
    let bed = DocumentsOnX11::open(&["document"]);
    bed.mark();
    bed.focus(&["document"]);
    assert!(WindowHost::of(&bed.windows.ctx).act(bed.window("floating"), WindowAction::Raise), "the window is raised");
    after_frames(3, || bed.frame());
    assert_eq!(bed.under(), ["floating", "main", "document"], "the raise brings the main window along");
    let open = || {
        bed.windows.frame(vec![], vec![], |ui| {
            bed.show(ui);
            Palette::new("another", Some(WindowSpec::document())).show(ui, |ui, _| {
                ui.allocate_exact_size(Vec2::splat(300.0), egui::Sense::hover());
            });
        })
    };
    let another = builder_titled(&open(), "another").0;
    after_frames(2, open);
    let under = WindowHost::of(&bed.windows.ctx).viewports_under(ViewportId::ROOT, Pos2::new(100.0, 100.0));
    assert_eq!(under, [bed.window("floating"), ViewportId::ROOT, bed.window("document"), another], "the opened one lies behind the others");
}

/// A window kept above the main window lies over it before either had the focus, also where it is the larger one.
#[trial]
fn an_owned_window_larger_than_its_owner_lies_over_it_before_either_had_the_focus() {
    for os in [Os::Windows, Os::Linux] {
        let shell = ShellInfo::default().os(os).backend(Backend::X11).caps(Caps::native(os));
        let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
        if os == Os::Linux {
            own_windows_on_x11(&windows.ctx);
        }
        windows.root_info(x11_info(300.0, false));
        windows.child_info(x11_info(500.0, false));
        windows.focus(ViewportId::from_hash_of("another app's window"));
        let out = after_frames(4, || {
            windows.frame(vec![], vec![], |ui| {
                Palette::new("floating", Some(floating_document())).show(ui, |ui, _| {
                    ui.allocate_exact_size(Vec2::splat(500.0), egui::Sense::hover());
                });
            })
        });
        let floating = builder_titled(&out, "floating").0;
        let under = WindowHost::of(&windows.ctx).viewports_under(ViewportId::ROOT, Pos2::new(100.0, 100.0));
        assert_eq!(under, [floating, ViewportId::ROOT], "on {os:?}");
    }
}

/// Of two windows kept above one smaller main window, the smaller lies in front before any of the three had the focus.
#[trial]
fn the_smaller_of_two_windows_over_one_owner_lies_in_front_before_either_had_the_focus() {
    // Each of the two windows is the smaller one once, so no other order between them passes.
    for (left, right, smaller) in [(400.0, 500.0, "left"), (500.0, 400.0, "right")] {
        let shell = ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows));
        let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
        windows.root_info(x11_info(300.0, false));
        windows.focus(ViewportId::from_hash_of("another app's window"));
        let out = after_frames(4, || {
            windows.frame(vec![], vec![], |ui| {
                for (title, size) in [("left", left), ("right", right)] {
                    // The window's own pass reads the facts given here.
                    windows.child_info(x11_info(size, false));
                    Palette::new(title, Some(floating_document())).show(ui, |ui, _| {
                        ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
                    });
                }
            })
        });
        let under = WindowHost::of(&windows.ctx).viewports_under(ViewportId::ROOT, Pos2::new(100.0, 100.0));
        assert_eq!(under.len(), 3, "all three windows lie there");
        assert_eq!(under[0], builder_titled(&out, smaller).0, "the smaller window of {left} and {right}");
        assert_eq!(under[2], ViewportId::ROOT, "the main window lies behind both");
    }
}

/// Of overlapping windows the one at the highest level the window system has them at lies in front, whatever sets the
/// level: a focused document window that stays on top lies over an unfocused palette at the same level, and a main window
/// that stays on top lies over a focused document. On Windows a palette stays over the main window that owns it, and on
/// Linux the palette of an app without the focus lies behind its other windows. A main window given the palette level
/// keeps the level it was sent when the app loses the focus.
#[trial]
fn a_window_that_stays_on_top_lies_over_the_ordinary_windows() {
    let (main_window, palette_window, document_window) = ("main", "palette", "document");
    let cases = [
        (Os::Linux, WindowLevel::Normal, WindowLevel::AlwaysOnTop, true, [document_window, palette_window, main_window]),
        (Os::Windows, WindowLevel::AlwaysOnTop, WindowLevel::Normal, true, [palette_window, main_window, document_window]),
        (Os::Linux, WindowLevel::Normal, WindowLevel::Normal, false, [document_window, main_window, palette_window]),
        (Os::Linux, WindowLevel::Palette, WindowLevel::Normal, false, [main_window, document_window, palette_window]),
    ];
    for (os, main_level, document_level, active, expected) in cases {
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())));
        let size = Vec2::new(400.0, 300.0);
        let info = |min: Pos2, size: Vec2| {
            let rect = Some(Rect::from_min_size(min, size));
            ViewportInfo { inner_rect: rect, outer_rect: rect, focused: Some(false), ..ViewportInfo::default() }
        };
        windows.root_info(info(Pos2::ZERO, Vec2::new(1200.0, 800.0)));
        let frame = || {
            windows.frame(vec![], vec![], |ui| {
                for (title, spec) in [(palette_window, WindowSpec::tool()), (document_window, WindowSpec::document().level(document_level))] {
                    Palette::new(title, Some(spec)).show(ui, |ui, _| {
                        ui.allocate_exact_size(size, egui::Sense::hover());
                    });
                }
            })
        };
        let first = frame();
        let (palette, document) = (builder_titled(&first, palette_window).0, builder_titled(&first, document_window).0);
        windows.child_info(info(Pos2::new(200.0, 100.0), size));
        windows.focus(palette);
        after_frames(3, frame);
        windows.focus(document);
        after_frames(3, frame);
        let host = WindowHost::of(&windows.ctx);
        assert!(host.act(ViewportId::ROOT, WindowAction::SetLevel(main_level)), "the main window takes its level on {os:?}");
        after_frames(3, frame);
        if !active {
            windows.focus(ViewportId::from_hash_of("another app's window"));
            after_frames(3, frame);
        }
        let shared = windows.facts(palette).outer_rect.expect("the child windows report one place");
        let name = |viewport: ViewportId| match viewport {
            ViewportId::ROOT => main_window,
            viewport if viewport == palette => palette_window,
            viewport => {
                assert_eq!(viewport, document, "one of the three windows");
                document_window
            }
        };
        let under: Vec<_> = host.viewports_at(shared.center()).into_iter().map(name).collect();
        assert_eq!(under, expected, "{os:?}, the main window {main_level:?}, the document {document_level:?}, the app active: {active}");
        assert_eq!(host.covered_at(document, Pos2::new(100.0, 100.0)), expected[0] != document_window, "the document's point is covered on {os:?}");
    }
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

/// A chord lets go of its modifiers with its key, as a quick real chord does: chords sent one after another take no
/// more frames than plain keys, so a client pacing a frame pair per key (journeys' repeated Ctrl+Z) sees each one run
/// before the next and none left queued.
#[trial]
fn an_injected_chord_takes_as_many_frames_as_a_plain_key() {
    let windows = Windows::new();
    let host = WindowHost::of(&windows.ctx);
    let (presses, modifier_left) = (Cell::new(0), Cell::new(false));
    let frames = |count| {
        for _ in 0..count {
            windows.frame(vec![], vec![], |ui| {
                ui.ctx().input(|input| {
                    presses.set(
                        presses.get()
                            + input.events.iter().filter(|event| matches!(event, Event::Key { key: egui::Key::Z, pressed: true, .. })).count(),
                    );
                    modifier_left.set(input.modifiers.command);
                });
            });
        }
    };
    frames(1);
    host.inject_key(ViewportId::ROOT, Key::Z, Mods::NONE, false);
    frames(2);
    assert_eq!(presses.get(), 1);
    assert!(host.injected_idle(), "a plain key takes a frame pair");
    for round in 1..=3 {
        host.inject_key(ViewportId::ROOT, Key::Z, Mods::CMD, false);
        frames(2);
        assert_eq!(presses.get(), 1 + round, "each chord runs in its own frame pair");
        assert!(host.injected_idle(), "nothing of the chord is left queued");
    }
    assert!(!modifier_left.get(), "the chord's modifier is let go");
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
    let editor = named_id("child_editor");
    let focus = Cell::new(None);
    let editor_focused = Cell::new(false);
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
                widget(cui, editor);
                register_stop(&ctx, Stop::new(editor, KeyUse::of(Input::Editor).with_chrome_key(true)));
                if let Some(id) = focus.take() {
                    craft_ui::runtime::focus::request(&ctx, FocusTarget::Id(id));
                }
                editor_focused.set(craft_ui::runtime::focus::has(&ctx, editor));
                copied.set((root_copy, intents_of(&ctx, Some(field), false).take(copy.clone())));
            });
        });
    };
    let focused = |on| ViewportInfo { focused: Some(on), ..ViewportInfo::default() };
    windows.root_info(focused(false));
    windows.child_info(focused(true));
    assert!(!host.focused(child()), "a window that has run no pass has no focus");
    for _ in 0..2 {
        frame();
    }
    assert_eq!(host.key_window(), child(), "the focused child window has the keys");
    assert!(host.focused(child()) && !host.focused(ViewportId::ROOT), "the focus is told without a window position");
    assert!(!host.typing(), "nothing is focused in it yet");
    focus.set(Some(field));
    for _ in 0..3 {
        frame();
    }
    assert!(host.typing(), "the child's text field has the keys");

    host.key_equivalent(host.key_window(), KeyEquivalent::Copy);
    frame();
    assert_eq!(copied.get(), (false, true), "the key equivalent reaches the child's field only");

    focus.set(Some(editor));
    for _ in 0..3 {
        frame();
    }
    assert_eq!(host.key_window(), child(), "the child's editor still has the keys");
    assert!(editor_focused.get(), "the document editor owns focus");
    assert!(!host.typing(), "the document editor does not take the text field's shortcut routing");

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

/// The web tells the page's focus in the input and not in the window's facts: a page without the keys is not focused,
/// and a memoized view that read the focus runs again when it changes.
#[trial]
fn a_window_that_does_not_tell_its_focus_has_the_focus_of_its_input() {
    use craft_ui::contract::MemoProps;
    use craft_ui::runtime::frame::{FrameInput, set_input};

    #[derive(MemoProps)]
    struct FocusReader;

    fn read_focus(_: &mut FocusReader, ui: &mut egui::Ui) -> bool {
        let _ = ui.allocate_space(Vec2::new(12.0, 10.0));
        WindowHost::of(ui.ctx()).focused(ViewportId::ROOT)
    }

    let frames = Frames::new();
    let read = |focused: bool| {
        set_input(&frames.ctx, FrameInput::new(RootEnv::default()));
        let input = egui::RawInput { focused, ..egui::RawInput::default() };
        let mut seen = None;
        let show = |ui: &mut egui::Ui| seen = MemoView::new("focus-reader", FocusReader, read_focus).show(ui);
        frames.ctx.run_ui(input, show).drop_without_applying_deltas();
        (WindowHost::of(&frames.ctx).focused(ViewportId::ROOT), seen)
    };
    for _ in 0..4 {
        assert_eq!(read(true), (true, Some(true)), "the page has the focus");
    }
    let replayed = |run: &MemoRun| *run == MemoRun::Replayed;
    assert!(last_frame_memo_runs(&frames.ctx).iter().any(|(_, _, run)| replayed(run)), "the view replays while the focus stays");
    assert_eq!(read(false), (false, Some(false)), "the page lost the focus");
}

/// The root's input lists a new window, with its focus, before the window runs its first pass.
#[trial]
fn a_window_listed_before_its_first_pass_is_not_focused() {
    use craft_ui::runtime::frame::{FrameInput, set_input};

    let frames = Frames::new();
    let host = WindowHost::of(&frames.ctx);
    let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0));
    let mut input = egui::RawInput::default();
    input.viewports.entry(ViewportId::ROOT).or_default().focused = Some(false);
    input.viewports.insert(child(), ViewportInfo { focused: Some(true), inner_rect: Some(rect), ..ViewportInfo::default() });
    for _ in 0..2 {
        set_input(&frames.ctx, FrameInput::new(RootEnv::default()));
        frames.ctx.run_ui(input.clone(), |_| {}).drop_without_applying_deltas();
    }
    assert!(host.facts(child()).is_some_and(|facts| facts.focused), "the root's input lists the window as focused");
    assert!(!host.focused(child()), "the window has run no pass");
}

/// The focus a window's own pass read stands until its next pass, though the root's input still lists the window without
/// it.
#[trial]
fn a_late_listing_does_not_take_a_windows_focus_away() {
    let windows = Windows::new();
    let host = WindowHost::of(&windows.ctx);
    let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0));
    let info = |on| ViewportInfo { focused: Some(on), inner_rect: Some(rect), ..ViewportInfo::default() };
    windows.root_info(info(false));
    windows.child_info(info(true));
    windows.child_listed(Some(info(false)));
    let mut before_the_child = (None, false);
    for _ in 0..3 {
        windows.frame(vec![], vec![], |ui| {
            before_the_child = (host.facts(child()).map(|facts| facts.focused), host.focused(child()));
            ui.ctx().show_viewport_immediate(child(), ViewportBuilder::default(), |_, _| {});
        });
    }
    assert_eq!(before_the_child, (Some(false), true), "the root lists the window without the focus its last pass had");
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

/// A root window on a system whose key state the trial sets, with the key events egui got.
struct HeldKeys {
    system: Arc<FakeSystem>,
    windows: Windows,
    /// Shows a modal layer in another window, which blocks the root.
    modal: Cell<bool>,
    /// Discards the first pass of the next frame, so egui runs it again.
    discard: Cell<bool>,
    /// The keys down in egui and in the key stage after the last frame.
    egui: RefCell<Vec<egui::Key>>,
    stage: RefCell<Vec<Key>>,
    /// The key releases egui got, by typed key.
    releases: RefCell<Vec<egui::Key>>,
}

impl HeldKeys {
    fn new() -> HeldKeys {
        let system = Arc::new(FakeSystem::new());
        let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
        let keys = HeldKeys {
            system,
            windows,
            modal: Cell::default(),
            discard: Cell::default(),
            egui: RefCell::default(),
            stage: RefCell::default(),
            releases: RefCell::default(),
        };
        keys.frame(vec![]);
        keys
    }

    /// Runs a frame and returns the delay of the window's next pass.
    fn frame(&self, events: Vec<Event>) -> std::time::Duration {
        let show = |ui: &mut egui::Ui| {
            *self.stage.borrow_mut() = craft_ui::runtime::keys::held(ui.ctx());
            ui.ctx().input(|input| {
                *self.egui.borrow_mut() = input.keys_down.iter().copied().collect();
                self.releases.borrow_mut().extend(input.raw.events.iter().filter_map(|event| match event {
                    Event::Key { key, pressed: false, .. } => Some(*key),
                    _ => None,
                }));
            });
            if self.modal.get() {
                ui.ctx().show_viewport_immediate(child(), ViewportBuilder::default(), |cui, _| {
                    let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                    Modal { common: Common::new(), props }.id_salt("modal").show(cui, |_, _| {});
                });
            }
            if self.discard.take() {
                craft_ui::runtime::frame::discard_pass(ui.ctx(), "the trial runs the pass again");
            }
        };
        self.windows.frame(events, vec![], show).root_repaint
    }

    /// Runs `count` frames with no events and returns the delay of the window's next pass.
    fn quiet(&self, count: usize) -> std::time::Duration {
        (0..count).map(|_| self.frame(vec![])).last().unwrap_or_default()
    }

    /// Presses `key` while the system reports `keys` down.
    fn press(&self, key: egui::Key, keys: &[&str]) {
        self.system.set_keys_held(Some(keys));
        self.frame(vec![key_press(key, egui::Modifiers::NONE)]);
    }

    /// Whether `key` is down, the same in egui and in the key stage.
    fn down(&self, key: egui::Key) -> bool {
        let egui = self.egui.borrow().contains(&key);
        let stage = self.stage.borrow().iter().any(|held| held.to_egui() == key);
        assert_eq!(egui, stage, "egui and the key stage hold the same keys");
        egui
    }
}

fn key_release(key: egui::Key) -> Event {
    craft_ui::testing::focus::key_release(key, egui::Modifiers::NONE)
}

/// A held Space whose release the window never receives is let go once, after the system reports it up in two quiet
/// frames in a row. The window asks for passes while the key is held, so an idle window reads it.
#[trial]
fn a_key_whose_release_is_lost_is_let_go() {
    let keys = HeldKeys::new();
    let poll = std::time::Duration::from_millis(100);
    assert!(keys.quiet(3) > poll, "no key is held: no pass is asked for");
    keys.press(egui::Key::Space, &["Space"]);
    assert!(keys.quiet(4) <= poll, "a held key is read again in an idle window");
    assert!(keys.down(egui::Key::Space), "the system reports Space down");

    keys.system.set_keys_held(Some(&[]));
    keys.quiet(1);
    keys.system.set_keys_held(Some(&["Space"]));
    keys.quiet(1);
    keys.system.set_keys_held(Some(&[]));
    keys.quiet(2);
    assert!(keys.down(egui::Key::Space), "a report of the key down starts the count over");
    keys.quiet(1);
    assert!(!keys.down(egui::Key::Space), "two reports in a row let Space go");
    assert!(keys.quiet(4) > poll, "no key is held any more");
    assert_eq!(*keys.releases.borrow(), [egui::Key::Space], "one release");

    // The real release arrives after all and finds no held key. The next press is a hold of its own.
    keys.frame(vec![key_release(egui::Key::Space)]);
    assert!(!keys.down(egui::Key::Space));
    keys.releases.borrow_mut().clear();
    keys.press(egui::Key::Space, &["Space"]);
    keys.quiet(3);
    assert!(keys.down(egui::Key::Space));
    keys.system.set_keys_held(Some(&[]));
    keys.quiet(1);
    keys.frame(vec![key_release(egui::Key::Space)]);
    keys.quiet(4);
    assert!(!keys.down(egui::Key::Space));
    assert_eq!(*keys.releases.borrow(), [egui::Key::Space], "a release that arrives before the second report is the only one");
}

/// Of two held keys the one the system reports up is let go, by its place on the keyboard: a German layout types Z
/// with the key at the US Y place.
#[trial]
fn a_lost_release_lets_go_of_its_own_key() {
    let keys = HeldKeys::new();
    let press = |key, physical| Event::Key { key, physical_key: Some(physical), pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    keys.system.set_keys_held(Some(&["Y", "Space"]));
    keys.frame(vec![press(egui::Key::Z, egui::Key::Y), press(egui::Key::Space, egui::Key::Space)]);
    keys.quiet(1);
    keys.system.set_keys_held(Some(&["Space"]));
    keys.quiet(4);
    assert_eq!(*keys.egui.borrow(), [egui::Key::Space]);
    assert_eq!(*keys.stage.borrow(), [Key::Space]);
    assert_eq!(*keys.releases.borrow(), [egui::Key::Z], "the release names the key as it was typed");
}

/// A frame with a key event says nothing about a lost release: the count starts over in it, so a key let go and
/// pressed again at once stays down, and a release on its way arrives first.
#[trial]
fn a_key_event_starts_the_lost_release_count_over() {
    let keys = HeldKeys::new();
    keys.press(egui::Key::Space, &["Space"]);
    keys.quiet(1);
    keys.system.set_keys_held(Some(&[]));
    for _ in 0..3 {
        keys.quiet(1);
        keys.frame(vec![key_press(egui::Key::A, egui::Modifiers::NONE), key_release(egui::Key::A)]);
    }
    assert!(keys.down(egui::Key::Space), "no two quiet frames in a row");

    keys.quiet(1);
    keys.system.set_keys_held(Some(&["Space"]));
    keys.frame(vec![key_release(egui::Key::Space), key_press(egui::Key::Space, egui::Modifiers::NONE)]);
    keys.quiet(4);
    assert!(keys.down(egui::Key::Space), "Space is pressed again");
    assert_eq!(keys.releases.borrow().iter().filter(|key| **key == egui::Key::Space).count(), 1, "only its own release");

    // The release found in one frame leads the next one, so a press that arrives in it is a new hold.
    keys.system.set_keys_held(Some(&[]));
    keys.quiet(2);
    keys.press(egui::Key::Space, &["Space"]);
    keys.quiet(4);
    assert!(keys.down(egui::Key::Space), "the release goes before the new press");
}

/// A frame egui runs twice, its first pass discarded, counts once: a quiet one moves the count on by one frame, and the
/// rerun of a frame with a key event does not start a count of its own.
#[trial]
fn a_discarded_pass_counts_no_second_frame() {
    for key_event in [false, true] {
        let keys = HeldKeys::new();
        keys.press(egui::Key::Space, &["Space"]);
        keys.quiet(1);
        keys.system.set_keys_held(Some(&[]));
        keys.discard.set(true);
        if key_event {
            keys.frame(vec![key_press(egui::Key::A, egui::Modifiers::NONE), key_release(egui::Key::A)]);
            keys.quiet(1);
        } else {
            keys.quiet(1);
        }
        // The second quiet frame finds the key up again; its release leads the frame after.
        keys.quiet(1);
        assert!(keys.down(egui::Key::Space), "key event: {key_event}: the release waits for the second quiet frame");
        keys.quiet(1);
        assert!(!keys.down(egui::Key::Space), "key event: {key_event}: Space is let go after two quiet frames");
    }
}

/// Losing the focus lets every key go as before, with no release of the runtime's own after it.
#[trial]
fn a_focus_loss_ends_the_count_of_a_lost_release() {
    let keys = HeldKeys::new();
    keys.press(egui::Key::Space, &["Space"]);
    keys.quiet(1);
    keys.system.set_keys_held(Some(&[]));
    keys.quiet(1);
    keys.frame(vec![Event::WindowFocused(false)]);
    assert!(keys.stage.borrow().is_empty());
    keys.frame(vec![Event::WindowFocused(true)]);
    keys.quiet(4);
    assert!(!keys.down(egui::Key::Space));
    assert!(keys.releases.borrow().is_empty());
}

/// Nothing is let go where the system does not tell, where it reports a key up from its press on (it may not let the
/// app read keys), or where a test or script holds the key or the window's input is dropped.
#[trial]
fn a_key_the_system_does_not_answer_for_stays_down() {
    use craft_ui::runtime::frame::WindowInput;

    for answer in [None, Some(&[][..])] {
        let keys = HeldKeys::new();
        keys.system.set_keys_held(answer);
        keys.frame(vec![key_press(egui::Key::Space, egui::Modifiers::NONE)]);
        assert!(keys.quiet(6) > std::time::Duration::from_millis(100), "{answer:?}: no pass is asked for");
        assert!(keys.down(egui::Key::Space), "{answer:?}");
    }

    let keys = HeldKeys::new();
    keys.system.set_keys_held(Some(&["Space"]));
    WindowHost::of(&keys.windows.ctx).inject_key(ViewportId::ROOT, Key::Space, Mods::NONE, true);
    keys.quiet(4);
    keys.system.set_keys_held(Some(&[]));
    keys.quiet(6);
    assert!(keys.down(egui::Key::Space), "injected input holds Space");

    let keys = HeldKeys::new();
    keys.press(egui::Key::Space, &["Space"]);
    keys.windows.window_input(WindowInput::Dropped);
    keys.system.set_keys_held(Some(&[]));
    keys.quiet(6);
    assert!(keys.down(egui::Key::Space), "the window's input is dropped");
    keys.windows.window_input(WindowInput::Live);
    keys.quiet(4);
    assert!(!keys.down(egui::Key::Space), "a release dropped with the input is found once input is live again");
}

/// Under a modal layer in another window a key's release, a real one or a lost one, still lets the key go in egui and
/// in the key stage.
#[trial]
fn a_key_is_let_go_under_a_modal_elsewhere() {
    for lost in [false, true] {
        let keys = HeldKeys::new();
        keys.press(egui::Key::Space, &["Space"]);
        keys.modal.set(true);
        keys.quiet(2);
        assert!(keys.down(egui::Key::Space));
        keys.system.set_keys_held(Some(&[]));
        if lost {
            keys.quiet(3);
        } else {
            keys.frame(vec![key_release(egui::Key::Space)]);
        }
        assert!(!keys.down(egui::Key::Space), "lost: {lost}");
        keys.modal.set(false);
        keys.quiet(4);
        assert!(!keys.down(egui::Key::Space), "lost: {lost}");
        assert_eq!(*keys.releases.borrow(), [egui::Key::Space], "lost: {lost}");
    }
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

/// What the dialog of a [`DialogOverPalette`] shows besides its button.
#[derive(Clone, Copy, PartialEq)]
enum Within {
    Nothing,
    /// A menu whose row says "Item".
    Menu,
    /// A dialog that says "Second", opened from the dialog's body.
    Dialog,
    /// The same dialog opened from the window, before the first one's body runs.
    DialogBeside,
    /// The menu at half opacity.
    TranslucentMenu,
    /// A floating layer whose text says "Item", at the menu's place.
    Floating,
    /// The floating layer at another place in the window's points.
    FloatingAt(Rect),
    /// The floating layer with a paint callback made anew in each pass.
    Painted,
}

/// A dialog in a layer of a window that owns a palette window, on Windows unless a trial says otherwise.
struct DialogOverPalette {
    windows: Windows,
    tool: WindowSpec,
    /// Whether a document window holds both, instead of the main window.
    in_document: bool,
    /// The dialog, with its place in its window's points.
    dialog: RefCell<Option<Overlay>>,
    within: Cell<Within>,
    /// The layer the palette shows, which says "Popup".
    popup: RefCell<Option<Overlay>>,
    /// Whether another window shows a modal opened after the dialog.
    elsewhere: Cell<bool>,
    /// Whether a second palette, at the first one's place, shows.
    late: Cell<bool>,
    /// Whether the window with the dialog also shows a modeless dialog window and a popover, which says "Popover", over
    /// the palette.
    beside_dialog: Cell<bool>,
    /// Where a memoized view shows a dialog, which says "Dialog" too.
    memo: Cell<Option<Pos2>>,
    focused: Cell<bool>,
    placed: Cell<bool>,
    /// What the main window gets in the next frame.
    events: RefCell<Vec<Event>>,
    button: RefCell<Seen>,
    tool_button: RefCell<Seen>,
    /// The button events the window with the dialog received.
    buttons: RefCell<Vec<bool>>,
    /// Whether the palette shows, by the commands sent to it.
    shown: Cell<bool>,
    tool_window: Cell<Option<ViewportId>>,
}

impl DialogOverPalette {
    /// Where the content of the window with the dialog starts on the desktop. A document window has it left of and above
    /// the corner its palette opens in.
    fn origin(&self) -> Vec2 {
        if self.in_document { Vec2::new(-60.0, -40.0) } else { Vec2::new(150.0, 90.0) }
    }

    fn new(in_document: bool) -> Self {
        Self::with(Os::Windows, WindowSpec::tool(), in_document)
    }

    /// The palette over the top left of its owner, with the dialog closed.
    fn with(os: Os, tool: WindowSpec, in_document: bool) -> Self {
        let shell = ShellInfo::default().os(os).backend(Backend::X11).caps(Caps::native(os));
        let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
        windows.root_env(RootEnv::default().motion(craft_behavior::MotionMode::Off));
        let bed = DialogOverPalette {
            windows,
            tool,
            in_document,
            dialog: RefCell::new(None),
            within: Cell::new(Within::Nothing),
            popup: RefCell::new(None),
            elsewhere: Cell::new(false),
            late: Cell::new(false),
            beside_dialog: Cell::new(false),
            memo: Cell::new(None),
            focused: Cell::new(true),
            placed: Cell::new(true),
            events: RefCell::default(),
            button: RefCell::default(),
            tool_button: RefCell::default(),
            buttons: RefCell::default(),
            shown: Cell::new(true),
            tool_window: Cell::new(None),
        };
        bed.settle();
        bed
    }

    /// A dialog across the palette's edge.
    fn over(&self) -> Overlay {
        self.over_with(Overlay::modal())
    }

    /// `overlay` across the palette's edge.
    fn over_with(&self, overlay: Overlay) -> Overlay {
        let palette = self.tool_window.get().and_then(|tool| self.windows.facts(tool).outer_rect);
        let Some(palette) = palette else { panic!("the palette has a place") };
        overlay.placed(Rect::from_min_size(palette.center() - self.origin(), Vec2::new(200.0, 150.0)))
    }

    /// A dialog that no palette covers.
    fn beside() -> Overlay {
        Overlay::modal().placed(Rect::from_min_size(Pos2::new(500.0, 400.0), Vec2::new(200.0, 150.0)))
    }

    fn open(&self, dialog: Overlay) -> Out {
        *self.dialog.borrow_mut() = Some(dialog);
        self.settle()
    }

    fn close(&self) -> Out {
        *self.dialog.borrow_mut() = None;
        self.settle()
    }

    fn settle(&self) -> Out {
        after_frames(8, || self.frame())
    }

    /// The contents of the window that owns the palette.
    fn contents(&self, ui: &mut egui::Ui) {
        ui.ctx().input(|input| {
            let button = |event: &Event| if let Event::PointerButton { pressed, .. } = event { Some(*pressed) } else { None };
            self.buttons.borrow_mut().extend(input.events.iter().filter_map(button));
        });
        Palette::new("tool", Some(self.tool.clone())).show(ui, |ui, _| {
            Probe::new(&self.tool_button).sense(Sense::CLICK).show(ui);
            if let Some(popup) = self.popup.borrow().clone() {
                let props = ContainerProps::new().mount(Mount::Layer(layer_at_the_menu(popup.dismiss(Dismiss::new().modal(false)))));
                Modal { common: Common::new(), props }.id_salt("popup").show(ui, |ui, _| _ = ui.label("Popup"));
            }
        });
        if self.late.get() {
            Palette::new("late", Some(self.tool.clone())).show(ui, |_, _| {});
        }
        if self.beside_dialog.get() {
            Palette::new("modeless", Some(WindowSpec::dialog())).show(ui, |_, _| {});
            let props = ContainerProps::new().mount(Mount::Layer(self.over_with(Overlay::popover().dismiss(Dismiss::new().modal(false)))));
            Modal { common: Common::new(), props }.id_salt("popover").show(ui, |ui, _| _ = ui.label("Popover"));
        }
        if let Some(at) = self.memo.get() {
            _ = craft_ui::contract::MemoView::new("dialog view", DialogAt { x: at.x, y: at.y }, dialog_at).show(ui);
        }
        let Some(dialog) = self.dialog.borrow().clone() else { return };
        let second = |ui: &mut egui::Ui| {
            let props = ContainerProps::new().mount(Mount::Layer(self.over()));
            Modal { common: Common::new(), props }.id_salt("second").show(ui, |ui, _| _ = ui.label("Second"));
        };
        if self.within.get() == Within::DialogBeside {
            second(ui);
        }
        let props = ContainerProps::new().mount(Mount::Layer(dialog));
        Modal { common: Common::new(), props }.id_salt("dialog").show(ui, |ui, _| {
            ui.label("Dialog");
            Probe::new(&self.button).sense(Sense::CLICK).show(ui);
            let within = self.within.get();
            let overlay = match within {
                Within::Menu => Overlay::menu(),
                Within::TranslucentMenu => {
                    let mut menu = Overlay::menu();
                    menu.opacity = 0.5;
                    menu
                }
                Within::Floating | Within::FloatingAt(_) | Within::Painted => Overlay::floating().modeless(),
                Within::Dialog => return second(ui),
                Within::Nothing | Within::DialogBeside => return,
            };
            let overlay = if let Within::FloatingAt(rect) = within { overlay.placed(rect) } else { layer_at_the_menu(overlay) };
            let props = ContainerProps::new().mount(Mount::Layer(overlay));
            Modal { common: Common::new(), props }.id_salt("menu").show(ui, |ui, _| {
                let rect = ui.label("Item").rect;
                if within == Within::Painted {
                    ui.painter().add(egui::PaintCallback { rect, callback: Arc::new(()) });
                }
            });
        });
    }

    fn frame(&self) -> Out {
        let window = Rect::from_min_size(Pos2::ZERO + self.origin(), Vec2::new(800.0, 600.0));
        let window = self.placed.get().then_some(window);
        let facts = |focused, place: Option<Rect>| ViewportInfo {
            focused: Some(focused && self.focused.get()),
            inner_rect: place,
            outer_rect: place,
            ..ViewportInfo::default()
        };
        self.windows.root_info(facts(!self.in_document, window));
        let palette = Rect::from_min_size(Pos2::ZERO + self.origin(), Vec2::splat(300.0));
        self.windows.child_info(if self.in_document { facts(true, window) } else { facts(false, Some(palette)) });
        let out = self.windows.frame(self.events.take(), vec![], |ui| {
            if self.in_document {
                Palette::new("document", Some(WindowSpec::document())).show(ui, |ui, _| self.contents(ui));
            } else {
                self.contents(ui);
            }
            if self.elsewhere.get() {
                Palette::new("other", Some(WindowSpec::document())).show(ui, |ui, _| {
                    let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                    Modal { common: Common::new(), props }.id_salt("newer").show(ui, |_, _| {});
                });
            }
        });
        let tool = self.palette_in(&out);
        self.tool_window.set(Some(tool));
        if let Some(shown) = visibility_commands(&out, tool).last() {
            self.shown.set(shown);
        }
        out
    }

    fn palette_in(&self, out: &Out) -> ViewportId {
        builder_titled(out, "tool").0
    }

    /// The window that holds the dialog's layer.
    fn owner_in(&self, out: &Out) -> ViewportId {
        if self.in_document { builder_titled(out, "document").0 } else { ViewportId::ROOT }
    }

    /// The first window above the palettes that paints `text` in `out`.
    fn lifted(&self, out: &Out, text: &str) -> Option<ViewportId> {
        self.lifted_all(out, text).first().copied()
    }

    /// The windows above the palettes that paint `text` in `out`.
    fn lifted_all(&self, out: &Out, text: &str) -> Vec<ViewportId> {
        let inline = [self.owner_in(out), self.palette_in(out)];
        let paints = |(id, texts): &&(ViewportId, Vec<_>)| {
            !inline.contains(id) && texts.iter().any(|painted: &craft_ui_test_kit::windows::PaintedText| painted.text == text)
        };
        out.texts.iter().filter(paints).map(|(id, _)| *id).collect()
    }

    /// The lifted window's point over the middle of the dialog's button.
    fn button_in(&self, window: ViewportId) -> Pos2 {
        self.button.borrow().rect.center() + self.origin() - self.place(window)
    }

    /// Where the content of a child window starts on the desktop.
    fn place(&self, window: ViewportId) -> Vec2 {
        let Some(place) = self.windows.facts(window).inner_rect else { panic!("the window has a place") };
        place.min.to_vec2()
    }
}

/// A palette beside a dialog in a layer of the window that owns the palette stays shown on Windows, in the frame the
/// dialog opens and after, for a dialog of the main window and of a document window.
#[trial]
fn a_windows_palette_stays_shown_beside_its_owners_dialog() {
    for in_document in [false, true] {
        let bed = DialogOverPalette::new(in_document);
        *bed.dialog.borrow_mut() = Some(DialogOverPalette::beside());
        for _ in 0..8 {
            let out = bed.frame();
            assert!(bed.shown.get(), "in a document {in_document}: the palette stays shown");
            assert_eq!(bed.lifted(&out, "Dialog"), None, "in a document {in_document}: the dialog that nothing covers stays in its window");
        }
        bed.close();
        assert!(bed.shown.get(), "in a document {in_document}: the palette stays when the dialog closes");
    }
}

/// A dialog that lies over a palette its window owns shows in a window in front of the palette, at its place on the
/// desktop, and the palette stays shown behind it. A click in that window reaches the dialog's button.
#[trial]
fn a_windows_dialog_shows_in_front_of_a_palette_its_window_owns() {
    for in_document in [false, true] {
        let bed = DialogOverPalette::new(in_document);
        bed.dialog.replace(Some(bed.over()));
        for _ in 0..8 {
            bed.frame();
            assert!(bed.shown.get(), "in a document {in_document}: the palette stays shown from the first frame");
        }
        let out = bed.frame();
        let Some(window) = bed.lifted(&out, "Dialog") else { panic!("in a document {in_document}: the dialog shows above the palette") };
        assert!(bed.windows.in_front(window, bed.palette_in(&out)), "in a document {in_document}: the dialog is in front");
        let at = |id: ViewportId| texts_of(&out, id).into_iter().find(|(text, _)| text == "Dialog").map(|(_, at)| at);
        let (Some(inside), Some(inline)) = (at(window), at(bed.owner_in(&out))) else {
            panic!("in a document {in_document}: both windows paint the dialog")
        };
        assert_eq!(inside + bed.place(window), inline + bed.origin(), "in a document {in_document}: the dialog has one place on the desktop");

        let button = bed.button_in(window);
        for events in [vec![moved(button)], vec![press(button)], vec![release(button)], vec![]] {
            bed.windows.send(window, events);
            bed.frame();
        }
        bed.frame();
        assert_eq!(bed.button.borrow().activations, 1, "in a document {in_document}: the click runs the dialog's button once");
        let out = bed.close();
        assert_eq!(bed.lifted(&out, "Dialog"), None, "in a document {in_document}: the window goes with the dialog");
        assert!(bed.shown.get(), "in a document {in_document}: the palette stays shown after the dialog");
    }
}

/// A translucent dialog over a palette shows only in its own window, as one that fades in does, and the palette hides
/// meanwhile. Once the dialog is opaque it shows in front of the palette, which comes back.
#[trial]
fn a_windows_palette_comes_back_behind_a_dialog_once_the_dialog_is_opaque() {
    let bed = DialogOverPalette::new(false);
    let mut translucent = bed.over();
    translucent.opacity = 0.5;
    let out = bed.open(translucent);
    assert_eq!(bed.lifted(&out, "Dialog"), None, "the translucent dialog stays in its window");
    assert!(!bed.shown.get(), "the palette hides while the dialog is translucent");
    let out = bed.open(bed.over());
    let Some(window) = bed.lifted(&out, "Dialog") else { panic!("the opaque dialog shows above the palette") };
    assert!(bed.shown.get(), "the palette comes back");
    assert!(bed.windows.in_front(window, bed.palette_in(&out)), "the dialog is in front of the palette that came back");
}

/// The palette that stays shown behind a dialog takes no input: a click on its button does nothing until the dialog
/// closes.
#[trial]
fn a_windows_palette_behind_its_owners_dialog_takes_no_input() {
    let bed = DialogOverPalette::new(false);
    let click = |out: &Out| {
        let (tool, at) = (bed.palette_in(out), bed.tool_button.borrow().rect.center());
        for events in [vec![moved(at)], vec![press(at)], vec![release(at)], vec![]] {
            bed.windows.send(tool, events);
            bed.frame();
        }
        bed.settle()
    };
    let out = click(&bed.open(bed.over()));
    assert_eq!(bed.tool_button.borrow().activations, 0, "the dialog blocks the palette's button");
    assert!(bed.lifted(&out, "Dialog").is_some(), "the dialog stays open in front of the palette");
    assert!(bed.shown.get(), "the palette stays shown after the click");
    click(&bed.close());
    assert_eq!(bed.tool_button.borrow().activations, 1, "the button works again without the dialog");
}

/// The window that shows a dialog above a palette is an ordinary window that the dialog's window owns, as the palette
/// is: a system dialog that opens from the dialog comes in front of it, and no topmost window hides that dialog.
#[trial]
fn a_windows_dialog_above_a_palette_leaves_the_front_to_a_system_dialog() {
    for in_document in [false, true] {
        let bed = DialogOverPalette::new(in_document);
        let out = bed.open(bed.over());
        let Some(window) = bed.lifted(&out, "Dialog") else { panic!("in a document {in_document}: the dialog shows above the palette") };
        let Some((_, builder)) = out.builders.iter().find(|(id, _)| *id == window) else { panic!("the window has a builder") };
        assert_eq!(builder.window_level, Some(egui::WindowLevel::Normal), "in a document {in_document}: the window's level");
        assert_eq!(builder.owner, Some(bed.owner_in(&out)), "in a document {in_document}: the window's owner");
    }
}

/// A click on the palette behind a dialog brings the palette's window in front of the other ordinary windows. The
/// dialog's window, and that of a second dialog over it, come in front again, once for the click.
#[trial]
fn a_windows_dialog_comes_in_front_of_a_palette_that_a_click_raised() {
    let bed = DialogOverPalette::new(false);
    bed.within.set(Within::Dialog);
    let out = bed.open(bed.over());
    let palette = bed.palette_in(&out);
    let Some(first) = bed.lifted(&out, "Dialog") else { panic!("the dialog shows above the palette") };
    let Some(second) = bed.lifted_all(&out, "Second").into_iter().find(|window| *window != first) else { panic!("the second dialog does too") };
    bed.windows.focus(palette);
    assert!(bed.windows.in_front(palette, second), "the click raises the palette");
    let outs: Vec<Out> = (0..8).map(|_| bed.frame()).collect();
    assert!(bed.windows.in_front(first, palette), "the dialog is in front of the palette again");
    assert!(bed.windows.in_front(second, first), "the second dialog is in front of the first");
    let raised = |out: &Out| out.commands.iter().any(|(id, command)| *id == first && matches!(command, ViewportCommand::WindowLevel(_)));
    assert_eq!(outs.iter().filter(|out| raised(out)).count(), 1, "the dialog's window is raised once for the click");
}

/// A lifted dialog comes in front of a palette that covered it once the native dialog closes.
#[trial]
fn a_windows_dialog_comes_in_front_of_a_palette_after_a_native_dialog_closes() {
    for away in [false, true] {
        comes_in_front_after_a_native_dialog(away);
    }
}

/// `away`: the app loses the focus while the native dialog is open and has it again before the dialog closes.
fn comes_in_front_after_a_native_dialog(away: bool) {
    let bed = DialogOverPalette::new(false);
    let out = bed.open(bed.over());
    let palette = bed.palette_in(&out);
    let Some(dialog) = bed.lifted(&out, "Dialog") else { panic!("the dialog shows above the palette") };
    let levels = || {
        (0..8)
            .map(|_| bed.frame().commands.iter().filter(|(id, command)| *id == dialog && matches!(command, ViewportCommand::WindowLevel(_))).count())
            .sum::<usize>()
    };
    bed.windows.external_modal(true);
    bed.windows.focus(palette);
    assert!(bed.windows.in_front(palette, dialog), "the palette covers the lifted dialog");
    assert_eq!(levels(), 0, "the native dialog is open");
    if away {
        bed.windows.focus(ViewportId::from_hash_of("another app"));
        bed.settle();
        bed.windows.focus(palette);
        bed.settle();
    }
    bed.windows.external_modal(false);
    assert_eq!(levels(), 2, "the lifted dialog leaves its level and comes back to it once");
    assert!(bed.windows.in_front(dialog, palette), "the lifted dialog is in front of the palette again");
}

/// The dialog's window comes in front again after a click on a popover of the palette, after a second press on the
/// palette that comes before the focus goes back, and after the app raises the palette.
#[trial]
fn a_windows_dialog_comes_in_front_of_windows_raised_without_new_focus_on_the_palette() {
    let bed = DialogOverPalette::new(false);
    bed.popup.replace(Some(Overlay::popover()));
    let out = bed.settle();
    let Some(popover) = bed.lifted(&out, "Popup") else { panic!("the popover shows in a window of its own") };
    let out = bed.open(bed.over());
    let palette = bed.palette_in(&out);
    let Some(dialog) = bed.lifted(&out, "Dialog") else { panic!("the dialog shows above the palette") };

    // The popover took the focus when it opened.
    bed.windows.focus(palette);
    bed.settle();
    bed.windows.focus(popover);
    assert!(bed.windows.in_front(popover, dialog), "the click raises the popover");
    bed.settle();
    assert!(bed.windows.in_front(dialog, popover), "the dialog is in front of the popover again");

    bed.windows.focus(palette);
    bed.settle();
    bed.windows.focus(palette);
    assert!(bed.windows.in_front(palette, dialog), "the second press raises the palette, which still has the focus");
    bed.windows.send(palette, vec![press(bed.tool_button.borrow().rect.center())]);
    bed.settle();
    assert!(bed.windows.in_front(dialog, palette), "the dialog is in front after the second press");

    assert!(WindowHost::of(&bed.windows.ctx).act(palette, WindowAction::Raise), "the palette takes the action");
    let raised = |out: &Out| out.commands.iter().any(|(id, command)| *id == dialog && matches!(command, ViewportCommand::WindowLevel(_)));
    assert!((0..8).any(|_| raised(&bed.frame())), "the dialog's window comes in front after the app raises the palette");
    assert!(bed.windows.in_front(dialog, palette), "the dialog is in front of the palette the app raised");
}

/// Windows does not always show a new ordinary window in front, so the dialog's window comes in front of the palette
/// once more after it opens, and then stays as it is.
#[trial]
fn a_windows_dialog_that_opens_above_a_palette_is_put_in_front_once() {
    let bed = DialogOverPalette::new(false);
    *bed.dialog.borrow_mut() = Some(bed.over());
    let outs: Vec<Out> = (0..12).map(|_| bed.frame()).collect();
    let Some(window) = outs.last().and_then(|out| bed.lifted(out, "Dialog")) else { panic!("the dialog shows above the palette") };
    let raised = |out: &&Out| out.commands.iter().any(|(id, command)| *id == window && matches!(command, ViewportCommand::WindowLevel(_)));
    assert_eq!(outs.iter().filter(raised).count(), 1, "the frames that raise the dialog's window");
}

/// The dialog of a main or document window kept above the ordinary windows shows in a topmost window without an owner,
/// from the first frame: Windows takes the topmost level from the owner of a window that leaves it. Once its window goes
/// back among the ordinary ones, the dialog's window opens anew as an owned one and comes in front of the palette. It loses
/// its owner when its window goes above them again.
#[trial]
fn a_topmost_window_keeps_its_level_under_its_windows_dialog() {
    for (in_document, level) in [(false, WindowLevel::AlwaysOnTop), (true, WindowLevel::Palette)] {
        let bed = DialogOverPalette::new(in_document);
        let owner = bed.owner_in(&bed.frame());
        let host = WindowHost::of(&bed.windows.ctx);
        assert!(host.act(owner, WindowAction::SetLevel(level)), "in a document {in_document}: the window takes the level");
        bed.settle();
        *bed.dialog.borrow_mut() = Some(bed.over());
        let outs: Vec<Out> = (0..8).map(|_| bed.frame()).collect();
        let Some(window) = outs.last().and_then(|out| bed.lifted(out, "Dialog")) else { panic!("the dialog shows above the palette") };
        let built = |out: &Out| out.builders.iter().find(|(id, _)| *id == window).map(|(_, builder)| (builder.owner, builder.window_level));
        for shown in outs.iter().filter_map(built) {
            assert_eq!(shown, (None, Some(egui::WindowLevel::AlwaysOnTop)), "in a document {in_document}: the window's owner and level");
        }

        assert!(host.act(owner, WindowAction::SetLevel(WindowLevel::Normal)), "in a document {in_document}: the window leaves the level");
        let outs: Vec<Out> = (0..8).map(|_| bed.frame()).collect();
        let owned = |out: &Out| built(out) == Some((Some(owner), Some(egui::WindowLevel::Normal)));
        let Some(first) = outs.iter().position(owned) else { panic!("in a document {in_document}: the window gets its owner") };
        let to_front = |(id, command): &(ViewportId, ViewportCommand)| {
            *id == window && matches!(command, ViewportCommand::WindowLevel(egui::WindowLevel::Normal))
        };
        assert!(outs[first].commands.iter().any(to_front), "in a document {in_document}: the new window comes in front of the palette");

        assert!(host.act(owner, WindowAction::SetLevel(level)), "in a document {in_document}: the window takes the level again");
        // A window that names itself as its owner opens anew without one.
        let again = (Some(window), Some(egui::WindowLevel::AlwaysOnTop));
        assert_eq!(built(&bed.settle()), Some(again), "in a document {in_document}: the dialog's window has no owner again");
    }
}

/// A click on a modeless dialog window of the main window, and a popover of the main window that leaves the topmost
/// level for the modal, do not stay in front of the modal dialog that shows above a palette.
#[trial]
fn a_windows_dialog_comes_in_front_of_its_windows_other_windows() {
    let bed = DialogOverPalette::new(false);
    bed.beside_dialog.set(true);
    let out = bed.settle();
    let modeless = builder_titled(&out, "modeless").0;
    let Some(popover) = bed.lifted(&out, "Popover") else { panic!("the popover shows above the palette") };
    let out = bed.open(bed.over());
    let Some(dialog) = bed.lifted(&out, "Dialog") else { panic!("the dialog shows above the palette") };
    assert!(bed.windows.in_front(dialog, popover), "the dialog is in front of the popover");
    bed.windows.focus(modeless);
    assert!(bed.windows.in_front(modeless, dialog), "the click raises the modeless dialog");
    bed.settle();
    assert!(bed.windows.in_front(dialog, modeless), "the dialog is in front of the modeless dialog again");
}

/// A dialog's window that keeps the focus the system gave it raises the window of a second dialog over it once, not in
/// every frame.
#[trial]
fn a_windows_dialogs_window_with_the_focus_raises_the_one_above_it_once() {
    let bed = DialogOverPalette::new(false);
    bed.within.set(Within::Dialog);
    let out = bed.open(bed.over());
    let Some(first) = bed.lifted(&out, "Dialog") else { panic!("the dialog shows above the palette") };
    let Some(second) = bed.lifted_all(&out, "Second").into_iter().find(|window| *window != first) else { panic!("the second dialog does too") };
    bed.windows.focus(first);
    let raised = |out: &Out| out.commands.iter().any(|(id, command)| *id == second && matches!(command, ViewportCommand::WindowLevel(_)));
    let count = (0..8).filter(|_| raised(&bed.frame())).count();
    assert_eq!(count, 1, "the frames that raise the second dialog's window");
    assert!(bed.windows.in_front(second, first), "the second dialog is in front of the first");
}

/// A palette whose window the system replaces while a dialog shows above it opens in front, as any new window does, and
/// the dialog's window comes in front of the new one.
#[trial]
fn a_windows_dialog_comes_in_front_of_a_palette_whose_window_is_replaced() {
    let mut bed = DialogOverPalette::new(false);
    let out = bed.open(bed.over());
    let Some(window) = bed.lifted(&out, "Dialog") else { panic!("the dialog shows above the palette") };
    let raised = |out: &Out| out.commands.iter().any(|(id, command)| *id == window && matches!(command, ViewportCommand::WindowLevel(_)));
    assert!(!raised(&bed.frame()), "the dialog's window stays as it is before the change");
    // A taskbar entry changes the window's style, for which the system needs a new window.
    bed.tool = WindowSpec::tool().taskbar(true);
    assert!((0..8).any(|_| raised(&bed.frame())), "the dialog's window comes in front of the new palette window");
}

/// A menu and a second dialog opened over a dialog that shows in front of a palette come in front of that dialog's
/// window, also when the second dialog's body runs first in the pass.
#[trial]
fn a_layer_over_a_windows_dialog_above_a_palette_shows_above_it() {
    // The menu opens at the window's top left.
    let low = Overlay::modal().placed(Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(250.0, 200.0)));
    for (within, text) in [(Within::Menu, "Item"), (Within::Dialog, "Second"), (Within::DialogBeside, "Second")] {
        let bed = DialogOverPalette::new(false);
        let out = bed.open(if within == Within::Menu { low.clone() } else { bed.over() });
        assert!(bed.lifted(&out, "Dialog").is_some(), "{text}: the dialog shows above the palette");
        bed.within.set(within);
        let out = bed.settle();
        let Some(first) = bed.lifted(&out, "Dialog") else { panic!("{text}: the dialog still shows above the palette") };
        let Some(second) = bed.lifted_all(&out, text).into_iter().find(|window| *window != first) else {
            panic!("{text}: the newer layer has a window of its own")
        };
        assert!(bed.windows.in_front(second, first), "{text}: the newer layer is in front of the dialog");
        assert!(bed.shown.get(), "{text}: the palette stays shown");
        // Both windows come in front of a palette that opens now, and keep their order.
        bed.late.set(true);
        let out = bed.settle();
        let late = builder_titled(&out, "late").0;
        assert!(bed.windows.in_front(first, late), "{text}: the dialog is in front of a palette that opened later");
        assert!(bed.windows.in_front(second, first), "{text}: the newer layer is still in front of the dialog");
    }
}

/// A layer over a dialog that gets no window of its own, a translucent menu or a floating layer opened in the dialog,
/// shows in the dialog's window above the palette, at its place in the main window, and goes when it closes.
#[trial]
fn a_windows_dialog_above_a_palette_shows_the_layers_over_it() {
    let cases = [("translucent menu", Within::TranslucentMenu), ("floating layer", Within::Floating), ("painted layer", Within::Painted)];
    for (case, within) in cases {
        let bed = DialogOverPalette::new(false);
        let out = bed.open(Overlay::modal().placed(Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(250.0, 200.0))));
        let Some(window) = bed.lifted(&out, "Dialog") else { panic!("{case}: the dialog shows above the palette") };
        bed.within.set(within);
        let out = bed.settle();
        let at = |id: ViewportId| texts_of(&out, id).into_iter().find(|(text, _)| text == "Item").map(|(_, at)| at);
        let (Some(inside), Some(inline)) = (at(window), at(ViewportId::ROOT)) else { panic!("{case}: both windows paint the layer") };
        assert_eq!(inside + bed.place(window), inline + bed.origin(), "{case}: the layer has one place on the desktop");
        assert!((0..8).any(|_| !bed.frame().root_repaint.is_zero()), "{case}: the main window comes to rest");
        assert_eq!(bed.lifted_all(&out, "Item"), [window], "{case}: only the dialog's window shows the layer above the palette");
        bed.within.set(Within::Nothing);
        let out = bed.settle();
        assert!(bed.lifted_all(&out, "Item").is_empty(), "{case}: the paint goes with the layer");
    }
}

/// A dialog dragged off the palette keeps its window until the button comes up: the release goes to the dialog, once,
/// and the dialog shows only in its own window after it.
#[trial]
fn a_windows_dialog_dragged_off_a_palette_gets_its_release() {
    let bed = DialogOverPalette::new(false);
    let out = bed.open(bed.over());
    let Some(window) = bed.lifted(&out, "Dialog") else { panic!("the dialog shows above the palette") };
    let at = bed.button_in(window);
    bed.windows.send(window, vec![moved(at), press(at)]);
    bed.frame();
    bed.frame();
    let out = bed.open(DialogOverPalette::beside());
    assert_eq!(bed.lifted(&out, "Dialog"), Some(window), "the window stays while the button is held in it");
    assert_eq!(*bed.buttons.borrow(), [true], "the button is still down");
    bed.windows.send(window, vec![release(at)]);
    let out = bed.settle();
    assert_eq!(*bed.buttons.borrow(), [true, false], "the dialog's window gets the release once");
    assert_eq!(bed.lifted(&out, "Dialog"), None, "the window goes after the release");
    assert!(bed.shown.get(), "the palette stayed shown");
}

/// While the app is away a dialog leaves the desktop to the other app and shows only in its own window: a palette over
/// it hides, one beside it stays, and the dialog is in front of the palette again when the app returns.
#[trial]
fn a_windows_dialog_above_a_palette_leaves_the_desktop_while_the_app_is_away() {
    for covered in [true, false] {
        let bed = DialogOverPalette::new(false);
        bed.open(if covered { bed.over() } else { DialogOverPalette::beside() });
        bed.focused.set(false);
        let out = after_frames(PAST_THE_WAIT, || bed.frame());
        assert_eq!(bed.lifted(&out, "Dialog"), None, "covered {covered}: no window of the dialog stays on the desktop");
        assert_eq!(bed.shown.get(), !covered, "covered {covered}: only a palette over the dialog hides");
        bed.focused.set(true);
        let out = bed.settle();
        assert_eq!(bed.lifted(&out, "Dialog").is_some(), covered, "covered {covered}: the dialog is as before");
        assert!(bed.shown.get(), "covered {covered}: the palette shows again");
    }
}

/// A popover, which its palette owns, stays shown with the palette beside the dialog of the palette's owner. A tooltip's
/// window has no owner and hides.
#[trial]
fn an_owned_popover_of_a_windows_palette_stays_with_it_beside_its_owners_dialog() {
    for (popup, stays) in [(Overlay::popover(), true), (Overlay::tooltip(), false)] {
        let bed = DialogOverPalette::new(false);
        bed.popup.replace(Some(popup));
        let out = bed.settle();
        let Some(window) = bed.lifted(&out, "Popup") else { panic!("stays {stays}: the popup shows in a window of its own") };
        bed.dialog.replace(Some(DialogOverPalette::beside()));
        let outs: Vec<Out> = (0..8).map(|_| bed.frame()).collect();
        assert!(bed.shown.get(), "stays {stays}: the palette stays shown");
        let hidden = outs.iter().flat_map(|out| visibility_commands(out, window)).any(|shown| !shown);
        assert_eq!(hidden, !stays, "stays {stays}: the popup's window");
    }
}

/// A palette hides for a dialog that cannot show in front of it: on the other platforms, for a palette without an owner,
/// where the dialog's place is unknown, for a dialog that fills its window or whose window above the palettes does not
/// open, for the app's own modal, and while a newer modal shows in another window. It comes back when the cause goes.
#[trial]
fn a_palette_hides_for_a_dialog_that_cannot_show_in_front_of_it() {
    let check = |case: &str, bed: DialogOverPalette, dialog: Overlay| {
        assert!(bed.shown.get(), "{case}: the palette shows before the dialog");
        let out = bed.open(dialog);
        assert!(!bed.shown.get(), "{case}: the palette hides");
        assert_eq!(bed.lifted(&out, "Dialog"), None, "{case}: the dialog stays in its window");
        bed.close();
        assert!(bed.shown.get(), "{case}: the palette returns after the dialog");
    };
    let beside = DialogOverPalette::beside;
    check("on Linux", DialogOverPalette::with(Os::Linux, WindowSpec::tool(), false), beside());
    check("on macOS", DialogOverPalette::with(Os::Mac, WindowSpec::tool(), false), beside());
    check("without an owner", DialogOverPalette::with(Os::Windows, WindowSpec::tool().owned(false), false), beside());
    let unplaced = DialogOverPalette::new(false);
    unplaced.placed.set(false);
    unplaced.settle();
    check("without a place", unplaced, beside());
    check("over the whole window", DialogOverPalette::new(false), Overlay::full_window(FocusPolicy::DIALOG));
    let refused = DialogOverPalette::new(false);
    let over = refused.over();
    let out = refused.open(over.clone());
    let Some(window) = refused.lifted(&out, "Dialog") else { panic!("the dialog shows above the palette") };
    refused.close();
    refused.windows.refuse(window);
    check("where the window does not open", refused, over);
    let own = DialogOverPalette::new(false);
    own.windows.app_modal(Some(ViewportId::ROOT));
    own.open(beside());
    assert!(!own.shown.get(), "the app's own modal: the palette hides");
    own.windows.app_modal(None);
    own.settle();
    assert!(own.shown.get(), "the app's own modal: the palette returns when that modal closes");
    for (in_document, across) in [(false, false), (false, true), (true, true)] {
        let case = format!("a newer modal elsewhere (document window {in_document}, dialog over the palette {across})");
        let newer = DialogOverPalette::new(in_document);
        newer.open(if across { newer.over() } else { beside() });
        assert!(newer.shown.get(), "{case}: the palette shows with the dialog alone");
        newer.elsewhere.set(true);
        newer.settle();
        assert!(!newer.shown.get(), "{case}: the palette hides");
        newer.elsewhere.set(false);
        let out = newer.settle();
        assert!(newer.shown.get(), "{case}: the palette returns when that modal closes");
        assert_eq!(newer.lifted(&out, "Dialog").is_some(), across, "{case}: the dialog shows above a palette it covers");
    }
}

/// The top left of a dialog that a memoized view shows, in its window's points.
#[derive(craft_ui::contract::MemoProps)]
struct DialogAt {
    x: f32,
    y: f32,
}

fn dialog_at(at: &mut DialogAt, ui: &mut egui::Ui) {
    let place = Rect::from_min_size(Pos2::new(at.x, at.y), Vec2::new(200.0, 150.0));
    let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal().placed(place)));
    Modal { common: Common::new(), props }.id_salt("dialog").show(ui, |ui, _| _ = ui.label("Dialog"));
}

/// A dialog in a memoized view that has nothing new to show comes in front of the palette again once a newer modal in
/// another window closes, in the main window and in a document window.
#[trial]
fn a_settled_windows_dialog_shows_above_a_palette_that_comes_back() {
    for in_document in [false, true] {
        let bed = DialogOverPalette::new(in_document);
        let Some(palette) = bed.tool_window.get().and_then(|tool| bed.windows.facts(tool).outer_rect) else { panic!("the palette has a place") };
        bed.memo.set(Some(palette.center() - bed.origin()));
        let out = bed.settle();
        assert!(bed.lifted(&out, "Dialog").is_some(), "document window {in_document}: the dialog shows above the palette");
        bed.elsewhere.set(true);
        bed.settle();
        assert!(!bed.shown.get(), "document window {in_document}: the palette hides for the newer modal");
        bed.elsewhere.set(false);
        let out = bed.settle();
        assert!(bed.shown.get(), "document window {in_document}: the palette returns");
        assert!(bed.lifted(&out, "Dialog").is_some(), "document window {in_document}: the dialog shows above the palette again");
    }
}

/// A floating layer over a dialog shows in the dialog's window, so a palette under the part that reaches past the dialog
/// hides: the palette would cover that part. One that the layer does not cover there stays shown.
#[trial]
fn a_palette_hides_for_the_part_of_a_layer_past_a_windows_dialog() {
    let bed = DialogOverPalette::new(false);
    bed.open(bed.over());
    // The dialog's top left is the middle of the palette, which covers the window's top left.
    let corner = Pos2::new(150.0, 150.0);
    let cases = [
        ("inside the dialog", corner + Vec2::splat(20.0), true),
        ("past the dialog over the palette", corner + Vec2::new(-60.0, 20.0), false),
        ("past the dialog beside the palette", corner + Vec2::new(150.0, 20.0), true),
    ];
    for (case, at, shown) in cases {
        bed.within.set(Within::FloatingAt(Rect::from_min_size(at, Vec2::new(100.0, 40.0))));
        bed.settle();
        assert_eq!(bed.shown.get(), shown, "{case}");
        bed.within.set(Within::Nothing);
        bed.settle();
        assert!(bed.shown.get(), "{case}: the palette shows without the layer");
    }
}

/// With reduced motion a press beside a dialog that stays open flashes the dialog's edge in its window above the
/// palette, as it does in the main window.
#[trial]
fn a_windows_dialog_above_a_palette_flashes_for_a_press_beside_it() {
    let bed = DialogOverPalette::new(false);
    bed.windows.root_env(RootEnv::default().motion(craft_behavior::MotionMode::Reduced));
    let out = bed.open(bed.over());
    let Some(window) = bed.lifted(&out, "Dialog") else { panic!("the dialog shows above the palette") };
    let outlines = |out: &Out, id: ViewportId| {
        let shapes = out.shapes.iter().filter(|(of, _)| *of == id).flat_map(|(_, shapes)| shapes);
        shapes.filter(|shape| matches!(shape, egui::Shape::Rect(rect) if !rect.stroke.is_empty())).count()
    };
    let at_rest = [outlines(&out, ViewportId::ROOT), outlines(&out, window)];
    let beside = Pos2::new(700.0, 550.0);
    let mut flashed = [false; 2];
    for events in [vec![moved(beside)], vec![press(beside)], vec![release(beside)]].into_iter().chain(std::iter::repeat_n(vec![], 30)) {
        *bed.events.borrow_mut() = events;
        let out = bed.frame();
        flashed[0] |= outlines(&out, ViewportId::ROOT) > at_rest[0];
        flashed[1] |= outlines(&out, window) > at_rest[1];
    }
    assert_eq!(flashed, [true, true], "the edge flashes in the main window and above the palette");
}

/// A palette window hides while the root window shows an app-modal layer, returns in the frames after it closes, and
/// one that opens meanwhile opens hidden.
#[trial]
fn a_palette_hides_while_the_root_shows_a_modal_or_popup_and_returns_when_it_closes() {
    for os in EVERY_OS {
        palette_hides_under_a_modal_on(os);
    }
}

fn palette_hides_under_a_modal_on(os: Os) {
    let windows = windows_on(os);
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
    assert_eq!((0..2).find_map(|_| visibility(&frame(false, false))), None, "{os:?}: no layer: the palette stays as it is");
    let hidden = (0..3).filter_map(|_| visibility(&frame(true, false))).reduce(|_, latest| latest);
    assert_eq!(hidden, Some(false), "{os:?}: the palette hides under the modal");
    let out = frame(true, true);
    assert_eq!(builder_titled(&out, "second").1.visible, Some(false), "{os:?}: a palette opened meanwhile opens hidden");
    let back = (0..3).filter_map(|_| visibility(&frame(false, false))).reduce(|_, latest| latest);
    assert_eq!(back, Some(true), "{os:?}: the palette returns once the modal closed");
}

/// A window-rank layer of the root window with a focus scope of its own (a floating pane, a bar over a canvas) is no
/// modal or popup: a palette that opens while it shows opens visible, and one already open stays.
#[trial]
fn a_palette_stays_while_the_root_shows_a_floating_pane() {
    for os in EVERY_OS {
        palette_stays_beside_a_pane_on(os);
    }
}

fn palette_stays_beside_a_pane_on(os: Os) {
    let windows = windows_on(os);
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
    assert_ne!(builder_titled(&first, "tool").1.visible, Some(false), "{os:?}: the palette opens visible");
    assert!(!hidden(&first), "{os:?}: the palette shows before the pane opens");
    for _ in 0..3 {
        assert!(!hidden(&frame(false, false)), "{os:?}: the palette shows before the pane opens");
    }
    for _ in 0..4 {
        assert!(!hidden(&frame(true, false)), "{os:?}: the palette does not hide when the pane opens beside it");
    }
    let out = frame(true, true);
    assert!(!hidden(&out), "{os:?}: neither palette hides in the frame that opens the second");
    assert_ne!(builder_titled(&out, "second").1.visible, Some(false), "{os:?}: a palette opened beside the pane opens visible");
    for _ in 0..3 {
        assert!(!hidden(&frame(true, true)), "{os:?}: neither palette hides under the pane");
    }
}

/// A palette window stays shown while the root window shows a floating, modeless layer, as a canvas's contextual task bar
/// is: it takes keys within its own focus scope, but it is neither a popup nor a modal, so a click on the palette cannot
/// bring the palette over anything it guards.
#[trial]
fn a_palette_stays_shown_beside_a_floating_layer_of_the_root() {
    for os in EVERY_OS {
        palette_stays_beside_a_floating_layer_on(os);
    }
}

fn palette_stays_beside_a_floating_layer_on(os: Os) {
    let windows = windows_on(os);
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
    assert!(shown, "{os:?}: the palette shows before the floating layer opens");
    for _ in 0..4 {
        follow(&mut shown, frame(true));
    }
    assert!(shown, "{os:?}: the palette is not hidden beside the floating layer");
}

/// Whether the palette titled "tool" shows on `os` after each frame of `menu` (opened on the frames it is true), with
/// the main window's inside at the desktop's corner and the palette's window at `palette`.
fn palette_shown_beside_a_menu_of_the_root(os: Os, palette: Rect, menu: &[bool]) -> Vec<bool> {
    let root = ViewportInfo { inner_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))), ..ViewportInfo::default() };
    let palette = ViewportInfo { inner_rect: Some(palette), outer_rect: Some(palette), ..ViewportInfo::default() };
    palette_shown_beside_a_root_menu_in(windows_on(os), root, palette, menu)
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
    for os in EVERY_OS {
        let seen = palette_shown_beside_a_menu_of_the_root(os, palette, &[false, false, false, true, true, true, true]);
        assert!(seen.iter().all(|shown| *shown), "{os:?}: the palette shows in every frame: {seen:?}");
    }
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

/// A palette window under a menu the root window shows stays shown while the menu opens, is open and closes: the menu
/// shows above it.
#[trial]
fn a_palette_under_a_menu_of_the_root_stays_shown() {
    let palette = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(300.0, 300.0));
    for os in EVERY_OS {
        let seen = palette_shown_beside_a_menu_of_the_root(os, palette, &[false, false, false, true, true, true, false, false, false]);
        assert!(seen.iter().all(|shown| *shown), "{os:?}: the palette shows in every frame: {seen:?}");
    }
}

/// Where the app cannot place a window (Wayland), a palette window under a menu the root window shows hides while the
/// menu is open and returns once it closes.
#[trial]
fn a_palette_under_a_menu_of_the_root_hides_until_it_closes_where_windows_have_no_place() {
    let windows = Windows::with(InstallSpec::new(linux_on(Backend::Wayland), Arc::new(FakeSystem::new())));
    let root = ViewportInfo { inner_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))), ..ViewportInfo::default() };
    let palette = Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 300.0));
    let palette = ViewportInfo { inner_rect: Some(palette), outer_rect: Some(palette), ..ViewportInfo::default() };
    let seen = palette_shown_beside_a_root_menu_in(windows, root, palette, &[false, false, false, true, true, true, false, false, false]);
    assert!(seen[..4].iter().all(|shown| *shown), "the palette shows before the menu opens: {seen:?}");
    assert!(!seen[6], "the palette hides under the open menu: {seen:?}");
    assert!(seen[9], "the palette returns once the menu closed: {seen:?}");
}

/// The window of a menu above a palette asks for the cursor what is under the pointer in the menu asks for: the main
/// window's own choice, the system text cursor for a painted I-beam, the base cursor of a badged cursor, and no pointer
/// for a hidden cursor. Where the shell cannot hide the pointer, the arrow stays, as in the main window.
#[trial]
fn a_root_menu_above_a_palette_shows_its_cursor() {
    use craft_behavior::{CursorBadge, PaintedCursor};
    for hides in [true, false] {
        let shell = linux_on(Backend::X11);
        let caps = if hides { shell.caps.union(Caps::SYSTEM_CURSOR) } else { shell.caps.difference(Caps::SYSTEM_CURSOR) };
        let bed = MenuUnderPalette::in_windows(Windows::with(InstallSpec::new(shell.caps(caps), Arc::new(FakeSystem::new()))));
        bed.open.set(true);
        bed.frame(vec![]);
        bed.frame(vec![]);
        let window = bed.window();
        bed.cursor.replace(Some(Cursor::Painted(PaintedCursor::Hidden)));
        bed.frame(vec![]);
        let out = bed.frame(vec![]);
        let asked = |viewport: ViewportId| out.cursors.iter().rev().find(|(id, _)| *id == viewport).map(|(_, icon)| *icon);
        let expected = if hides { egui::CursorIcon::None } else { egui::CursorIcon::Default };
        assert_eq!(asked(window), Some(expected), "the menu window's pointer where the shell hides it: {hides}");
        assert_eq!(asked(ViewportId::ROOT), Some(expected), "the main window's pointer where the shell hides it: {hides}");
    }
    let bed = MenuUnderPalette::open();
    let window = bed.window();
    let asked = |cursor: Cursor| {
        bed.cursor.replace(Some(cursor));
        bed.frame(vec![]);
        let out = bed.frame(vec![]);
        out.cursors.iter().find(|(id, _)| *id == window).map(|(_, icon)| *icon)
    };
    assert_eq!(asked(Cursor::System(CursorIcon::PointingHand)), Some(egui::CursorIcon::PointingHand), "the system cursor reaches the menu window");
    assert_eq!(asked(Cursor::Painted(PaintedCursor::IBeam)), Some(egui::CursorIcon::Text), "the painted I-beam uses the text cursor");
    assert_eq!(asked(Cursor::Painted(PaintedCursor::Grabbing)), Some(egui::CursorIcon::Grabbing), "the painted fist uses the closed hand");
    let ring = craft_behavior::CursorRing::new(vec![egui::pos2(9.0, 0.0), egui::pos2(0.0, 9.0), egui::pos2(-9.0, 0.0)]);
    let ringed = Cursor::Painted(PaintedCursor::IBeam.ringed(vec![ring]));
    assert_eq!(asked(ringed), Some(egui::CursorIcon::Text), "and so does one with a ring round it");
    assert_eq!(
        asked(Cursor::Painted(PaintedCursor::badged(CursorIcon::PointingHand, CursorBadge::Add))),
        Some(egui::CursorIcon::PointingHand),
        "the badged cursor uses its base in the menu window"
    );
}

/// A lift follows the owner's final cursor even when the winning request comes after the lift is mounted.
#[trial]
fn a_menu_lift_follows_a_later_cursor_request_in_its_owner() {
    let bed = MenuUnderPalette::open();
    let window = bed.window();
    bed.cursor.replace(Some(Cursor::System(CursorIcon::PointingHand)));
    bed.owner_cursor.set(Some(CursorIcon::Crosshair));
    let asked = |out: &Out, viewport: ViewportId| out.cursors.iter().rev().find(|(id, _)| *id == viewport).map(|(_, icon)| *icon);
    let changed = bed.frame(vec![]);
    assert_eq!(asked(&changed, ViewportId::ROOT), Some(egui::CursorIcon::Crosshair));
    assert!(changed.root_repaint.is_zero(), "the changed winner schedules the lift to update");
    let settled = bed.frame(vec![]);
    assert_eq!(asked(&settled, window), Some(egui::CursorIcon::Crosshair));

    bed.owner_cursor.set(None);
    bed.frame(vec![]);
    assert_eq!(asked(&bed.frame(vec![]), window), Some(egui::CursorIcon::PointingHand));
}

/// A palette window that opens under a menu already open shows once the menu shows above it, and the menu's window
/// comes in front of it.
#[trial]
fn a_palette_opened_under_an_open_menu_of_the_root_shows() {
    let windows = on_x11();
    let place = |size: Vec2| Some(Rect::from_min_size(Pos2::ZERO, size));
    windows.root_info(ViewportInfo { focused: Some(true), inner_rect: place(Vec2::new(800.0, 600.0)), ..ViewportInfo::default() });
    let frame = |palette: bool| {
        let at = place(Vec2::splat(300.0));
        windows.child_info(ViewportInfo { focused: Some(false), inner_rect: at, outer_rect: at, ..ViewportInfo::default() });
        windows.frame(vec![], vec![], |ui| {
            Modal { common: Common::new(), props: menu_layer() }.id_salt("menu").show(ui, |_, _| {});
            if palette {
                Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
            }
        })
    };
    for _ in 0..3 {
        frame(false);
    }
    let first = frame(true);
    let (tool, builder) = builder_titled(&first, "tool");
    let mut shown = MenuUnderPalette::palette_shown(&first, builder.visible != Some(false));
    let mut menu = None;
    for _ in 0..5 {
        let out = frame(true);
        shown = MenuUnderPalette::palette_shown(&out, shown);
        menu = MenuUnderPalette::lifted(&out).map(|(window, _)| window);
    }
    assert!(shown, "the palette shows under the menu");
    assert!(menu.is_some_and(|menu| windows.in_front(menu, tool)), "the menu's window comes in front of the palette");
}

/// The main window with a menu that holds a clickable row, and a palette window at `palette` on the desktop.
struct MenuUnderPalette {
    windows: Windows,
    tool: WindowSpec,
    palette: Cell<Rect>,
    child_scale: Cell<Option<f32>>,
    open: Cell<bool>,
    opacity: Cell<f32>,
    /// The menu's row: its rect in the main window, and its activations.
    row: RefCell<Seen>,
    closed: RefCell<Vec<CloseReason>>,
    /// Whether the main window holds the primary button, and where it has the pointer.
    down: Cell<bool>,
    pointer: Cell<Option<Pos2>>,
    /// The cursor the menu's body asks for.
    cursor: RefCell<Option<Cursor>>,
    /// A later cursor request in the main window.
    owner_cursor: Cell<Option<CursorIcon>>,
    /// The primary-selection pastes the main window receives.
    pasted: RefCell<Vec<(Pos2, String)>>,
    /// The file drops the menu's row receives.
    files: RefCell<Vec<Vec<String>>>,
    /// Records the events the main window receives.
    events: RefCell<Vec<Event>>,
    /// Records the key window the palette sees.
    key_window: Cell<Option<ViewportId>>,
    /// Whether the palette's body starts a drag of its own when the pointer drags on it.
    drag_source: Cell<bool>,
    /// The pointer the main window gets for a drag that started in another window.
    foreign: Cell<Option<Pos2>>,
}

impl MenuUnderPalette {
    /// Where the main window's content starts on the desktop.
    const ORIGIN: Vec2 = Vec2::new(150.0, 90.0);

    /// The menu open under a palette that covers the main window's top left.
    fn open() -> Self {
        let bed = Self::in_windows(on_x11());
        bed.open.set(true);
        bed.frame(vec![]);
        bed.frame(vec![]);
        bed
    }

    /// The palette over the main window's top left in `windows`, with the menu closed.
    fn in_windows(windows: Windows) -> Self {
        Self::with_tool(windows, WindowSpec::tool())
    }

    fn with_tool(windows: Windows, tool: WindowSpec) -> Self {
        let bed = MenuUnderPalette {
            windows,
            tool,
            palette: Cell::new(Rect::from_min_size(Pos2::ZERO + Self::ORIGIN, Vec2::splat(300.0))),
            child_scale: Cell::new(None),
            open: Cell::new(false),
            opacity: Cell::new(1.0),
            row: RefCell::new(Seen::default()),
            closed: RefCell::new(Vec::new()),
            down: Cell::new(false),
            pointer: Cell::new(None),
            cursor: RefCell::new(None),
            owner_cursor: Cell::new(None),
            pasted: RefCell::new(Vec::new()),
            files: RefCell::new(Vec::new()),
            events: RefCell::new(Vec::new()),
            key_window: Cell::new(None),
            drag_source: Cell::new(false),
            foreign: Cell::new(None),
        };
        bed.windows.root_info(ViewportInfo {
            focused: Some(true),
            inner_rect: Some(Rect::from_min_size(Pos2::ZERO + Self::ORIGIN, Vec2::new(800.0, 600.0))),
            ..ViewportInfo::default()
        });
        for _ in 0..3 {
            bed.frame(vec![]);
        }
        bed
    }

    fn frame(&self, root: Vec<Event>) -> Out {
        self.frame_with_files(root, None, Vec::new(), Vec::new())
    }

    /// A frame with files over the child `over`'s window, or the main window's for `None`.
    fn frame_with_files(&self, root: Vec<Event>, over: Option<ViewportId>, hovered: Vec<egui::HoveredFile>, dropped: Vec<String>) -> Out {
        let palette = Some(self.palette.get());
        self.windows.child_info(ViewportInfo {
            focused: Some(false),
            inner_rect: palette,
            outer_rect: palette,
            native_pixels_per_point: self.child_scale.get(),
            ..ViewportInfo::default()
        });
        let ui = |ui: &mut egui::Ui| {
            ui.ctx().input(|input| {
                self.events.borrow_mut().extend(input.events.iter().cloned());
                self.down.set(input.pointer.primary_down());
                self.pointer.set(input.pointer.latest_pos());
                for event in &input.events {
                    if let Event::MiddleClickPaste { pos, text } = event {
                        self.pasted.borrow_mut().push((*pos, text.clone()));
                    }
                }
            });
            Palette::new("tool", Some(self.tool.clone())).show(ui, |ui, _| {
                self.key_window.set(Some(WindowHost::of(ui.ctx()).key_window()));
                if self.drag_source.get() {
                    let source = ui.interact(ui.max_rect(), egui::Id::unique("palette drag source"), egui::Sense::drag());
                    if source.drag_started() {
                        let env = craft_ui::runtime::env::Env::of(ui);
                        let preview = craft_ui::runtime::drag::DragPreview::None;
                        craft_ui::runtime::drag::start(ui.ctx(), source.id, &env.view(), Arc::new(7_u32), Vec::new(), preview);
                    }
                }
            });
            self.foreign.set(craft_ui::runtime::drag::cross_window_pointer(ui.ctx(), ViewportId::ROOT));
            if self.open.get() {
                let mut props = menu_layer();
                if let Mount::Layer(overlay) = &mut props.mount {
                    overlay.opacity = self.opacity.get();
                }
                Capture { common: Common::new(), props, closed: &self.closed }.id_salt("menu").show(ui, |ui, _| {
                    ui.label("Item");
                    let row = Probe::new(&self.row).sense(Sense::CLICK).show(ui);
                    let zone = craft_ui::contract::DropZone::new(ui.layer_id(), row.rect);
                    if let Some(files) = craft_ui::runtime::drag::zone_target(ui, row.id, zone, &MenuFiles(row.rect)) {
                        self.files.borrow_mut().push(files);
                    }
                    if let Some(cursor) = self.cursor.borrow().clone() {
                        craft_ui::runtime::cursor::request(ui.ctx(), cursor, craft_behavior::CursorPriority::Part);
                    }
                });
            }
            if let Some(icon) = self.owner_cursor.get() {
                craft_ui::runtime::cursor::request(ui.ctx(), Cursor::System(icon), craft_behavior::CursorPriority::Drag);
            }
        };
        match over {
            Some(window) => self.windows.frame_with_files_over(root, window, hovered, dropped, ui),
            None => self.windows.frame_with_files(root, vec![], FilesOver::Root, hovered, dropped, ui),
        }
    }

    /// Whether the palette shows after the commands of `out`, when it did before them if `shown`.
    fn palette_shown(out: &Out, shown: bool) -> bool {
        let (tool, _) = builder_titled(out, "tool");
        let last = |(id, command): &(ViewportId, ViewportCommand)| {
            if let (true, ViewportCommand::Visible(on)) = (*id == tool, command) { Some(*on) } else { None }
        };
        out.commands.iter().filter_map(last).next_back().unwrap_or(shown)
    }

    /// The window that shows the menu above the palette, with its builder.
    fn lifted(out: &Out) -> Option<(ViewportId, ViewportBuilder)> {
        let other = |(id, builder): &&(ViewportId, ViewportBuilder)| *id != ViewportId::ROOT && builder.title.as_deref() != Some("tool");
        out.builders.iter().find(other).cloned()
    }

    /// The menu's window in a frame without events.
    fn window(&self) -> ViewportId {
        match Self::lifted(&self.frame(vec![])) {
            Some((window, _)) => window,
            None => panic!("the menu shows in a window above the palette"),
        }
    }

    /// The middle of the menu's row in the points of the menu's `window`.
    fn row_in(&self, window: ViewportId) -> Pos2 {
        let Some(place) = self.windows.facts(window).inner_rect else { panic!("the menu's window has a place") };
        self.row.borrow().rect.center() + Self::ORIGIN - place.min.to_vec2()
    }
}

/// The texts `viewport` painted in the frame `out`, each with where it starts.
fn texts_of(out: &Out, viewport: ViewportId) -> Vec<(String, Pos2)> {
    let shapes = out.shapes.iter().filter(|(id, _)| *id == viewport).flat_map(|(_, shapes)| shapes);
    shapes.filter_map(|shape| if let egui::Shape::Text(text) = shape { Some((text.galley.text().to_owned(), text.pos)) } else { None }).collect()
}

/// A menu under a palette window also shows in a window of its own at the palettes' level, at the menu's place on the
/// desktop, which opens without the focus and shows what the main window paints. It goes with the menu.
#[trial]
fn a_root_menu_under_a_palette_shows_above_it() {
    let bed = MenuUnderPalette::open();
    let out = bed.frame(vec![]);
    let Some((window, builder)) = MenuUnderPalette::lifted(&out) else { panic!("the menu shows in a window above the palette") };
    assert_eq!(builder.window_level, Some(egui::WindowLevel::AlwaysOnTop), "it stands with the palettes");
    assert_eq!(builder.active, Some(false), "it opens without the focus");
    assert_ne!(builder.mouse_passthrough, Some(true), "it takes the pointer");
    let Some(place) = bed.windows.facts(window).inner_rect else { panic!("the menu's window has a place") };
    let item = |viewport: ViewportId| texts_of(&out, viewport).into_iter().find(|(text, _)| text == "Item").map(|(_, at)| at);
    let (Some(inside), Some(main)) = (item(window), item(ViewportId::ROOT)) else { panic!("both windows paint the menu's row") };
    assert_eq!(place.min + inside.to_vec2(), main + MenuUnderPalette::ORIGIN, "the row is at one place on the desktop");
    bed.open.set(false);
    assert!(MenuUnderPalette::lifted(&bed.frame(vec![])).is_none(), "the window closes with the menu");
}

/// A translucent menu keeps its owner's paint until its lifted window opens, then paints its interior once.
/// An opaque menu keeps its paint in both windows.
#[trial]
fn a_translucent_menu_above_a_palette_paints_once_after_its_first_lifted_frame() {
    // Windows keeps a translucent popup in its owner, so the lifted window is the other systems' behaviour.
    let shell = ShellInfo::default().os(Os::Linux).backend(Backend::X11).caps(Caps::native(Os::Linux));
    for opacity in [0.5, 1.0] {
        let bed = MenuUnderPalette::in_windows(Windows::with(InstallSpec::new(shell.clone(), Arc::new(FakeSystem::new()))));
        bed.windows.root_env(RootEnv::default().motion(craft_behavior::MotionMode::Off));
        bed.opacity.set(opacity);
        bed.palette.set(Rect::from_min_size(Pos2::new(80.0, 0.0) + MenuUnderPalette::ORIGIN, Vec2::splat(300.0)));
        bed.open.set(true);
        let first = (0..4).map(|_| bed.frame(vec![])).find(|out| MenuUnderPalette::lifted(out).is_some()).expect("the menu shows above the palette");
        let item = texts_of(&first, ViewportId::ROOT).into_iter().find(|(text, _)| text == "Item").expect("the owner paints the menu").1;
        let at = item + Vec2::splat(1.0);
        assert!(at.x + MenuUnderPalette::ORIGIN.x < bed.palette.get().min.x, "the sampled owner pixel is beside the palette");
        for (frame, out) in std::iter::once(first).chain((0..3).map(|_| bed.frame(vec![]))).enumerate() {
            let (window, _) = MenuUnderPalette::lifted(&out).expect("the menu stays above the palette");
            let place = bed.windows.facts(window).inner_rect.expect("the lifted window has a place");
            let popup = place.translate(-MenuUnderPalette::ORIGIN);
            let clips = |viewport| {
                out.texts.iter().rev().find(|(id, _)| *id == viewport).into_iter().flat_map(|(_, texts)| texts).filter(|text| text.text == "Item")
            };
            let owner_copies = clips(ViewportId::ROOT).filter(|text| text.clip_rect.contains(at)).count();
            let lifted_at = at + MenuUnderPalette::ORIGIN - place.min.to_vec2();
            let lifted_copies = clips(window).filter(|text| text.clip_rect.contains(lifted_at)).count();
            assert_eq!(lifted_copies, 1, "the lifted window paints the menu pixel once");
            let in_owner = frame == 0 || opacity == 1.0;
            assert_eq!(owner_copies, usize::from(in_owner), "only the first lifted frame or an opaque menu paints the owner's menu pixel");
            if !in_owner {
                assert!(
                    clips(ViewportId::ROOT).all(|text| !text.clip_rect.intersect(popup).is_positive()),
                    "the owner clips the whole menu interior"
                );
            }
        }
    }
}

/// A lifted menu on a display with a different scale covers the popup's physical rectangle, paints at the same
/// physical place, and forwards clicks and point wheel deltas in its owner's points while keeping other wheel units.
#[trial]
fn a_root_menu_above_a_palette_keeps_its_place_across_display_scales() {
    for os in [Os::Windows, Os::Linux, Os::Mac] {
        for (owner_scale, lifted_scale) in [(2.0, 1.0), (1.0, 2.0), (2.0, 2.0)] {
            let shell = ShellInfo::default().os(os).backend(Backend::X11).caps(Caps::native(os));
            let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
            let origin = MenuUnderPalette::ORIGIN;
            windows.root_info(ViewportInfo {
                focused: Some(true),
                inner_rect: Some(Rect::from_min_size(Pos2::ZERO + origin, Vec2::new(800.0, 600.0))),
                native_pixels_per_point: Some(owner_scale),
                ..ViewportInfo::default()
            });
            let palette = Rect::from_min_size(Pos2::ZERO, Vec2::splat(1000.0));
            let row = RefCell::new(Seen::default());
            let closed = RefCell::new(Vec::new());
            let wheels = RefCell::new(Vec::new());
            let frame = || {
                // The palette's window stays where the user put it, whatever size its empty body asks for.
                windows.child_info(ViewportInfo {
                    focused: Some(false),
                    inner_rect: Some(palette),
                    outer_rect: Some(palette),
                    native_pixels_per_point: Some(lifted_scale),
                    ..ViewportInfo::default()
                });
                windows.frame(vec![], vec![], |ui| {
                    ui.ctx().input(|input| {
                        wheels.borrow_mut().extend(
                            input
                                .events
                                .iter()
                                .filter_map(|event| if let Event::MouseWheel { unit, delta, .. } = event { Some((*unit, *delta)) } else { None }),
                        );
                    });
                    Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
                    Capture { common: Common::new(), props: menu_layer(), closed: &closed }.id_salt("menu").show(ui, |ui, _| {
                        ui.label("Item");
                        Probe::new(&row).sense(Sense::CLICK).show(ui);
                    });
                })
            };
            for _ in 0..4 {
                frame();
            }
            let out = frame();
            let Some((window, _)) = MenuUnderPalette::lifted(&out) else {
                panic!("{os:?}, scales {owner_scale}/{lifted_scale}: the menu shows above the palette")
            };
            let Some(place) = windows.facts(window).inner_rect else { panic!("the lifted window reports its place") };
            let popups = craft_ui::runtime::overlay::open_popups(&windows.ctx);
            let [(_, _, popup)] = popups[..] else { panic!("the root has one popup: {popups:?}") };
            let (owner_pixels, lifted_pixels) = if os == Os::Mac { (1.0, 1.0) } else { (owner_scale, lifted_scale) };
            let same_place = |a: Rect, b: Rect| (a.min - b.min).length() < 1.0 && (a.max - b.max).length() < 1.0;
            let physical = |rect: Rect, scale: f32| Rect::from_min_max(rect.min * scale, rect.max * scale);
            assert!(
                same_place(physical(place, lifted_pixels), physical(popup.translate(origin), owner_pixels)),
                "{os:?}, scales {owner_scale}/{lifted_scale}: the two windows cover the same place in pixels"
            );
            let item =
                |viewport: ViewportId| {
                    out.shapes.iter().filter(|(id, _)| *id == viewport).flat_map(|(_, shapes)| shapes).find_map(|shape| {
                        matches!(shape, egui::Shape::Text(text) if text.galley.text() == "Item").then(|| shape.visual_bounding_rect())
                    })
                };
            let (Some(inside), Some(main)) = (item(window), item(ViewportId::ROOT)) else { panic!("both windows paint the menu's row") };
            assert!(
                same_place(physical(inside.translate(place.min.to_vec2()), lifted_pixels), physical(main.translate(origin), owner_pixels)),
                "{os:?}, scales {owner_scale}/{lifted_scale}: the two windows paint the row at the same place in pixels"
            );
            let at = (row.borrow().rect.center() + origin) * (owner_pixels / lifted_pixels) - place.min.to_vec2();
            for events in [vec![moved(at)], vec![press(at)], vec![release(at)], vec![]] {
                windows.send(window, events);
                frame();
            }
            frame();
            assert_eq!(row.borrow().activations, 1, "{os:?}, scales {owner_scale}/{lifted_scale}: the click reaches the owner's row once");
            assert!(closed.borrow().is_empty(), "the click stays inside the menu");
            let delta = row.borrow().rect.size();
            for unit in [egui::MouseWheelUnit::Point, egui::MouseWheelUnit::Line, egui::MouseWheelUnit::Page] {
                wheels.borrow_mut().clear();
                windows.send(
                    window,
                    vec![Event::MouseWheel {
                        unit,
                        delta,
                        modifiers: egui::Modifiers::NONE,
                        phase: egui::TouchPhase::Move,
                        source: egui::MouseWheelSource::Wheel,
                    }],
                );
                frame();
                frame();
                let expected = if unit == egui::MouseWheelUnit::Point { delta * (lifted_pixels / owner_pixels) } else { delta };
                assert_eq!(*wheels.borrow(), vec![(unit, expected)], "{os:?}, scales {owner_scale}/{lifted_scale}: wheel units reach the owner once");
            }
        }
    }
}

/// A popup in a settled view is lifted when a palette opens over it, and the palette becomes visible again.
#[trial]
fn a_root_menu_in_a_settled_view_lifts_when_a_palette_opens() {
    use craft_ui::contract::MemoView;
    use craft_ui::testing::{MemoRun, last_frame_memo_runs};

    let windows = on_x11();
    let origin = MenuUnderPalette::ORIGIN;
    windows.root_info(ViewportInfo {
        focused: Some(true),
        inner_rect: Some(Rect::from_min_size(Pos2::ZERO + origin, Vec2::new(800.0, 600.0))),
        ..ViewportInfo::default()
    });
    let palette = Rect::from_min_size(Pos2::ZERO + origin, Vec2::splat(300.0));
    let show_palette = Cell::new(false);
    let frame = || {
        windows.child_info(ViewportInfo { focused: Some(false), inner_rect: Some(palette), outer_rect: Some(palette), ..ViewportInfo::default() });
        windows.frame(vec![], vec![], |ui| {
            if show_palette.get() {
                Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
            }
            let _ = MemoView::new("menu", 1_u32, |_: &mut u32, ui: &mut egui::Ui| {
                let closed = RefCell::new(Vec::new());
                Capture { common: Common::new(), props: menu_layer(), closed: &closed }.id_salt("menu").show(ui, |ui, _| {
                    ui.label("Item");
                });
            })
            .show(ui);
        })
    };
    for _ in 0..8 {
        frame();
    }
    let runs = last_frame_memo_runs(&windows.ctx);
    assert!(!runs.is_empty() && runs.iter().all(|(_, _, run)| *run == MemoRun::Replayed), "the idle menu's view replays: {runs:?}");
    show_palette.set(true);
    let opening = frame();
    assert!(opening.root_repaint.is_zero(), "opening the palette schedules a root pass to lift the settled popup");
    let outs: Vec<_> = (0..4).map(|_| frame()).collect();
    let Some(out) = outs.last() else { panic!("the following frames ran") };
    assert!(MenuUnderPalette::lifted(out).is_some(), "the settled popup runs again and shows above the palette");
    let Some(palette) = out.builders.iter().find(|(_, builder)| builder.title.as_deref() == Some("tool")).map(|(id, _)| *id) else {
        panic!("the palette has a window")
    };
    let shown = outs
        .iter()
        .flat_map(|out| &out.commands)
        .filter_map(|(id, command)| match command {
            ViewportCommand::Visible(shown) if *id == palette => Some(*shown),
            _ => None,
        })
        .next_back();
    assert_eq!(shown, Some(true), "the palette shows again once the popup is lifted");
}

/// A popup in a settled document view is lifted when a palette opens over it after the document's pass.
#[trial]
fn a_document_menu_in_a_settled_view_lifts_when_a_palette_opens() {
    for audit in [false, true] {
        a_document_menu_lifts_after_its_view_replays(audit);
    }
}

#[trial]
fn a_translucent_windows_document_popup_keeps_its_palette_clear() {
    let shell = ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows));
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
    let place = Rect::from_min_size(Pos2::ZERO + MenuUnderPalette::ORIGIN, Vec2::splat(300.0));
    windows.root_info(ViewportInfo { inner_rect: Some(place), focused: Some(true), ..ViewportInfo::default() });
    let frame = |menu: bool| {
        windows.child_info(ViewportInfo { inner_rect: Some(place), outer_rect: Some(place), focused: Some(false), ..ViewportInfo::default() });
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
            Palette::new("document", Some(WindowSpec::document())).show(ui, |ui, _| {
                if menu {
                    let mut props = menu_layer();
                    if let Mount::Layer(overlay) = &mut props.mount {
                        overlay.opacity = 0.8;
                    }
                    Modal { common: Common::new(), props }.id_salt("menu").show(ui, |ui, _| {
                        ui.label("Document popup");
                    });
                }
            });
        })
    };
    for _ in 0..4 {
        frame(false);
    }
    let mut shown = true;
    for index in 0..5 {
        let out = frame(true);
        shown = MenuUnderPalette::palette_shown(&out, shown);
        let (document, _) = builder_titled(&out, "document");
        assert!(texts_of(&out, document).iter().any(|(text, _)| text == "Document popup"));
        assert!(!shown, "frame {index}: the overlapping palette stays out of the document popup's way");
    }
    for _ in 0..5 {
        shown = MenuUnderPalette::palette_shown(&frame(false), shown);
    }
    assert!(shown, "closing the document popup restores the palette");
}

fn a_document_menu_lifts_after_its_view_replays(audit: bool) {
    use craft_ui::contract::MemoView;
    use craft_ui::testing::{audit_replays, in_audit_run};

    // The view body counts real runs while the audit may also run it to compare a replay.
    thread_local!(static MENU_RUNS: Cell<u32> = const { Cell::new(0) });

    MENU_RUNS.set(0);
    let windows = on_x11();
    audit_replays(&windows.ctx, audit);
    let origin = MenuUnderPalette::ORIGIN;
    windows.root_info(ViewportInfo {
        focused: Some(true),
        inner_rect: Some(Rect::from_min_size(Pos2::ZERO + origin, Vec2::new(800.0, 600.0))),
        ..ViewportInfo::default()
    });
    let place = Rect::from_min_size(Pos2::ZERO + origin, Vec2::splat(300.0));
    let show_palette = Cell::new(false);
    let frame = || {
        windows.child_info(ViewportInfo { focused: Some(false), inner_rect: Some(place), outer_rect: Some(place), ..ViewportInfo::default() });
        windows.frame(vec![], vec![], |ui| {
            Palette::new("document", Some(WindowSpec::document())).show(ui, |ui, _| {
                let _ = MemoView::new("menu", 1_u32, |_: &mut u32, ui: &mut egui::Ui| {
                    if !in_audit_run(ui.ctx()) {
                        MENU_RUNS.set(MENU_RUNS.get() + 1);
                    }
                    let closed = RefCell::new(Vec::new());
                    Capture { common: Common::new(), props: menu_layer(), closed: &closed }.id_salt("menu").show(ui, |ui, _| {
                        ui.label("Item");
                    });
                })
                .show(ui);
            });
            if show_palette.get() {
                Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
            }
        })
    };
    for _ in 0..8 {
        frame();
    }
    let settled = MENU_RUNS.get();
    frame();
    assert!(settled > 0 && MENU_RUNS.get() == settled, "the idle menu's view replays");
    show_palette.set(true);
    let opening = frame();
    assert!(opening.root_repaint.is_zero(), "opening the palette schedules another root pass");
    frame();
    let out = frame();
    assert!(
        out.builders.iter().any(|(_, builder)| builder.title.as_deref().is_some_and(|title| title.starts_with("layer "))),
        "the document popup shows above the palette"
    );
}

/// A menu that opens away from every palette opens no window in any frame, and a palette moved over it later puts it in
/// one.
#[trial]
fn a_root_menu_opens_a_window_only_under_a_palette() {
    let bed = MenuUnderPalette::in_windows(on_x11());
    bed.palette.set(Rect::from_min_size(Pos2::new(700.0, 400.0), Vec2::splat(100.0)));
    for _ in 0..2 {
        bed.frame(vec![]);
    }
    bed.open.set(true);
    for frame in 0..4 {
        let out = bed.frame(vec![]);
        assert!(MenuUnderPalette::lifted(&out).is_none(), "the menu stays in the main window alone in frame {frame} after it opens");
        assert!(texts_of(&out, ViewportId::ROOT).iter().any(|(text, _)| text == "Item"), "the menu is open in frame {frame}");
    }
    bed.palette.set(Rect::from_min_size(Pos2::ZERO + MenuUnderPalette::ORIGIN, Vec2::splat(300.0)));
    bed.frame(vec![]);
    assert!(MenuUnderPalette::lifted(&bed.frame(vec![])).is_some(), "the menu shows above the palette");
}

/// A click in the menu's window above the palette runs the menu's row in the main window, and is no press outside the
/// menu; one in the palette beside it closes the menu.
#[trial]
fn a_click_on_a_root_menu_above_a_palette_runs_its_row() {
    let bed = MenuUnderPalette::open();
    let window = bed.window();
    let at = bed.row_in(window);
    for events in [vec![moved(at)], vec![press(at)], vec![release(at)], vec![]] {
        bed.windows.send(window, events);
        bed.frame(vec![]);
    }
    bed.frame(vec![]);
    assert_eq!(bed.row.borrow().activations, 1, "the row ran once");
    assert_eq!(*bed.closed.borrow(), [], "the click is inside the menu");
    let Some(palette) = bed.frame(vec![]).builders.iter().find(|(_, builder)| builder.title.as_deref() == Some("tool")).map(|(id, _)| *id) else {
        panic!("the palette shows")
    };
    let beside = Pos2::new(280.0, 280.0);
    bed.windows.send(palette, vec![moved(beside), press(beside), release(beside)]);
    bed.frame(vec![]);
    bed.frame(vec![]);
    assert_eq!(bed.closed.borrow().first(), Some(&CloseReason::Outside), "a press in the palette closes the menu");
}

/// A drag from the palette over the main window's menu, which shows in a window above the palette, reaches the main
/// window there; once the menu's window is minimized, the palette covers the main window at that point again.
#[trial]
fn a_drag_over_a_lifted_menu_reaches_its_window_until_the_menus_window_is_minimized() {
    let bed = MenuUnderPalette::in_windows(on_x11());
    bed.drag_source.set(true);
    let Some(palette) = bed.frame(vec![]).builders.iter().find(|(_, builder)| builder.title.as_deref() == Some("tool")).map(|(id, _)| *id) else {
        panic!("the palette shows")
    };
    // The palette lies at the main window's content origin, so a point has the same coordinates in both windows.
    let from = Pos2::new(250.0, 250.0);
    for events in [vec![moved(from)], vec![press(from)], vec![moved(from - Vec2::splat(20.0))], vec![moved(from - Vec2::splat(40.0))]] {
        bed.windows.send(palette, events);
        bed.frame(vec![]);
    }
    bed.open.set(true);
    bed.frame(vec![]);
    let window = bed.window();
    let row = bed.row.borrow().rect.center();
    bed.windows.send(palette, vec![moved(row)]);
    bed.frame(vec![]);
    bed.frame(vec![]);
    assert!(bed.foreign.get().is_some(), "the menu's window shows the main window over the palette at the row");
    // The menu's window reports the same place in points of another scale.
    let facts = bed.windows.facts(window);
    let halved = |rect: Option<Rect>| rect.map(|rect| Rect::from_min_max(rect.min * 0.5, rect.max * 0.5));
    let scaled = ViewportInfo {
        inner_rect: halved(facts.inner_rect),
        outer_rect: halved(facts.outer_rect),
        native_pixels_per_point: Some(2.0),
        ..facts.clone()
    };
    bed.windows.own_info(window, scaled);
    bed.frame(vec![]);
    assert!(bed.foreign.get().is_some(), "at another scale the menu's window still lies over the palette at the row");
    bed.windows.own_info(window, ViewportInfo { minimized: Some(true), ..facts });
    bed.frame(vec![]);
    bed.frame(vec![]);
    assert_eq!(bed.foreign.get(), None, "with the menu's window minimized, the palette covers the main window at the row");
    bed.windows.send(palette, vec![release(row)]);
    bed.frame(vec![]);
}

/// Which of two overlapping windows gets the pointer of a drag from a third: a window at the top native level covers one
/// that is not there, whatever level put it there and whether the app opened it or it is the main window. Of two windows
/// at the same native level the one with the focus, here the main window, covers the other. On Windows the main window owns
/// its palettes, which stand above it at any level of its own. One of the two always gets the pointer, and never both.
#[trial]
fn a_window_covers_another_for_a_foreign_drag_by_their_native_levels() {
    let levels = [WindowLevel::Normal, WindowLevel::Palette, WindowLevel::AlwaysOnTop];
    let top = |level| level != WindowLevel::Normal;
    for os in [Os::Linux, Os::Mac, Os::Windows] {
        for (main, tool) in levels.into_iter().flat_map(|main| levels.map(|tool| (main, tool))) {
            // The main window follows the last level sent, not the other one sent before; raising it keeps its level.
            let before = if top(main) { WindowLevel::Normal } else { WindowLevel::Palette };
            for raise in [false, true] {
                let mut actions = vec![WindowAction::SetLevel(before), WindowAction::SetLevel(main)];
                actions.extend(raise.then_some(WindowAction::Raise));
                let ForeignDrag { over_main, over_tool, .. } = ForeignDrag::run(&Desks { os, ..Desks::default() }, actions, tool);
                let owned = os == Os::Windows && tool == WindowLevel::Palette;
                let case = format!("{os:?}, main window {before:?} then {main:?}, raised: {raise}, tool window {tool:?}");
                assert_eq!(over_main.is_some(), !owned && (top(main) || !top(tool)), "the main window gets the pointer: {case}");
                assert_eq!(over_tool, over_main.is_none(), "the tool window gets the pointer: {case}");
            }
        }
    }
}

/// Of four windows, without owners, with one or two palettes of one and with a palette of a palette, from every order and
/// for every order the system may tell of some of them: the told windows are in the order told, no window is lost, none is
/// behind its owner, one without owners and palettes keeps its place among the told ones, and two of one owner or none keep
/// their order.
#[trial]
fn windows_the_system_does_not_tell_of_never_change_the_order_it_tells() {
    let [main, palette, other, document] = ["main", "palette", "other", "document"].map(ViewportId::from_hash_of);
    let windows = [main, palette, other, document];
    let orders = |of: &[ViewportId]| {
        let mut orders = vec![Vec::new()];
        for window in of {
            orders = orders
                .iter()
                .flat_map(|order: &Vec<ViewportId>| (0..=order.len()).map(|at| [&order[..at], &[*window], &order[at..]].concat()))
                .collect();
        }
        orders
    };
    // Each with the windows it is kept above, as Windows keeps them: an owner's owners too.
    let ownerships = [
        vec![],
        vec![(palette, vec![main])],
        vec![(palette, vec![main]), (other, vec![main])],
        vec![(palette, vec![main]), (other, vec![palette, main])],
    ];
    for owned in ownerships {
        let owners = |window: ViewportId| owned.iter().find(|(known, _)| *known == window).map(|(_, owners)| owners.clone()).unwrap_or_default();
        let group = |window: ViewportId| owners(window).last().copied().unwrap_or(window);
        let place = |order: &[ViewportId], window: ViewportId| order.iter().position(|placed| *placed == window);
        let in_groups = |order: &[ViewportId]| {
            owned.iter().all(|(window, owners)| {
                owners.iter().all(|owner| place(order, *window).zip(place(order, *owner)).is_none_or(|(window, owner)| window > owner))
            })
        };
        for part in 0..16 {
            let part: Vec<ViewportId> = windows.iter().enumerate().filter(|(at, _)| part >> at & 1 == 1).map(|(_, window)| *window).collect();
            for told in orders(&part).into_iter().filter(|told| in_groups(told)) {
                for order in orders(&windows) {
                    let result = corrected_window_order(&order, &told, owners);
                    let kept: Vec<ViewportId> = result.iter().copied().filter(|window| told.contains(window)).collect();
                    assert_eq!(kept, told, "from {order:?}");
                    assert!(result.len() == 4 && windows.iter().all(|window| result.contains(window)), "{result:?} from {order:?} and {told:?}");
                    assert!(in_groups(&result), "{result:?} from {order:?} and {told:?}");
                    let untold = |window: &ViewportId| !told.contains(window) && !owned.iter().any(|(_, owners)| owners.contains(window));
                    for (a, b) in windows.iter().flat_map(|a| windows.iter().map(move |b| (a, b))) {
                        if a != b && untold(a) && untold(b) && owners(*a) == owners(*b) {
                            let in_front = |order: &[ViewportId]| place(order, *a) > place(order, *b);
                            assert_eq!(in_front(&result), in_front(&order), "{a:?} and {b:?} in {result:?} from {order:?} and {told:?}");
                        }
                    }
                    for alone in windows.iter().filter(|window| {
                        !told.contains(window) && group(**window) == **window && !owned.iter().any(|(_, owners)| owners.contains(window))
                    }) {
                        let behind =
                            |order: &[ViewportId]| order.iter().take_while(|window| *window != alone).filter(|window| told.contains(window)).count();
                        assert_eq!(behind(&result), behind(&order), "{alone:?} in {result:?} from {order:?} and {told:?}");
                    }
                }
            }
        }
    }
}

/// Two palettes over the main window, all three at one level and place, with a drag that can cross from one to another.
struct DragOverWindows {
    system: Arc<FakeSystem>,
    desk: Windows,
    /// The main window and the palettes.
    windows: [ViewportId; 3],
    /// The titles the palettes' builders carry.
    titles: Cell<[&'static str; 2]>,
    /// Whether the palettes are in the taskbar. The window system gets a new window when that changes.
    in_taskbar: Cell<bool>,
}

impl DragOverWindows {
    const PLACE: Rect = Rect { min: Pos2::ZERO, max: Pos2::new(400.0, 300.0) };

    fn new(backend: Backend, titles: [&'static str; 2]) -> Self {
        let system = Arc::new(FakeSystem::new());
        let desk = Windows::with(InstallSpec::new(linux_on(backend), Arc::clone(&system) as _));
        let info = |focused| ViewportInfo {
            focused: Some(focused),
            inner_rect: Some(Self::PLACE),
            outer_rect: Some(Self::PLACE),
            ..ViewportInfo::default()
        };
        desk.root_info(info(true));
        desk.child_info(info(false));
        let mut trial = DragOverWindows { system, desk, windows: [ViewportId::ROOT; 3], titles: Cell::new(titles), in_taskbar: Cell::new(true) };
        let out = trial.frame(vec![], None);
        trial.windows = [ViewportId::ROOT, builder_titled(&out, titles[0]).0, builder_titled(&out, titles[1]).0];
        trial
    }

    fn frame(&self, events: Vec<Event>, drag_from: Option<egui::Id>) -> Out {
        self.desk.frame(events, vec![], |ui| {
            for (key, title) in ["first", "second"].into_iter().zip(self.titles.get()) {
                let spec = WindowSpec::document().level(WindowLevel::Normal).taskbar(self.in_taskbar.get());
                Palette::new(key, Some(spec)).label(title).show(ui, |ui, _| {
                    ui.allocate_exact_size(Self::PLACE.size(), egui::Sense::hover());
                });
            }
            if let Some(source) = drag_from {
                use craft_ui::runtime::drag::DragPreview;
                let env = craft_ui::runtime::env::Env::of(ui);
                craft_ui::runtime::drag::start(ui.ctx(), source, &env.view(), Arc::new(7_u32), Vec::new(), DragPreview::None);
            }
        })
    }

    fn drag(&self) {
        let at = Self::PLACE.center();
        self.frame(vec![moved(at), press(at)], None);
        self.frame(vec![moved(at + Vec2::splat(20.0))], Some(egui::Id::unique("dragged")));
        self.frame(vec![], None);
        assert!(craft_ui::runtime::drag::active::<u32>(&self.desk.ctx).is_some(), "the drag runs");
    }
}

/// On X11 the palettes are found in the window manager's order by the titles they have now, whether a builder or the app's
/// action gave them: winit reports none of them back. The main window is found by its id once the host has it, whatever its
/// title, and one title is then enough for a palette that shares it.
#[cfg(target_os = "linux")]
#[trial]
fn on_x11_a_drag_finds_the_windows_in_the_told_order_by_their_titles_and_the_main_one_by_its_id() {
    use craft_window::native::{NativeWindow, X11Window};
    let trial = DragOverWindows::new(Backend::X11, ["Layers", "Swatches"]);
    let [main, layers, swatches] = trial.windows;
    let host = WindowHost::of(&trial.desk.ctx);
    let retitle = |window, title: &str| assert!(host.act(window, WindowAction::SetTitle(title.to_owned())));
    let titled = |title: &str| NativeWindow::on_x11(title).expect("a title");
    let told = |order: [NativeWindow; 3]| {
        trial.system.set_window_order(Some(order.to_vec()));
        trial.frame(vec![], None);
        trial.frame(vec![], None);
        host.viewports_at(DragOverWindows::PLACE.center())
    };
    let root = NativeWindow::of_x11_id(7).expect("an X11 window");
    craft_ui::runtime::windows::note_x11_root(&trial.desk.ctx, || None);
    craft_ui::runtime::windows::note_x11_root(&trial.desk.ctx, || X11Window::stand_in(7));
    trial.drag();
    assert_eq!(told([titled("Swatches"), root.clone(), titled("Layers")]), [swatches, main, layers]);
    assert_eq!(told([titled("Layers"), root.clone(), titled("Swatches")]), [layers, main, swatches]);
    trial.titles.set(["Layers", "Brushes"]);
    trial.frame(vec![], None);
    assert_eq!(told([titled("Brushes"), root.clone(), titled("Layers")]), [swatches, main, layers], "a new builder title");
    retitle(layers, "Channels");
    assert_eq!(told([titled("Channels"), root.clone(), titled("Brushes")]), [layers, main, swatches], "a palette the app gave a title");
    retitle(main, "Brushes");
    assert_eq!(told([titled("Brushes"), root.clone(), titled("Channels")]), [swatches, main, layers], "the main window has a palette's title");
}

/// A window has the title of its builder once that title changes or the window system gets a new window for it, so a title
/// the app gave it before is sent again.
#[trial]
fn a_title_the_app_gave_a_window_is_sent_again_after_its_builder_replaced_it() {
    let trial = DragOverWindows::new(Backend::X11, ["Layers", "Swatches"]);
    let [_, layers, _] = trial.windows;
    let sends = || {
        assert!(WindowHost::of(&trial.desk.ctx).act(layers, WindowAction::SetTitle("Channels".to_owned())));
        trial.frame(vec![], None).commands.contains(&(layers, ViewportCommand::Title("Channels".to_owned())))
    };
    assert_eq!([sends(), sends()], [true, false], "once");
    trial.titles.set(["Layers (2)", "Swatches"]);
    trial.frame(vec![], None);
    assert_eq!([sends(), sends()], [true, false], "after a new builder title");
    trial.in_taskbar.set(false);
    trial.frame(vec![], None);
    assert_eq!([sends(), sends()], [true, false], "after a new window");
}

/// The window system tells its order only while a drag can cross windows, and a Wayland app does not ask: it would connect
/// to the X server that runs beside the compositor.
#[trial]
fn a_wayland_app_never_asks_for_the_order_of_its_windows() {
    for (backend, asks) in [(Backend::X11, true), (Backend::Wayland, false)] {
        let trial = DragOverWindows::new(backend, ["Layers", "Swatches"]);
        for (window, number) in trial.windows.into_iter().zip(1..) {
            set_native_window(&trial.desk.ctx, window, Some(craft_window::native::NativeWindow::stand_in(number)));
        }
        trial.frame(vec![], None);
        assert_eq!(trial.system.order_asked(), 0, "{backend:?}: no drag");
        trial.drag();
        assert_eq!(trial.system.order_asked() > 0, asks, "{backend:?}");
    }
}

/// The windows under a point, from the one in front: by their level, then the one that has the focus, then by which came in
/// front last. A window does as it opens, is pressed, gets the focus, is shown again or takes its level back, the palettes
/// that did not leave theirs staying behind it. A window the app raised comes before the one that has the focus as long as
/// that one is not pressed and no other gets it, also one raised in the frame in which another gets the focus. Raising one
/// that stands above every window changes nothing, and neither does a main window that left its level and came back on X11,
/// where the window system does not tell what that does. A press counts when it arrives, also one that waits for a later
/// frame behind another or only dismisses a menu. While the app is away on X11 its palettes stand under every ordinary
/// window. On Windows the main window's palette is above it at one level and comes along with it.
#[trial]
fn overlapping_windows_are_listed_in_the_order_they_came_in_front() {
    #[derive(Clone, Copy, Debug)]
    enum Step {
        Open,
        Focus(&'static str),
        Press(&'static str),
        Raise(&'static str),
        /// The first gets the focus, and in the same frame the app raises the second.
        FocusAndRaise(&'static str, &'static str),
        /// In one frame, a double click in the first and then a click in the second, which gets the focus.
        DoubleClickAndPress(&'static str, &'static str),
        /// A click in the main window that only dismisses its menu.
        DismissMenuInMain,
        /// The app puts the main window above every window and back.
        MainOnTopAndBack,
        Away,
        Back,
        MainMinimizedAndRestored,
    }
    use Step::{
        Away, Back, DismissMenuInMain, DoubleClickAndPress, Focus, FocusAndRaise, MainMinimizedAndRestored, MainOnTopAndBack, Open, Press, Raise,
    };
    const PLACE: Rect = Rect { min: Pos2::ZERO, max: Pos2::new(400.0, 300.0) };
    let x11 = [
        (Open, ["palette", "top", "main", "document"]),
        (Focus("top"), ["top", "palette", "main", "document"]),
        (Away, ["top", "main", "document", "palette"]),
        (Back, ["top", "palette", "main", "document"]),
        (Press("top"), ["top", "palette", "main", "document"]),
        (Focus("document"), ["top", "palette", "document", "main"]),
        (Raise("palette"), ["top", "palette", "document", "main"]),
        (Raise("main"), ["top", "palette", "main", "document"]),
        (MainMinimizedAndRestored, ["palette", "top", "main", "document"]),
        (Focus("top"), ["top", "palette", "main", "document"]),
        (FocusAndRaise("document", "main"), ["top", "palette", "main", "document"]),
        (DoubleClickAndPress("top", "palette"), ["palette", "top", "main", "document"]),
        (Raise("document"), ["palette", "top", "document", "main"]),
        (MainOnTopAndBack, ["palette", "top", "document", "main"]),
        (Focus("main"), ["palette", "top", "main", "document"]),
        (Raise("document"), ["palette", "top", "document", "main"]),
        (DismissMenuInMain, ["palette", "top", "main", "document"]),
    ];
    let windows = [
        (Open, ["top", "palette", "main", "document"]),
        (Focus("document"), ["top", "document", "palette", "main"]),
        (Raise("main"), ["top", "palette", "main", "document"]),
        (Raise("document"), ["top", "document", "palette", "main"]),
        (Focus("palette"), ["top", "palette", "main", "document"]),
    ];
    let mut wrong = Vec::new();
    for (os, steps) in [(Os::Linux, x11.as_slice()), (Os::Windows, windows.as_slice())] {
        let system = Arc::new(FakeSystem::new());
        let desk = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::clone(&system) as _));
        let info =
            |focused: bool| ViewportInfo { focused: Some(focused), inner_rect: Some(PLACE), outer_rect: Some(PLACE), ..ViewportInfo::default() };
        let (menu, in_main) = (Cell::new(false), RefCell::new(Vec::new()));
        let frame = || {
            desk.frame(in_main.take(), vec![], |ui| {
                if menu.get() {
                    let overlay = Overlay::menu().dismiss(Dismiss::new().outside(Outside::Absorb).modal(false));
                    let props = ContainerProps::new().mount(Mount::Layer(layer_at_the_menu(overlay)));
                    Modal { common: Common::new(), props }.id_salt("menu").show(ui, |ui, _| {
                        ui.label("Menu");
                    });
                }
                let specs = [
                    ("document", WindowSpec::document()),
                    ("top", WindowSpec::tool().level(WindowLevel::AlwaysOnTop)),
                    ("palette", WindowSpec::tool()),
                ];
                for (title, spec) in specs {
                    Palette::new(title, Some(spec)).show(ui, |ui, _| {
                        ui.allocate_exact_size(PLACE.size(), egui::Sense::hover());
                    });
                }
            })
        };
        desk.root_info(info(true));
        desk.child_info(info(false));
        let out = frame();
        let named = ["document", "top", "palette"].map(|title| (title, builder_titled(&out, title).0));
        let named = [named[0], named[1], named[2], ("main", ViewportId::ROOT)];
        let window = |name: &str| named.iter().find(|(known, _)| *known == name).expect("a window of the trial").1;
        let host = WindowHost::of(&desk.ctx);
        let click = || vec![moved(PLACE.center()), press(PLACE.center()), release(PLACE.center())];
        let focus = |name: &str| {
            for (known, id) in named {
                if id == ViewportId::ROOT { desk.root_info(info(known == name)) } else { desk.own_info(id, info(known == name)) }
            }
        };
        for (step, expected) in steps {
            match *step {
                Open => {}
                Focus(name) => focus(name),
                Press(name) => desk.send(window(name), click()),
                DoubleClickAndPress(name, pressed) => {
                    desk.send(window(name), [click(), click()].concat());
                    desk.send(window(pressed), click());
                    focus(pressed);
                }
                DismissMenuInMain => {
                    menu.set(true);
                    for _ in 0..3 {
                        frame();
                    }
                    in_main.replace(click());
                    frame();
                    menu.set(false);
                }
                MainOnTopAndBack => {
                    assert!(host.act(ViewportId::ROOT, WindowAction::SetLevel(WindowLevel::AlwaysOnTop)));
                    frame();
                    assert!(host.act(ViewportId::ROOT, WindowAction::SetLevel(WindowLevel::Normal)));
                }
                FocusAndRaise(name, raised) => {
                    focus(name);
                    assert!(host.act(window(raised), WindowAction::Raise));
                }
                Raise(name) => assert!(host.act(window(name), WindowAction::Raise)),
                Away => system.set_app_active(Some(false)),
                Back => system.set_app_active(Some(true)),
                MainMinimizedAndRestored => {
                    desk.root_info(ViewportInfo { minimized: Some(true), ..info(false) });
                    for _ in 0..3 {
                        frame();
                    }
                    desk.root_info(info(false));
                }
            }
            for _ in 0..3 {
                frame();
            }
            let under = host.viewports_at(PLACE.center());
            let under: Vec<&str> = under.iter().filter_map(|id| named.iter().find(|(_, known)| known == id)).map(|(name, _)| *name).collect();
            if under != *expected {
                wrong.push(format!("{os:?}, {step:?}: {under:?}, not {expected:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A palette covers the main window exactly where it lies on the desktop, whatever the scales of the monitors the
/// palette, the main window and the window the drag started in are on, and whether the system tells the pointer or the
/// drag's own window does: under the pointer it keeps the drag and the drop from the main window, and elsewhere the main
/// window gets both. The palette lies near the desktop's origin or far from it, so that a point or a rect read at the
/// scale of another window falls on it or beside it.
#[trial]
fn a_palette_covers_the_main_window_where_it_lies_at_every_scale() {
    let near = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::splat(100.0));
    let far = Rect::from_min_size(Pos2::new(500.0, 500.0), Vec2::splat(200.0));
    // The scales of the drag's own window, the main window and the palette.
    let scales =
        [[1.0, 1.0, 1.0], [1.0, 1.0, 2.0], [1.0, 2.0, 1.0], [1.0, 2.0, 2.0], [2.0, 1.0, 1.0], [2.0, 1.0, 2.0], [2.0, 2.0, 1.0], [2.0, 2.0, 2.0]];
    // Windows and macOS tell the pointer; on Linux the drag's own window does. On macOS the scales change nothing.
    let cases = scales.iter().flat_map(|scales| [(Os::Windows, true, *scales), (Os::Linux, false, *scales)]);
    let mac = [[1.0, 2.0, 1.0], [2.0, 1.0, 2.0]].map(|scales| (Os::Mac, true, scales));
    for (os, system, [source, main, tool]) in cases.chain(mac) {
        for tool_px in [near, far] {
            for (pointer_px, covered) in [(tool_px.center(), true), (Pos2::new(300.0, 300.0), false)] {
                let desks = Desks { os, source, main, tool, tool_px, pointer_px, system, ..Desks::default() };
                let ForeignDrag { over_main, dropped, .. } = ForeignDrag::run(&desks, Vec::new(), WindowLevel::Palette);
                assert_eq!((over_main.is_some(), dropped.len()), (!covered, usize::from(!covered)), "the main window's hover and drops: {desks:?}");
            }
        }
    }
}

/// A drag reaches another window at the pointer in that window's own points, whatever the scales of the two windows'
/// monitors and whether the system tells the pointer or the drag's own window does: over a narrow target far from the
/// desktop's origin the hover and the drop are at the pointer, a release beside the target drops nothing, and the drag's
/// own window reads the end where its button went up.
#[trial]
fn a_drop_in_another_window_lands_at_the_pointer_at_every_scale() {
    let main_px = Rect::from_min_size(Pos2::new(3000.0, 500.0), Vec2::new(800.0, 600.0));
    let target = Rect::from_min_size(Pos2::new(100.0, 60.0), Vec2::splat(40.0));
    // Off the target's centre, so that a drop placed there differs from one at the pointer.
    let (inside, beside) = (Pos2::new(110.0, 75.0), Pos2::new(143.0, 75.0));
    for (source, main) in [(1.0, 2.0), (1.5, 1.0), (2.0, 1.5)] {
        let px = |at: Pos2| main_px.min + at.to_vec2() * main;
        for (os, system, release) in [(Os::Windows, true, inside), (Os::Linux, false, inside), (Os::Linux, false, beside)] {
            let (pointer_px, release_px) = (px(inside), Some(px(release)));
            let desks = Desks { os, source, main, main_px, target, pointer_px, release_px, system, ..Desks::default() };
            let ForeignDrag { over_main, dropped, released, ended, .. } = ForeignDrag::run(&desks, Vec::new(), WindowLevel::Palette);
            assert!(near(over_main, inside), "the hover is at the pointer: {over_main:?}, {desks:?}");
            let taken = release == inside;
            assert_eq!(dropped.len(), usize::from(taken), "only a release on the target drops: {desks:?}");
            assert!(dropped.iter().all(|at| near(Some(*at), inside)), "the drop is at the pointer: {dropped:?}, {desks:?}");
            let (took, at) = ended.expect("the drag's own window reads the end");
            assert_eq!(took, taken, "the end tells whether the drop was taken: {desks:?}");
            assert!(near(Some(at), released), "the end is where the button went up, {released:?}: {at:?}, {desks:?}");
        }
    }
}

/// A button let go over a palette drops nothing in the main window under it, though the drag's last move was over the
/// main window's own target, which then still stands as the one a drop would go to.
#[trial]
fn a_release_over_a_palette_does_not_reach_the_target_hovered_before_it() {
    let desks = Desks { source: 2.0, tool: 1.5, pointer_px: Pos2::new(600.0, 600.0), ..Desks::default() };
    let desks = Desks { release_px: Some(desks.tool_px.center()), ..desks };
    let ForeignDrag { over_main, dropped, released, ended, .. } = ForeignDrag::run(&desks, Vec::new(), WindowLevel::Palette);
    assert!(near(over_main, desks.pointer_px), "the drag is over the main window before the release: {over_main:?}");
    assert_eq!(dropped, [], "the main window takes no drop aimed at the palette over it");
    let (took, at) = ended.expect("the drag's own window reads the end");
    assert!(!took && near(Some(at), released), "no target took the release at {released:?}: {at:?}");
}

/// A window the app moves by its title row takes the scale of the monitor it reaches while the pointer rests, where only
/// that window tells the pointer (X11): the pointer stays at its place on the desktop, so the window under it keeps the
/// drag and takes the drop there, though the release repeats the pointer's place in the window from before its last step.
/// A pointer move in the release's own pass moves the drop, and the main window then needs a frame more to find its target
/// there. A step of the window that comes after the release changes nothing.
#[trial]
fn a_moved_window_that_changes_its_scale_keeps_the_pointer_where_it_is() {
    let main_px = Rect::from_min_size(Pos2::new(3000.0, 500.0), Vec2::new(800.0, 600.0));
    let target = Rect::from_min_size(Pos2::new(100.0, 60.0), Vec2::splat(40.0));
    let inside = Pos2::new(110.0, 75.0);
    for (source, reached) in [(1.0, 2.0), (2.0, 1.0)] {
        let pointer_px = main_px.min + inside.to_vec2() * reached;
        for (to, then) in [None, Some(Pos2::new(125.0, 80.0))].into_iter().flat_map(|to| [None, Some(Then::SourceMoves)].map(|then| (to, then))) {
            let release_px = to.map(|to| main_px.min + to.to_vec2() * reached);
            let desks = Desks { source, main: reached, main_px, target, pointer_px, release_px, reaches: Some(reached), then, ..Desks::default() };
            let ForeignDrag { over_main, dropped, released, ended, .. } = ForeignDrag::run(&desks, Vec::new(), WindowLevel::Palette);
            assert!(near(over_main, inside), "the hover stays at the pointer: {over_main:?}, {desks:?}");
            let at = to.unwrap_or(inside);
            assert!(dropped.len() == 1 && near(dropped.first().copied(), at), "one drop, at the pointer: {dropped:?}, {desks:?}");
            let (took, at) = ended.expect("the moved window reads the end");
            // In the points of the window where it lies as the drop is delivered.
            let released = released - then.map_or(Vec2::ZERO, |_| ForeignDrag::STEP / reached);
            assert!(took && near(Some(at), released), "the end is where the button went up, {released:?}: {at:?}, {desks:?}");
        }
    }
}

/// Once the button went up over a target, the drag is over and nothing that happens before the drop is delivered takes it
/// away: a palette that comes over the target or opens there, the drag's window losing the focus, an Escape, a move of the
/// target's window or of the drag's, a second press. That holds for a target in another window and in the drag's own, also
/// in a drag for the front window only, and the target takes the drop where the button went up.
#[trial]
fn nothing_that_happens_between_the_release_and_the_delivery_takes_a_drop_away() {
    let events = [Then::Covers, Then::Opens, Then::LosesFocus, Then::Escapes, Then::TargetMoves, Then::SourceMoves, Then::PressesAgain];
    let target = Rect::from_min_size(Pos2::new(300.0, 300.0), Vec2::splat(200.0));
    let mut wrong = Vec::new();
    for (os, system) in [(Os::Linux, false), (Os::Windows, true), (Os::Mac, true)] {
        for (front_window, within) in [(false, false), (false, true), (true, false), (true, true)] {
            for then in events {
                // The drag's own window lies at x 2000.
                let pointer_px = target.center() + if within { Vec2::new(2000.0, 0.0) } else { Vec2::ZERO };
                let desks = Desks { os, system, target, pointer_px, front_window, within, then: Some(then), ..Desks::default() };
                let ForeignDrag { dropped, delivered_at, ended, .. } = ForeignDrag::run(&desks, Vec::new(), WindowLevel::Palette);
                // A target in a window that moved is asked at the same place on the desktop.
                let moved_by = if then == Then::TargetMoves && !within { ForeignDrag::STEP } else { Vec2::ZERO };
                let expected = target.center() - moved_by;
                // Where the system tells no pointer, the drag's own window tells it, from the place it has now.
                let told_anew = then == Then::SourceMoves && !system;
                let pointer_there = within || if told_anew { delivered_at.is_some() } else { near(delivered_at, expected) };
                if dropped != [expected] || !pointer_there || !ended.is_some_and(|(took, _)| took) {
                    let place = if within { "its own" } else { "another" };
                    wrong.push(format!(
                        "{os:?}, {then:?}, a target in {place} window, front window only: {front_window}: dropped {dropped:?}, ended {ended:?}, pointer {delivered_at:?}"
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "the target takes the drop where the button went up:\n{}", wrong.join("\n"));
}

/// Whether `at` is `place`, but for the rounding between points and pixels.
fn near(at: Option<Pos2>, place: Pos2) -> bool {
    at.is_some_and(|at| at.distance(place) < 0.1)
}

/// Three windows on the desktop, in the space they share, and the scales of the monitors they are on.
#[derive(Debug)]
struct Desks {
    os: Os,
    /// The scales of the window the drag starts in, the main window and the tool window.
    source: f32,
    main: f32,
    tool: f32,
    /// Where the main window lies, and its target in its own points.
    main_px: Rect,
    target: Rect,
    /// Where the tool window lies.
    tool_px: Rect,
    /// Where the drag's pointer goes.
    pointer_px: Pos2,
    /// Where its button is let go, with no pointer move there before, except one in the release's own pass for a moved
    /// window; `None` for where the pointer went.
    release_px: Option<Pos2>,
    /// The drag moves its own window by the title row, and once the pointer rests the window reports itself there at
    /// this scale. `None`: the drag starts in the window's body and the window stays.
    reaches: Option<f32>,
    /// Whether the system tells the pointer, as Windows and macOS do; otherwise the drag's own window tells it.
    system: bool,
    /// Whether the drag is for the front window only.
    front_window: bool,
    /// Whether the target is in the drag's own window instead of the main one.
    within: bool,
    /// What happens between the release and the delivery of the drop.
    then: Option<Then>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Then {
    /// The tool window moves over the place of the release.
    Covers,
    /// Another palette opens there.
    Opens,
    /// The drag's own window loses the focus.
    LosesFocus,
    Escapes,
    /// The window with the target moves.
    TargetMoves,
    /// The drag's own window moves.
    SourceMoves,
    /// The button goes down again in the drag's own window.
    PressesAgain,
}

impl Default for Desks {
    fn default() -> Self {
        let tool_px = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::splat(200.0));
        let whole = Rect::from_min_size(Pos2::ZERO, Vec2::splat(1000.0));
        Desks {
            os: Os::Linux,
            source: 1.0,
            main: 1.0,
            tool: 1.0,
            main_px: whole,
            target: whole,
            tool_px,
            pointer_px: tool_px.center(),
            release_px: None,
            reaches: None,
            system: false,
            front_window: false,
            within: false,
            then: None,
        }
    }
}

/// What a drag from one window did over the two others.
struct ForeignDrag {
    /// Where the main window had the pointer while the button was down, in its own points; `None` when it had none.
    over_main: Option<Pos2>,
    /// Whether the tool window got the pointer then.
    over_tool: bool,
    /// The drops the main window's target took, each where the target accepted it.
    dropped: Vec<Pos2>,
    /// Where the main window had the pointer in the frame after the release, in which a target in it takes the drop.
    delivered_at: Option<Pos2>,
    /// Where the button went up in the drag's own window.
    released: Pos2,
    /// The end the drag's own window read: whether a target took the drop, and where it ended.
    ended: Option<(bool, Pos2)>,
}

/// Takes a number let go in its rect, and tells where.
struct TakesNumber(Rect);

impl craft_ui::contract::DropTarget<u32> for TakesNumber {
    type Drop = Pos2;

    fn accept(&self, _: &u32, at: Pos2, _: craft_behavior::DropOperation) -> Option<Pos2> {
        self.0.contains(at).then_some(at)
    }

    fn mark(&self, _: &Pos2) -> craft_ui::contract::DropMark {
        craft_ui::contract::DropMark::Into(self.0)
    }
}

impl ForeignDrag {
    /// How far a window moves between the release and the delivery.
    const STEP: Vec2 = Vec2::new(60.0, 40.0);

    /// Runs `actions` on the main window, opens the tool window at the level `level` and drags from the third window.
    fn run(desks: &Desks, actions: Vec<WindowAction>, level: WindowLevel) -> Self {
        use craft_ui::runtime::drag;

        // A window reports its place in points of its own scale, except on macOS.
        let points = |scale: f32| if desks.os == Os::Mac { 1.0 } else { scale };
        let shell = ShellInfo::default().os(desks.os).backend(Backend::X11).caps(Caps::native(desks.os));
        let system = Arc::new(FakeSystem::new());
        let windows = Windows::with(InstallSpec::new(shell, system.clone()));
        let info = |px: Rect, scale: f32, focused| {
            let rect = Rect::from_min_max(px.min / points(scale), px.max / points(scale));
            ViewportInfo {
                focused: Some(focused),
                inner_rect: Some(rect),
                outer_rect: Some(rect),
                native_pixels_per_point: Some(scale),
                ..ViewportInfo::default()
            }
        };
        // Where the drag's own window lies, and its scale.
        let own = Cell::new((Rect::from_min_size(Pos2::new(2000.0, 0.0), Vec2::splat(800.0)), desks.source));
        let in_own = |px: Pos2| {
            let (rect, scale) = own.get();
            px / points(scale) - (rect.min / points(scale)).to_vec2()
        };
        windows.root_info(info(desks.main_px, desks.main, true));
        let got = Cell::new((None, false));
        let dropped = RefCell::new(Vec::new());
        let ended = Cell::new(None);
        // The title row's drag starts here, as a dock window starts one when its move begins.
        let start = Cell::new(false);
        let ids = Cell::new((ViewportId::ROOT, ViewportId::ROOT));
        let (tool_px, opened) = (Cell::new(desks.tool_px), Cell::new(false));
        let take_drop = |ui: &egui::Ui| {
            let zone = craft_ui::contract::DropZone::new(ui.layer_id(), desks.target);
            drag::zone_target(ui, egui::Id::unique("the target"), zone, &TakesNumber(desks.target))
        };
        let frame = |action: Option<WindowAction>| {
            // The windows keep their places: an empty one would shrink to its content.
            let (tool, source) = ids.get();
            if tool != source {
                let (rect, scale) = own.get();
                windows.own_info(tool, info(tool_px.get(), desks.tool, false));
                windows.own_info(source, info(rect, scale, false));
            }
            let action = RefCell::new(action);
            let out = windows.frame(vec![], vec![], |ui| {
                if let Some(action) = action.borrow_mut().take() {
                    assert!(WindowHost::of(ui.ctx()).act(ViewportId::ROOT, action), "the platform takes the action");
                }
                Palette::new("tool", Some(WindowSpec::tool().level(level))).show(ui, |_, _| {});
                let drag_from = |ui: &egui::Ui, id| {
                    let env = craft_ui::runtime::env::Env::of(ui);
                    drag::start(ui.ctx(), id, &env.view(), Arc::new(7_u32), Vec::new(), drag::DragPreview::None);
                    if desks.front_window {
                        drag::front_window_only(ui.ctx());
                    }
                };
                let source = match desks.reaches {
                    Some(_) => Palette::moved_by_title_row("source"),
                    None => Palette::new("source", Some(WindowSpec::tool())),
                };
                let window = source.show(ui, |ui, _| {
                    let source = ui.interact(ui.max_rect(), egui::Id::unique("drag source"), egui::Sense::drag());
                    if source.drag_started() {
                        drag_from(ui, source.id);
                    }
                    if let Some(end) = drag::ended_with::<u32>(ui.ctx(), ui.layer_id()) {
                        ended.set(Some((end.op.is_some(), end.at)));
                    }
                    if desks.within {
                        dropped.borrow_mut().extend(take_drop(ui));
                    }
                });
                if start.take() {
                    drag_from(ui, window.id);
                }
                if !desks.within {
                    dropped.borrow_mut().extend(take_drop(ui));
                }
                let pointer = |window| drag::cross_window_pointer(ui.ctx(), window);
                got.set((pointer(ViewportId::ROOT), pointer(ids.get().0).is_some()));
                if opened.get() {
                    Palette::new("opened", Some(WindowSpec::tool())).show(ui, |_, _| {});
                }
            });
            ids.set((builder_titled(&out, "tool").0, builder_titled(&out, "source").0));
        };
        frame(None);
        frame(None);
        let (_, source) = ids.get();
        for action in actions {
            frame(Some(action));
            frame(None);
        }
        // The title row lies along the window's top edge.
        let from = Pos2::new(100.0, if desks.reaches.is_some() { 12.0 } else { 100.0 });
        for event in [moved(from), press(from)] {
            windows.send(source, vec![event]);
            frame(None);
        }
        windows.send(source, vec![moved(from - Vec2::splat(20.0))]);
        start.set(desks.reaches.is_some());
        frame(None);
        let tell_system = |px: Pos2| {
            if desks.system {
                // The system tells points at the scale of the window under the pointer, and on Windows also the pixels.
                let under = if desks.tool_px.contains(px) { desks.tool } else { desks.main };
                let at = px / points(under);
                let pixels = (desks.os != Os::Mac).then_some([px.x, px.y]);
                system.set_pointer_sample(craft_window::system::DesktopPointer { points: Some([at.x, at.y]), pixels });
            }
        };
        tell_system(desks.pointer_px);
        let last_move = in_own(desks.pointer_px);
        windows.send(source, vec![moved(last_move)]);
        for _ in 0..3 {
            frame(None);
        }
        if let Some(scale) = desks.reaches {
            // The pressed point of the window lies under the pointer.
            let min = desks.pointer_px - from.to_vec2() * points(scale);
            own.set((Rect::from_min_size(min, own.get().0.size()), scale));
            for _ in 0..3 {
                frame(None);
            }
        }
        let (over_main, over_tool) = got.get();
        let release_px = desks.release_px.unwrap_or(desks.pointer_px);
        let released = in_own(release_px);
        tell_system(release_px);
        let events = match (desks.reaches, desks.release_px) {
            // The window moved under the resting pointer, which sent no move since.
            (Some(_), None) => vec![release(last_move)],
            (Some(_), Some(_)) => vec![moved(released), release(released)],
            (None, _) => vec![release(released)],
        };
        windows.send(source, events);
        let over = Rect::from_center_size(release_px, Vec2::splat(200.0));
        if desks.then == Some(Then::Opens) {
            // It reports its place first in the frame after the one it opens in.
            windows.child_info(info(over, desks.tool, false));
            opened.set(true);
        }
        frame(None);
        let by = Self::STEP;
        match desks.then {
            Some(Then::Covers) => tool_px.set(over),
            Some(Then::LosesFocus) => windows.send(source, vec![Event::WindowFocused(false)]),
            Some(Then::Escapes) => windows.send(source, vec![key_press(egui::Key::Escape, egui::Modifiers::NONE)]),
            Some(Then::TargetMoves) if !desks.within => windows.root_info(info(desks.main_px.translate(by), desks.main, true)),
            Some(Then::TargetMoves | Then::SourceMoves) => own.set((own.get().0.translate(by), own.get().1)),
            Some(Then::PressesAgain) => windows.send(source, vec![press(released)]),
            Some(Then::Opens) | None => {}
        }
        frame(None);
        let delivered_at = got.get().0;
        // A drop no target takes waits two frames for one, and the window reads its end in the next.
        for _ in 0..3 {
            frame(None);
        }
        ForeignDrag { over_main, over_tool, dropped: dropped.take(), delivered_at, released, ended: ended.get() }
    }
}

/// What the windows do between the release of a drag and the delivery of its drop decides which one takes it. A window that
/// comes over the place takes nothing and blocks nothing, and one that leaves no longer blocks the window it lay over. The
/// drag moves a window by its title row, which takes its last steps after the pointer let go, and it runs at once or was let
/// go before the drop of an earlier drag found its target.
#[trial]
fn only_a_window_that_lay_over_the_place_at_the_release_and_still_does_keeps_a_drop_from_another() {
    use craft_ui::runtime::drag;

    let place = |x: f32, y: f32, size: f32| Rect::from_min_size(Pos2::new(x, y), Vec2::splat(size));
    let (here, gone) = (place(300.0, 300.0, 200.0), place(1200.0, 300.0, 200.0));
    let (over, away) = (place(330.0, 320.0, 100.0), place(1500.0, 1500.0, 100.0));
    // Where the target's palette and a third one lie at the release and after it, and the window that takes the drop.
    let cases = [
        ("the target stays", [here, away], [here, away], "target"),
        ("the target moves away", [here, away], [gone, away], "main"),
        ("a third window comes over it", [here, away], [here, over], "target"),
        ("a third window that lay over it leaves", [here, over], [here, away], "target"),
        ("a third window that lay over it stays", [here, over], [here, over], "third"),
        ("the target moves under the place", [gone, away], [here, away], "main"),
    ];
    let mut wrong = Vec::new();
    for (queued, (case, at_release, later, takes)) in [false, true].into_iter().flat_map(|queued| cases.map(|case| (queued, case))) {
        let windows = on_x11();
        windows.root_info(at_rect(place(0.0, 0.0, 1000.0), true));
        windows.child_info(at_rect(away, false));
        let ids = Cell::new(None::<[ViewportId; 3]>);
        let own = Cell::new(place(2000.0, 0.0, 800.0));
        let palettes = Cell::new([here, away]);
        // The drag that starts in the next frame: one with a number, or the window's own by its title row.
        let (first_target, start) = (Cell::new(queued), Cell::new(None));
        let (dropped, ends) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
        let take = |ui: &egui::Ui, name: &'static str, rect: Rect| {
            let zone = craft_ui::contract::DropZone::new(ui.layer_id(), rect);
            let taken = drag::zone_target(ui, egui::Id::unique(("takes", name)), zone, &TakesNumber(rect));
            dropped.borrow_mut().extend(taken.map(|at| (name, at)));
        };
        let whole = Rect::from_min_size(Pos2::ZERO, Vec2::splat(600.0));
        let frames = Cell::new(0);
        let far = place(620.0, 60.0, 150.0);
        let frame = || {
            if let Some([target, third, source]) = ids.get() {
                for (window, rect) in [target, third].into_iter().zip(palettes.get()) {
                    windows.own_info(window, at_rect(rect, false));
                }
                windows.own_info(source, at_rect(own.get(), false));
            }
            let out = windows.frame(vec![], vec![], |ui| {
                let drag_from = |ui: &egui::Ui, id, number: u32| {
                    let env = craft_ui::runtime::env::Env::of(ui);
                    drag::start(ui.ctx(), id, &env.view(), Arc::new(number), Vec::new(), drag::DragPreview::None);
                };
                let window = Palette::moved_by_title_row("source").show(ui, |ui, _| {
                    if start.get() == Some(1) {
                        start.set(None);
                        drag_from(ui, egui::Id::unique("in the body"), 1);
                    }
                    ends.borrow_mut().extend(drag::ended_with::<u32>(ui.ctx(), ui.layer_id()).map(|end| (end.payload, end.op.is_some())));
                });
                if let Some(number) = start.take() {
                    drag_from(ui, window.id, number);
                }
                // The third palette opens once the other one shows, so it lies in front of it. It runs first: the other
                // one then reads the place it has in this frame, and finds its target in time once the third one left.
                let shown: &[&'static str] = if frames.get() > 2 { &["third", "target"] } else { &["target"] };
                for title in shown.iter().copied() {
                    Palette::new(title, Some(WindowSpec::tool())).show(ui, |ui, _| take(ui, title, whole));
                }
                // The first drag's target leaves after its release, so its drop waits as long as one can.
                if first_target.get() {
                    take(ui, "first", far);
                } else {
                    take(ui, "main", whole);
                }
            });
            if frames.replace(frames.get() + 1) > 2 {
                ids.set(Some(["target", "third", "source"].map(|title| builder_titled(&out, title).0)));
            }
        };
        let send = |events: Vec<Event>| {
            windows.send(ids.get().expect("the windows opened")[2], events);
            frame();
        };
        for _ in 0..6 {
            frame();
        }
        if queued {
            let (body, to) = (Pos2::new(100.0, 300.0), far.center() - own.get().min.to_vec2());
            send(vec![moved(body), press(body)]);
            start.set(Some(1));
            for events in [vec![moved(body + Vec2::splat(20.0))], vec![moved(to)], vec![], vec![release(to)]] {
                send(events);
            }
            first_target.set(false);
        }
        let (title_row, pointer) = (Pos2::new(100.0, 12.0), Pos2::new(380.0, 370.0));
        let last_move = pointer - own.get().min.to_vec2();
        send(vec![moved(title_row), press(title_row)]);
        start.set(Some(2));
        // The release goes by the places the windows reported before it.
        palettes.set(at_release);
        send(vec![moved(last_move)]);
        let running = drag::active::<u32>(&windows.ctx).map(|number| *number);
        assert_eq!(running, Some(if queued { 1 } else { 2 }), "{case}, queued: {queued}: the drag that runs before the release");
        for _ in 0..if queued { 0 } else { 3 } {
            frame();
        }
        // The window reports a step in the frame of the release, which repeats the pointer's place from before it.
        own.set(own.get().translate(pointer - (own.get().min + title_row.to_vec2())));
        // The pointer moves on in the same batch of events.
        send(vec![release(last_move), moved(last_move + Vec2::splat(150.0))]);
        palettes.set(later);
        own.set(own.get().translate(Vec2::new(40.0, 30.0)));
        for _ in 0..6 {
            frame();
        }
        let corner = match takes {
            "target" => later[0].min,
            "third" => later[1].min,
            _ => Pos2::ZERO,
        };
        let expected = [(takes, Pos2::ZERO + (pointer - corner))];
        let read: Vec<(u32, bool)> = if queued { vec![(1, false), (2, true)] } else { vec![(2, true)] };
        if *dropped.borrow() != expected || *ends.borrow() != read {
            wrong.push(format!("{case}, queued: {queued}: dropped {:?}, not {expected:?}; ends {:?}, not {read:?}", dropped.borrow(), ends.borrow()));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What a drag that leaves a covering window drags, and where its pointer rests before.
#[derive(Clone, Copy, Debug, PartialEq)]
enum LeavesFrom {
    /// An item in the source palette's body; the pointer rests over that palette.
    Body,
    /// An item, with the pointer resting over a palette without a target.
    BodyOverThird,
    /// The source palette by its title row, with the pointer resting over a palette without a target.
    TitleRow,
}

/// A memoized view of the main window with a target over most of it.
#[derive(craft_ui::contract::MemoProps)]
struct TargetView {}

const TARGET_VIEW: Rect = Rect { min: Pos2::ZERO, max: Pos2::new(600.0, 600.0) };

thread_local! {
    static TAKEN_IN_VIEW: Cell<Option<Pos2>> = const { Cell::new(None) };
}

fn target_view(_: &mut TargetView, ui: &mut egui::Ui) {
    let zone = craft_ui::contract::DropZone::new(ui.layer_id(), TARGET_VIEW);
    if let Some(at) = craft_ui::runtime::drag::zone_target(ui, egui::Id::unique("in the view"), zone, &TakesNumber(TARGET_VIEW)) {
        TAKEN_IN_VIEW.set(Some(at));
    }
    ui.allocate_exact_size(TARGET_VIEW.size(), egui::Sense::hover());
}

/// Takes every number let go for its window.
struct TakesAnyNumber;

impl craft_ui::contract::WindowDropTarget<u32> for TakesAnyNumber {
    type Drop = ();

    fn accept(&self, _: &u32, _: craft_behavior::DropOperation) -> Option<()> {
        Some(())
    }

    fn mark(&self, _: &()) -> craft_ui::contract::DropMark {
        craft_ui::contract::DropMark::Into(Rect::ZERO)
    }
}

/// A component whose target is its whole window.
#[derive(craft_ui::contract::Component)]
struct CatchesNumbers<'a> {
    #[common]
    common: Common,
    caught: &'a Cell<u32>,
}

impl Component for CatchesNumbers<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: CatchesNumbersStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &craft_ui::contract::MeasureCx<'_, Self>) -> Vec2 {
        Vec2::splat(10.0)
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        use craft_ui::contract::Pointer as _;
        if cx.window_drop_target(&TakesAnyNumber).is_some() {
            self.caught.set(self.caught.get() + 1);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// A drag that rests over a window that covers the target and is let go on that target in the frame in which it leaves the
/// covering window lands there, also when the target's window runs its pass after the drag's own or shows the target in a
/// settled memoized view. One that is let go over the covering window reaches nothing under it, neither a component's
/// target nor the window-wide one, and ends when it would without a cover. A window-wide target still takes a release in
/// the open part of its window and one beside every window.
#[trial]
fn a_drop_lands_on_the_target_the_pointer_reached_as_it_left_a_window_over_it() {
    use crate::collection::kit::{List, Row, Words};
    use craft_ui::contract::{CollectionEvent, DropAt, DropKind, DropPlace, SelectMode, ShowCollection as _};
    use craft_ui::runtime::drag;

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum In {
        Main,
        View,
        /// The gaps between the rows of a list in the main window.
        List,
        /// The main window, under another target in the drag's own window.
        UnderOwn,
        /// The target's palette, which runs after the drag's own window.
        Palette,
        /// The main window's window-wide target, beside a component's target in the upper part of the window.
        Whole,
    }
    use LeavesFrom::{Body, BodyOverThird, TitleRow};
    let place = |x: f32, y: f32, size: f32| Rect::from_min_size(Pos2::new(x, y), Vec2::splat(size));
    let (in_source, in_third) = (Pos2::new(120.0, 120.0), Pos2::new(380.0, 120.0));
    let (open, over_palette) = (Pos2::new(100.0, 450.0), Pos2::new(390.0, 390.0));
    let beside = Pos2::new(1250.0, 700.0);
    // The system, the drag, the target, where the pointer rests, where the button goes up, and whether that lands.
    let cases = [
        (Os::Linux, Body, In::Main, in_source, open, true),
        (Os::Linux, BodyOverThird, In::Main, in_third, open, true),
        (Os::Linux, TitleRow, In::Main, in_third, open, true),
        (Os::Linux, Body, In::View, in_source, open, true),
        (Os::Windows, BodyOverThird, In::Palette, over_palette, Pos2::new(520.0, 520.0), true),
        (Os::Mac, BodyOverThird, In::Palette, over_palette, Pos2::new(520.0, 520.0), true),
        (Os::Linux, Body, In::List, in_source, open, true),
        (Os::Linux, BodyOverThird, In::List, in_third, in_third + Vec2::splat(20.0), false),
        (Os::Linux, Body, In::UnderOwn, in_source, open, true),
        (Os::Linux, Body, In::UnderOwn, in_source, in_source + Vec2::splat(20.0), true),
        (Os::Linux, BodyOverThird, In::Whole, in_third, open, true),
        (Os::Linux, Body, In::Whole, in_source, beside, true),
        (Os::Linux, BodyOverThird, In::Main, in_third, in_third + Vec2::splat(20.0), false),
        (Os::Linux, TitleRow, In::Main, in_third, in_third + Vec2::splat(20.0), false),
        (Os::Windows, BodyOverThird, In::Palette, over_palette, over_palette + Vec2::splat(15.0), false),
        (Os::Linux, BodyOverThird, In::Whole, in_third, in_third + Vec2::splat(20.0), false),
        (Os::Linux, Body, In::Whole, in_source, in_source + Vec2::splat(20.0), false),
    ];
    let mut wrong = Vec::new();
    for (os, from, target, rests, released, lands) in cases {
        let system = Arc::new(FakeSystem::new());
        let shell = ShellInfo::default().os(os).backend(Backend::X11).caps(Caps::native(os));
        let windows = Windows::with(InstallSpec::new(shell, Arc::clone(&system) as _));
        let away = place(1500.0, 1500.0, 100.0);
        windows.root_info(at_rect(place(0.0, 0.0, 1000.0), true));
        windows.child_info(at_rect(away, false));
        let own = if from == Body { place(50.0, 50.0, 200.0) } else { place(1300.0, 0.0, 200.0) };
        let rects = [own, if target == In::Palette { place(300.0, 300.0, 250.0) } else { away }, Rect::from_center_size(rests, Vec2::splat(100.0))];
        let third = if from == Body { away } else { rects[2] };
        let ids = Cell::new(None::<[ViewportId; 3]>);
        let (start, frames, caught) = (Cell::new(false), Cell::new(0), Cell::new(0));
        let (taken, ends) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
        TAKEN_IN_VIEW.set(None);
        let take = |ui: &egui::Ui, rect: Rect| {
            let zone = craft_ui::contract::DropZone::new(ui.layer_id(), rect);
            taken.borrow_mut().extend(drag::zone_target(ui, egui::Id::unique("takes a number"), zone, &TakesNumber(rect)));
        };
        let frame = || {
            if let Some(ids) = ids.get() {
                for (window, rect) in ids.into_iter().zip([rects[0], rects[1], third]) {
                    windows.own_info(window, at_rect(rect, false));
                }
            }
            let out = windows.frame(vec![], vec![], |ui| {
                let drag_from = |ui: &egui::Ui, id| {
                    let env = craft_ui::runtime::env::Env::of(ui);
                    drag::start(ui.ctx(), id, &env.view(), Arc::new(7_u32), Vec::new(), drag::DragPreview::None);
                };
                let window = Palette::moved_by_title_row("source").show(ui, |ui, _| {
                    if from != TitleRow && start.take() {
                        drag_from(ui, egui::Id::unique("an item"));
                    }
                    if target == In::UnderOwn {
                        take(ui, TARGET_VIEW);
                    }
                    ends.borrow_mut().extend(drag::ended_with::<u32>(ui.ctx(), ui.layer_id()).map(|end| (frames.get(), end.op.is_some())));
                });
                if start.take() {
                    drag_from(ui, window.id);
                }
                Palette::new("target", Some(WindowSpec::tool())).show(ui, |ui, _| {
                    if target == In::Palette {
                        take(ui, TARGET_VIEW);
                    }
                });
                // It opens once the other palettes show, so it lies in front of them.
                if frames.get() > 2 {
                    Palette::new("third", Some(WindowSpec::tool())).show(ui, |_, _| {});
                }
                match target {
                    In::Main | In::UnderOwn => take(ui, TARGET_VIEW),
                    In::View => {
                        let _ = MemoView::new("target view", TargetView {}, target_view).show(ui);
                    }
                    In::List => craft_ui::testing::layout::in_region(ui, TARGET_VIEW, |ui| {
                        let between = DropKind::new(DropPlace::Between, |_: &u32, _: &DropAt<usize>| true);
                        let list = List::new(SelectMode::Single).takes_drop(between).id_salt("list");
                        let out = list.show_items(ui, &Words::flat(&["row"; 60]), &mut |_, _| Row::new());
                        let dropped = out.events.iter().filter(|event| matches!(event, CollectionEvent::Dropped { .. }));
                        taken.borrow_mut().extend(dropped.map(|_| released));
                    }),
                    In::Whole => {
                        take(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 250.0)));
                        CatchesNumbers { common: Common::new(), caught: &caught }.id_salt("whole").show(ui);
                    }
                    In::Palette => {}
                }
            });
            if frames.replace(frames.get() + 1) > 2 {
                ids.set(Some(["source", "target", "third"].map(|title| builder_titled(&out, title).0)));
            }
        };
        let tell_system = |at: Pos2| {
            if os != Os::Linux {
                system.set_pointer(Some([at.x, at.y]));
            }
        };
        let send = |events: Vec<Event>| {
            windows.send(ids.get().expect("the windows opened")[0], events);
            frame();
        };
        for _ in 0..6 {
            frame();
        }
        let local = |at: Pos2| at - own.min.to_vec2();
        let pressed = Pos2::new(100.0, if from == TitleRow { 12.0 } else { 100.0 });
        tell_system(own.min + pressed.to_vec2());
        send(vec![moved(pressed)]);
        send(vec![press(pressed)]);
        start.set(true);
        tell_system(rests);
        send(vec![moved(local(rests))]);
        for _ in 0..4 {
            frame();
        }
        assert!(drag::active::<u32>(&windows.ctx).is_some(), "the drag runs");
        tell_system(released);
        let last = frames.get();
        send(vec![moved(local(released)), release(local(released))]);
        for _ in 0..6 {
            frame();
        }
        taken.borrow_mut().extend(TAKEN_IN_VIEW.take());
        let corner = match target {
            In::Palette => rects[1].min,
            In::UnderOwn if own.contains(released) => own.min,
            _ => Pos2::ZERO,
        };
        let (expected, catches) = match (lands, target) {
            (true, In::Whole) => (vec![], 1),
            (true, _) => (vec![Pos2::ZERO + (released - corner)], 0),
            (false, _) => (vec![], 0),
        };
        let ends = ends.borrow();
        // A release that no target takes is read at the latest one frame after the two the source waits.
        let ended = matches!(ends[..], [(at, took)] if took == lands && at <= last + 4);
        if *taken.borrow() != expected || caught.get() != catches || !ended {
            wrong.push(format!(
                "{os:?}, {from:?}, a target in {target:?}, let go at {released:?}: taken {:?}, not {expected:?}; caught {}, not {catches}; released in frame {last}, ends {ends:?}",
                taken.borrow(),
                caught.get()
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A window that reports its whole place, `rect`.
fn at_rect(rect: Rect, focused: bool) -> ViewportInfo {
    ViewportInfo {
        focused: Some(focused),
        inner_rect: Some(rect),
        outer_rect: Some(rect),
        native_pixels_per_point: Some(1.0),
        ..ViewportInfo::default()
    }
}

/// The first wheel event in a lifted menu can arrive before the lift reports mouse movement.
#[trial]
fn a_wheel_reaching_a_lift_before_its_mouse_move_uses_the_menu_pointer() {
    let system = Arc::new(FakeSystem::new());
    let shell = ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows));
    let bed = MenuUnderPalette::in_windows(Windows::with(InstallSpec::new(shell, system.clone())));
    bed.open.set(true);
    bed.frame(vec![]);
    bed.frame(vec![]);
    let window = bed.window();

    let old = Pos2::new(450.0, 350.0);
    bed.frame(vec![moved(old)]);
    assert_eq!(bed.pointer.get(), Some(old), "the last window motion was outside the menu");
    let menu = bed.row.borrow().rect.center();
    let desktop = menu + MenuUnderPalette::ORIGIN;
    system.set_pointer(Some([desktop.x, desktop.y]));
    bed.windows.send(window, vec![wheel(-30.0)]);
    bed.frame(vec![]);
    bed.frame(vec![]);
    let events = bed.events.borrow();
    let wheel_at = events.iter().position(|event| matches!(event, Event::MouseWheel { .. })).expect("the owner receives the wheel");
    let last_move = events[..wheel_at].iter().rev().find_map(|event| match event {
        Event::PointerMoved(at) => Some(*at),
        _ => None,
    });
    assert_eq!(last_move, Some(menu), "the wheel must act at the lifted menu even without a preceding move from the lift");
    drop(events);

    bed.events.borrow_mut().clear();
    bed.windows.send(window, vec![wheel(-30.0)]);
    bed.frame(vec![]);
    bed.frame(vec![]);
    let events = bed.events.borrow();
    assert_eq!(events.iter().filter(|event| matches!(event, Event::MouseWheel { .. })).count(), 1, "the next wheel reaches the owner once");
    assert!(!events.iter().any(|event| matches!(event, Event::PointerMoved(_))), "the known lift pointer needs no extra movement");
}

/// A system-reported pointer over a 200% lift reaches its 100% owner before the first pointer move.
#[trial]
fn a_mixed_dpi_lift_uses_the_owners_coordinates_for_wheel_and_file_input() {
    use craft_window::system::DesktopPointer;

    for files in [false, true] {
        let system = Arc::new(FakeSystem::new());
        let shell = ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows));
        let bed = MenuUnderPalette::in_windows(Windows::with(InstallSpec::new(shell, system.clone())));
        bed.child_scale.set(Some(2.0));
        bed.palette.set(Rect::from_min_size(Pos2::ZERO + MenuUnderPalette::ORIGIN / 2.0, Vec2::splat(150.0)));
        bed.open.set(true);
        for _ in 0..5 {
            bed.frame(vec![]);
        }
        let window = bed.window();
        assert_eq!(bed.windows.facts(window).native_pixels_per_point, Some(2.0));
        let row = bed.row.borrow().rect.center();
        let desktop = row + MenuUnderPalette::ORIGIN;
        let points = (!files).then_some([desktop.x / 2.0, desktop.y / 2.0]);
        system.set_pointer_sample(DesktopPointer { points, pixels: Some([desktop.x, desktop.y]) });
        if files {
            let hover = || vec![egui::HoveredFile { path: Some("image.png".into()), ..Default::default() }];
            for _ in 0..3 {
                bed.frame_with_files(vec![], Some(window), hover(), vec![]);
            }
            bed.frame_with_files(vec![], Some(window), vec![], vec!["image.png".to_owned()]);
        } else {
            bed.windows.send(window, vec![wheel(-30.0)]);
        }
        for _ in 0..3 {
            bed.frame(vec![]);
        }
        assert_eq!(bed.pointer.get(), Some(row), "the owner reads the pointer at the lifted row");
        if files {
            assert_eq!(*bed.files.borrow(), [vec!["image.png".to_owned()]], "the row receives the file once");
        } else {
            let events = bed.events.borrow();
            let wheel_at = events.iter().position(|event| matches!(event, Event::MouseWheel { .. })).expect("the owner receives the wheel");
            assert!(events[..wheel_at].iter().rev().any(|event| matches!(event, Event::PointerMoved(at) if *at == row)));
        }
    }
}

/// Moving away after a file drop must leave its target on the lifted row.
#[trial]
fn a_lifted_file_drop_keeps_its_position_after_the_pointer_moves() {
    let system = Arc::new(FakeSystem::new());
    let shell = ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows));
    let bed = MenuUnderPalette::in_windows(Windows::with(InstallSpec::new(shell, system.clone())));
    bed.open.set(true);
    for _ in 0..5 {
        bed.frame(vec![]);
    }
    let window = bed.window();
    let row = bed.row.borrow().rect.center();
    let drop_at = row + MenuUnderPalette::ORIGIN;
    system.set_pointer(Some([drop_at.x, drop_at.y]));
    bed.frame_with_files(vec![], Some(window), vec![], vec!["image.png".to_owned()]);

    let outside = Pos2::new(450.0, 350.0);
    assert!(!bed.row.borrow().rect.contains(outside));
    let pointer_at = outside + MenuUnderPalette::ORIGIN;
    system.set_pointer(Some([pointer_at.x, pointer_at.y]));
    bed.frame(vec![moved(outside)]);
    for _ in 0..3 {
        bed.frame(vec![]);
    }
    assert_eq!(bed.pointer.get(), Some(outside), "the owner still sees the newer pointer movement");
    assert_eq!(*bed.files.borrow(), [vec!["image.png".to_owned()]], "the drop reaches the original row once");
}

#[trial]
fn the_owner_keeps_each_lifted_file_drop_with_its_position_and_batch() {
    let system = Arc::new(FakeSystem::new());
    let shell = ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows));
    let bed = MenuUnderPalette::in_windows(Windows::with(InstallSpec::new(shell, system.clone())));
    bed.open.set(true);
    for _ in 0..5 {
        bed.frame(vec![]);
    }
    let window = bed.window();
    let row = bed.row.borrow().rect.center();
    let outside = Pos2::new(450.0, 350.0);
    let at = |local: Pos2| {
        let desktop = local + MenuUnderPalette::ORIGIN;
        system.set_pointer(Some([desktop.x, desktop.y]));
    };
    at(row);
    bed.frame_with_files(vec![], Some(window), vec![], vec!["first.png".into(), "second.png".into()]);
    at(outside);
    bed.frame_with_files(vec![moved(outside)], None, vec![], vec!["outside.png".into()]);
    at(row);
    bed.frame_with_files(vec![], Some(window), vec![], vec!["third.png".into()]);
    for _ in 0..8 {
        bed.frame(vec![]);
    }
    assert_eq!(
        *bed.files.borrow(),
        [vec!["first.png".to_owned(), "second.png".to_owned()], vec!["third.png".to_owned()]],
        "the two row drops stay separate and the direct drop outside the row never reaches it"
    );
}

/// A menu row that accepts files at the pointer's place in the owner's points.
struct MenuFiles(Rect);

impl craft_ui::contract::DropTarget<craft_ui::contract::OsFiles> for MenuFiles {
    type Drop = Vec<String>;

    fn accept(&self, files: &craft_ui::contract::OsFiles, at: Pos2, _: craft_behavior::DropOperation) -> Option<Self::Drop> {
        self.0.contains(at).then(|| files.files.iter().map(|file| file.name.clone()).collect())
    }

    fn mark(&self, _: &Self::Drop) -> craft_ui::contract::DropMark {
        craft_ui::contract::DropMark::Into(self.0)
    }
}

/// Files over a lifted menu hover in its owner until they leave, and a drop reaches its row once at the same place.
#[trial]
fn files_over_a_root_menu_above_a_palette_reach_its_row() {
    use craft_ui::contract::OsFiles;
    use craft_ui::runtime::drag;

    for system_pointer in [false, true] {
        let system = Arc::new(FakeSystem::new());
        let windows = Windows::with(InstallSpec::new(linux_on(Backend::X11), system.clone()));
        let bed = MenuUnderPalette::in_windows(windows);
        bed.open.set(true);
        bed.frame(vec![]);
        bed.frame(vec![]);
        let window = bed.window();
        let row = bed.row.borrow().rect.center();
        if system_pointer {
            let desktop = row + MenuUnderPalette::ORIGIN;
            system.set_pointer(Some([desktop.x, desktop.y]));
        } else {
            bed.windows.send(window, vec![moved(bed.row_in(window))]);
        }
        let hover = || vec![egui::HoveredFile { path: Some("image.png".into()), ..Default::default() }];
        for _ in 0..3 {
            bed.frame_with_files(vec![], Some(window), hover(), vec![]);
        }
        assert!(drag::active::<OsFiles>(&bed.windows.ctx).is_some(), "the owner's file hover remains active across inputs");
        assert_eq!(
            bed.windows.ctx.input_for(ViewportId::ROOT, |input| input.raw.hovered_files.len()),
            1,
            "each owner input repeats the files hovering over its lifted menu"
        );
        assert!(
            bed.windows.ctx.input_for(window, |input| input.raw.hovered_files.is_empty() && input.raw.dropped_files.is_empty()),
            "the lifted window keeps no file input"
        );
        assert!(drag::mark(&bed.windows.ctx).is_some(), "the row under the mapped pointer accepts the hover");
        bed.windows.send(window, vec![Event::PointerGone]);
        bed.frame(vec![]);
        bed.frame(vec![]);
        assert!(drag::active::<OsFiles>(&bed.windows.ctx).is_none(), "leaving the lifted window ends the owner's hover");
        assert!(bed.files.borrow().is_empty(), "leaving without a drop delivers no files");
        if !system_pointer {
            bed.windows.send(window, vec![moved(bed.row_in(window))]);
        }
        for _ in 0..3 {
            bed.frame_with_files(vec![], Some(window), hover(), vec![]);
        }
        bed.frame_with_files(vec![], Some(window), vec![], vec!["image.png".to_owned()]);
        assert!(
            bed.windows.ctx.input_for(window, |input| input.raw.dropped_files.is_empty()),
            "the lifted window gives its dropped files to the owner"
        );
        for _ in 0..4 {
            bed.frame(vec![]);
        }
        assert_eq!(*bed.files.borrow(), [vec!["image.png".to_owned()]], "the popup's row receives the drop exactly once");
        assert!(bed.closed.borrow().is_empty(), "dragging files leaves the menu open");
        bed.frame_with_files(vec![], Some(window), hover(), vec![]);
        let passes = Cell::new(0);
        bed.windows.frame(vec![], vec![], |ui| {
            assert_eq!(ui.ctx().input(|input| input.raw.hovered_files.len()), 1, "each owner input keeps the lifted window's hover state");
            passes.set(passes.get() + 1);
            if passes.get() == 1 {
                craft_ui::runtime::frame::discard_pass(ui.ctx(), "repeat the owner's input before the lifted window runs");
            }
        });
        assert!(passes.get() > 1, "the owner receives another input without a new input of the lifted window");
    }
}

/// A file hover paints its drop mark above the lifted menu's contents and clears it when the files leave.
#[trial]
fn files_over_a_root_menu_above_a_palette_paint_its_drop_mark() {
    let bed = MenuUnderPalette::open();
    bed.windows.root_env(RootEnv::default().motion(craft_behavior::MotionMode::Off));
    let window = bed.window();
    let color = craft_ui::style::rgba_color(craft_ui::runtime::env::Env::of_root(&bed.windows.ctx).tokens.color.accent.indicator);
    let marks = |out: &Out, viewport: ViewportId| {
        out.shapes
            .iter()
            .filter(|(id, _)| *id == viewport)
            .flat_map(|(_, shapes)| shapes)
            .filter_map(|shape| match shape {
                egui::Shape::Rect(rect) if rect.fill == color => Some(rect.rect),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert!(marks(&bed.frame(vec![]), window).is_empty(), "the idle menu has no drop mark");
    bed.windows.send(window, vec![moved(bed.row_in(window))]);
    let hover = || vec![egui::HoveredFile { path: Some("image.png".into()), ..Default::default() }];
    for _ in 0..3 {
        bed.frame_with_files(vec![], Some(window), hover(), vec![]);
    }
    let out = bed.frame_with_files(vec![], Some(window), hover(), vec![]);
    let owner = marks(&out, ViewportId::ROOT);
    let lifted = marks(&out, window);
    assert!(!owner.is_empty(), "the target paints a drop mark in its owner");
    let offset = bed.row_in(window) - bed.row.borrow().rect.center();
    assert_eq!(lifted.len(), owner.len(), "the lifted window paints every band of the mark");
    assert!(
        lifted.iter().zip(&owner).all(|(lifted, owner)| {
            let owner = owner.translate(offset);
            (lifted.min - owner.min).length() < 1.0 && (lifted.max - owner.max).length() < 1.0
        }),
        "the lifted window paints the same mark at its row"
    );
    let shapes = &out.shapes.iter().find(|(id, _)| *id == window).expect("the lifted window paints").1;
    let content = shapes.iter().rposition(|shape| matches!(shape, egui::Shape::Text(text) if text.galley.text() == "Item"));
    let mark = shapes.iter().position(|shape| matches!(shape, egui::Shape::Rect(rect) if rect.fill == color));
    assert!(matches!((content, mark), (Some(content), Some(mark)) if mark > content), "the mark paints above the popup's contents");
    bed.windows.send(window, vec![Event::PointerGone]);
    for _ in 0..8 {
        bed.frame(vec![]);
    }
    let out = bed.frame(vec![]);
    assert!(MenuUnderPalette::lifted(&out).is_some(), "the menu remains lifted after the files leave");
    assert!(marks(&out, ViewportId::ROOT).is_empty(), "leaving clears the owner's drop mark");
    assert!(marks(&out, window).is_empty(), "leaving clears the lifted window's drop mark");
    assert!(!out.root_repaint.is_zero(), "the cleared ghost paint does not keep the idle owner repainting");
}

/// Events and files a menu's window above a palette got while window input was live do not reach the main window in a
/// frame that drops window input. Injected input still does.
#[trial]
fn dropped_window_input_drops_what_a_root_menu_above_a_palette_queued() {
    use craft_ui::runtime::frame::WindowInput;
    for policy in [WindowInput::Live, WindowInput::Dropped] {
        let live = policy == WindowInput::Live;
        let bed = MenuUnderPalette::open();
        let window = bed.window();
        let at = bed.row_in(window);
        bed.windows.send(window, vec![moved(at), press(at), release(at)]);
        let hover = vec![egui::HoveredFile { path: Some("image.png".into()), ..Default::default() }];
        bed.frame_with_files(vec![], Some(window), hover, vec!["image.png".to_owned()]);
        bed.windows.window_input(policy);
        bed.events.borrow_mut().clear();
        bed.frame(vec![]);
        let hovered = bed.windows.ctx.input_for(ViewportId::ROOT, |input| input.raw.hovered_files.len());
        assert_eq!(hovered, usize::from(live), "{policy:?}: the files hovering");
        let pressed = bed.events.borrow().iter().any(|event| matches!(event, Event::PointerButton { .. }));
        assert_eq!(pressed, live, "{policy:?}: the queued click reaches the main window");
        for _ in 0..3 {
            bed.frame(vec![]);
        }
        assert_eq!(bed.row.borrow().activations, u32::from(live), "{policy:?}: the queued click runs the row");
        let expected_drop = if live { vec![vec!["image.png".to_owned()]] } else { Vec::new() };
        assert_eq!(*bed.files.borrow(), expected_drop, "{policy:?}: the queued drop reaches the row once");
        bed.row.borrow_mut().activations = 0;
        let row = bed.row.borrow().rect.center();
        WindowHost::of(&bed.windows.ctx).inject_click(ViewportId::ROOT, row, PointerButton::Primary, 1, Mods::NONE, false);
        for _ in 0..8 {
            bed.frame(vec![]);
        }
        assert_eq!(bed.row.borrow().activations, 1, "{policy:?}: an injected click runs the row");
    }
}

/// Input received by the lifted window while window input is dropped stays dropped when its owner reads again.
#[trial]
fn a_lifted_window_cannot_queue_dropped_input_until_the_owner_is_live() {
    use craft_ui::runtime::frame::WindowInput;

    let bed = MenuUnderPalette::open();
    let window = bed.window();
    let at = bed.row_in(window);
    bed.windows.window_input(WindowInput::Dropped);
    bed.windows.send(window, vec![moved(at), press(at), release(at)]);
    let hover = vec![egui::HoveredFile { path: Some("image.png".into()), ..Default::default() }];
    bed.frame_with_files(vec![], Some(window), hover, vec!["image.png".to_owned()]);

    bed.windows.window_input(WindowInput::Live);
    bed.events.borrow_mut().clear();
    bed.frame(vec![]);
    let files = bed.windows.ctx.input_for(ViewportId::ROOT, |input| (input.raw.hovered_files.len(), input.raw.dropped_files.len()));
    let pointer = bed.events.borrow().iter().any(|event| matches!(event, Event::PointerButton { .. } | Event::PointerMoved(_)));
    assert_eq!((pointer, files), (false, (0, 0)), "dropped pointer events and files never reach the owner after input resumes");
    for _ in 0..3 {
        bed.frame(vec![]);
    }
    assert_eq!(bed.row.borrow().activations, 0, "the discarded click does not run the row");
    assert!(bed.files.borrow().is_empty(), "the discarded files do not reach the row");
}

/// A release discarded by the window-input policy still ends a press the owner received earlier.
#[trial]
fn dropped_window_input_cancels_an_accepted_lifted_press() {
    use craft_ui::runtime::frame::WindowInput;

    let bed = MenuUnderPalette::open();
    let window = bed.window();
    let at = bed.row_in(window);
    bed.windows.send(window, vec![moved(at), press(at)]);
    bed.frame(vec![]);
    bed.frame(vec![]);
    assert!(bed.down.get(), "the owner received the original press");

    bed.windows.window_input(WindowInput::Dropped);
    bed.windows.send(window, vec![release(at)]);
    bed.frame(vec![]);
    bed.frame(vec![]);
    assert!(!bed.down.get(), "the owner's accepted press is cancelled");
    assert_eq!(bed.row.borrow().activations, 0, "the discarded release does not run the row");
}

/// A press in a menu's window above a palette closes the platform's menu that is open over the main window, as a press
/// in the main window does, and goes no further.
#[trial]
fn a_press_in_a_root_menu_above_a_palette_closes_the_platform_menu() {
    let bed = MenuUnderPalette::open();
    let window = bed.window();
    let at = bed.row_in(window);
    let host = WindowHost::of(&bed.windows.ctx);
    host.menu_open(ViewportId::ROOT, true);
    for events in [vec![moved(at)], vec![press(at), release(at)]] {
        bed.windows.send(window, events);
        bed.frame(vec![]);
    }
    bed.frame(vec![]);
    assert!(host.take_menu_close(ViewportId::ROOT), "the main window's platform menu is asked to close");
    for _ in 0..2 {
        bed.frame(vec![]);
    }
    assert_eq!(bed.row.borrow().activations, 0, "the press belongs to the platform's menu");
}

/// A press consumed by the platform menu leaves no release for the lifted window to synthesize.
#[trial]
fn closing_a_lift_does_not_release_a_press_taken_by_the_platform_menu() {
    let bed = MenuUnderPalette::open();
    let window = bed.window();
    let at = bed.row_in(window);
    let host = WindowHost::of(&bed.windows.ctx);
    host.menu_open(ViewportId::ROOT, true);
    bed.windows.send(window, vec![moved(at), press(at)]);
    bed.frame(vec![]);
    bed.frame(vec![]);
    assert!(host.take_menu_close(ViewportId::ROOT), "the native menu consumed the press");
    assert!(!bed.down.get(), "the owner never held the consumed press");

    bed.events.borrow_mut().clear();
    bed.open.set(false);
    for _ in 0..4 {
        bed.frame(vec![]);
    }
    assert!(!bed.events.borrow().iter().any(|event| matches!(event, Event::PointerButton { .. })), "closing sends no unmatched release");
}

/// The pointer crossing between the main window and the menu's window above a palette is one pointer to the main
/// window, whichever window reports its leave late.
#[trial]
fn the_pointer_crosses_into_a_root_menu_above_a_palette_and_back() {
    let bed = MenuUnderPalette::open();
    let window = bed.window();
    let (row, outside) = (bed.row_in(window), Pos2::new(500.0, 400.0));
    let in_row = bed.row.borrow().rect.center();
    bed.frame(vec![moved(outside)]);
    bed.windows.send(window, vec![moved(row)]);
    bed.frame(vec![]);
    bed.frame(vec![Event::PointerGone]);
    bed.frame(vec![]);
    assert_eq!(bed.pointer.get(), Some(in_row), "the main window's late leave does not take the pointer from the menu");
    bed.windows.send(window, vec![Event::PointerGone]);
    bed.frame(vec![moved(outside)]);
    bed.frame(vec![]);
    assert_eq!(bed.pointer.get(), Some(outside), "nor does the menu window's leave take it from the main window");
    bed.windows.send(window, vec![moved(row)]);
    bed.frame(vec![]);
    bed.windows.send(window, vec![Event::PointerGone]);
    bed.frame(vec![]);
    bed.frame(vec![]);
    assert_eq!(bed.pointer.get(), None, "the pointer left both windows");
}

/// Closing a menu above a palette clears its owner's pointer unless the owner's input moves it elsewhere.
#[trial]
fn closing_a_root_menu_over_a_palette_clears_its_pointer() {
    for pressed in [false, true] {
        for owner_moves in [false, true] {
            let bed = MenuUnderPalette::open();
            let window = bed.window();
            let at = bed.row_in(window);
            let in_row = bed.row.borrow().rect.center();
            assert!(bed.palette.get().contains(in_row + MenuUnderPalette::ORIGIN), "the palette lies under the pointer");
            let mut events = vec![moved(at)];
            if pressed {
                events.push(press(at));
            }
            bed.windows.send(window, events);
            bed.frame(vec![]);
            bed.frame(vec![]);
            assert_eq!(bed.pointer.get(), Some(in_row), "the owner receives the pointer from the menu");
            bed.events.borrow_mut().clear();
            bed.open.set(false);
            let closing = bed.frame(vec![]);
            assert!(closing.root_repaint.is_zero(), "closing the menu schedules the owner's cleanup without more input");
            let outside = Pos2::new(500.0, 400.0);
            bed.frame(if owner_moves { vec![moved(outside)] } else { vec![] });
            assert_eq!(bed.pointer.get(), owner_moves.then_some(outside), "the pointer remains only where the owner's input moved it");
            assert!(!bed.down.get(), "closing the menu releases its press");
            let events = bed.events.borrow();
            let gone = events.iter().position(|event| matches!(event, Event::PointerGone));
            assert_eq!(gone.is_some(), !owner_moves, "only a pointer still in the closed menu leaves the owner");
            if pressed && !owner_moves {
                let up = events.iter().position(|event| matches!(event, Event::PointerButton { pressed: false, .. }));
                assert!(up.is_some() && up < gone, "the release precedes the pointer leaving");
            }
        }
    }
}

/// Closing a lifted menu beside a palette keeps its pointer in the owner exposed below it.
#[trial]
fn closing_a_root_menu_beside_a_palette_keeps_its_pointer() {
    let bed = MenuUnderPalette::open();
    let in_row = bed.row.borrow().rect.center();
    let mut palette = bed.palette.get();
    palette.max.x = in_row.x + MenuUnderPalette::ORIGIN.x - 1.0;
    bed.palette.set(palette);
    let window = bed.window();
    assert!(!palette.contains(in_row + MenuUnderPalette::ORIGIN), "the palette lies beside the pointer");
    bed.windows.send(window, vec![moved(bed.row_in(window))]);
    bed.frame(vec![]);
    bed.frame(vec![]);
    assert_eq!(bed.pointer.get(), Some(in_row), "the owner receives the pointer from the menu");
    bed.events.borrow_mut().clear();
    bed.open.set(false);
    bed.frame(vec![]);
    bed.frame(vec![]);
    assert_eq!(bed.pointer.get(), Some(in_row), "the pointer stays over the exposed owner");
    assert!(!bed.events.borrow().iter().any(|event| matches!(event, Event::PointerGone)), "closing the menu keeps the pointer in the owner");
}

/// A menu's window above a palette that closes under a press sends no release: the main window ends the press.
#[trial]
fn a_press_in_a_root_menu_above_a_palette_ends_when_the_menu_closes() {
    let bed = MenuUnderPalette::open();
    let window = bed.window();
    let at = bed.row_in(window);
    bed.windows.send(window, vec![moved(at), press(at)]);
    bed.frame(vec![]);
    bed.frame(vec![]);
    assert!(bed.down.get(), "the press in the menu's window is down in the main window");
    bed.open.set(false);
    for _ in 0..3 {
        bed.frame(vec![]);
    }
    assert!(!bed.down.get(), "the press ended with the menu's window");
    assert_eq!(bed.row.borrow().activations, 0, "and ran nothing");
}

#[trial]
fn a_mac_lift_cancels_the_button_its_owner_received() {
    for (modifiers, expected) in [(egui::Modifiers::NONE, egui::PointerButton::Primary), (egui::Modifiers::CTRL, egui::PointerButton::Secondary)] {
        let shell = ShellInfo::default().os(Os::Mac).caps(Caps::native(Os::Mac));
        let system = Arc::new(FakeSystem::new());
        let bed = MenuUnderPalette::in_windows(Windows::with(InstallSpec::new(shell, system)));
        bed.open.set(true);
        for _ in 0..3 {
            bed.frame(vec![]);
        }
        let window = bed.window();
        let at = bed.row_in(window);
        let press = Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers };
        bed.windows.send(window, vec![moved(at), press]);
        bed.frame(vec![]);
        bed.frame(vec![]);
        assert!(bed.events.borrow().iter().any(|event| matches!(event, Event::PointerButton { button, pressed: true, .. } if *button == expected)));
        bed.events.borrow_mut().clear();
        bed.open.set(false);
        for _ in 0..4 {
            bed.frame(vec![]);
        }
        let released: Vec<_> = bed
            .events
            .borrow()
            .iter()
            .filter_map(|event| match event {
                Event::PointerButton { button, pressed: false, .. } => Some(*button),
                _ => None,
            })
            .collect();
        assert_eq!(released, [expected], "closing the lift releases the button delivered to the owner");
    }
}

/// A release in the owner ends a lifted press, so closing the menu later sends no second release.
#[trial]
fn a_release_in_the_owner_ends_a_press_in_a_menu_above_a_palette() {
    let bed = MenuUnderPalette::open();
    let window = bed.window();
    let at = bed.row_in(window);
    bed.windows.send(window, vec![moved(at), press(at)]);
    bed.frame(vec![]);
    bed.frame(vec![]);
    assert!(bed.down.get(), "the owner holds the lifted press");
    let owner_at = bed.row.borrow().rect.center();
    bed.frame(vec![release(owner_at)]);
    assert!(!bed.down.get(), "the owner's release ends the press");
    bed.events.borrow_mut().clear();
    bed.open.set(false);
    for _ in 0..3 {
        bed.frame(vec![]);
    }
    assert!(
        !bed.events.borrow().iter().any(|event| matches!(event, Event::PointerButton { pressed: false, .. })),
        "closing the lift adds no second release"
    );
}

/// A release recovered from the system button state also ends the held press in the lifted menu.
#[trial]
fn a_release_recovered_by_the_owner_ends_a_press_in_a_menu_above_a_palette() {
    use craft_ui::testing::windows::HeldButtons;

    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(linux_on(Backend::X11), system.clone()));
    let bed = MenuUnderPalette::in_windows(windows);
    bed.open.set(true);
    bed.frame(vec![]);
    bed.frame(vec![]);
    let window = bed.window();
    let at = bed.row_in(window);
    system.set_buttons_held(Some(HeldButtons::PRIMARY));
    bed.windows.send(window, vec![moved(at), press(at)]);
    bed.frame(vec![]);
    bed.frame(vec![]);
    assert!(bed.down.get(), "the owner holds the lifted press");

    let releases = || bed.events.borrow().iter().filter(|event| matches!(event, Event::PointerButton { pressed: false, .. })).count();
    bed.events.borrow_mut().clear();
    system.set_buttons_held(Some(HeldButtons::NONE));
    bed.frame(vec![moved(Pos2::new(500.0, 400.0))]);
    assert!(!bed.down.get(), "the owner recovered the lost release");
    assert_eq!(releases(), 1, "the owner gets one release at the new position");
    assert_eq!(bed.row.borrow().activations, 0, "the recovered release does not click the row");

    bed.events.borrow_mut().clear();
    bed.open.set(false);
    for _ in 0..3 {
        bed.frame(vec![]);
    }
    assert_eq!(releases(), 0, "closing the lift after the recovered release adds no second release");
}

/// A focused lifted window stands for its owner when another window asks which window has the keys.
#[trial]
fn a_focused_menu_above_a_palette_reports_its_owner_as_the_key_window() {
    let bed = MenuUnderPalette::open();
    let window = bed.window();
    bed.windows.root_info(ViewportInfo {
        focused: Some(false),
        inner_rect: Some(Rect::from_min_size(Pos2::ZERO + MenuUnderPalette::ORIGIN, Vec2::new(800.0, 600.0))),
        ..ViewportInfo::default()
    });
    bed.windows.focus(window);
    bed.key_window.set(None);
    bed.frame(vec![]);
    assert_eq!(bed.key_window.get(), Some(ViewportId::ROOT), "the palette routes keys to the lifted menu's owner");
}

/// A menu above an owned Windows palette polls system activity and leaves the topmost level after a missed focus loss.
#[trial]
fn a_menu_above_an_owned_windows_palette_polls_for_missed_focus_loss() {
    let system = Arc::new(FakeSystem::new());
    let os = Os::Windows;
    let shell = ShellInfo::default().os(os).caps(Caps::native(os));
    let windows = Windows::with(InstallSpec::new(shell, system.clone()));
    windows.root_env(RootEnv::default().motion(craft_behavior::MotionMode::Off));
    system.set_app_active(Some(true));
    let bed = MenuUnderPalette::in_windows(windows);
    bed.open.set(true);
    let settled = || (0..9).map(|_| bed.frame(vec![])).last().expect("the menu had time to settle");
    let active = settled();
    let (_, tool) = builder_titled(&active, "tool");
    let (_, menu) = MenuUnderPalette::lifted(&active).expect("the menu has a lifted window");
    let on_top = Some(egui::WindowLevel::AlwaysOnTop);
    let delay = active.root_repaint.as_secs_f64();
    assert!(delay > 1.0 && delay <= 2.0, "the root activity poll is due in more than one and at most two seconds, got {delay}s");

    system.set_app_active(Some(false));
    let clear_after_poll = settled().builders.iter().all(|(_, builder)| builder.window_level != on_top);
    assert_eq!(
        (tool.owner, tool.window_level, menu.window_level, clear_after_poll),
        (Some(ViewportId::ROOT), Some(egui::WindowLevel::Normal), on_top, true),
        "the menu over the owned palette starts topmost and clears the topmost level when the app goes inactive"
    );
}

/// A lifted menu never requests focus for its minimized owner, which would restore that window. On Windows the owner
/// owns the palette too, which hides in the frame that reports the owner minimized, so the menu's window closes then.
#[trial]
fn a_menu_above_a_palette_leaves_its_minimized_owner_alone() {
    for (os, lifted) in [(Os::Windows, false), (Os::Linux, true)] {
        let shell = ShellInfo::default().os(os).backend(Backend::X11).caps(Caps::native(os));
        let bed = MenuUnderPalette::in_windows(Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new()))));
        bed.open.set(true);
        bed.frame(vec![]);
        bed.frame(vec![]);
        let window = bed.window();
        bed.windows.root_info(ViewportInfo {
            focused: Some(false),
            minimized: Some(true),
            inner_rect: Some(Rect::from_min_size(Pos2::ZERO + MenuUnderPalette::ORIGIN, Vec2::new(800.0, 600.0))),
            ..ViewportInfo::default()
        });
        bed.windows.focus(window);
        let out = bed.frame(vec![]);
        assert_eq!(MenuUnderPalette::lifted(&out).is_some(), lifted, "{os:?}: the menu's window when its owner reports minimized");
        assert_eq!(focus_requests(&out, ViewportId::ROOT), 0, "{os:?}: the minimized owner receives no focus request");
    }
}

/// While another app has the focus, a menu above a palette shows in the main window alone, so nothing of it stays over
/// the other app, and the palette neither hides nor moves the menu. The menu shows above the palette again once the app
/// is back, in front of the palette that took its level back.
#[trial]
fn a_menu_above_a_palette_leaves_the_desktop_while_the_app_is_away() {
    for (os, gone_within) in [(Os::Windows, 2), (Os::Linux, 34), (Os::Mac, 34)] {
        let shell = ShellInfo::default().os(os).backend(Backend::X11).caps(Caps::native(os));
        let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
        let bed = MenuUnderPalette::with_tool(windows, WindowSpec::tool().owned(false));
        bed.open.set(true);
        let active = (0..3).map(|_| bed.frame(vec![])).last().expect("the menu had time to settle");
        assert_eq!(builder_titled(&active, "tool").1.window_level, Some(egui::WindowLevel::AlwaysOnTop), "{os:?}: the active palette starts topmost");
        let window = bed.window();
        let root = |focused| ViewportInfo {
            focused: Some(focused),
            inner_rect: Some(Rect::from_min_size(Pos2::ZERO + MenuUnderPalette::ORIGIN, Vec2::new(800.0, 600.0))),
            ..ViewportInfo::default()
        };
        bed.windows.root_info(root(false));
        let mut shown = true;
        let mut away = |frames: usize| {
            let mut last = None;
            for _ in 0..frames {
                let out = bed.frame(vec![]);
                shown = MenuUnderPalette::palette_shown(&out, shown);
                assert!(shown, "{os:?}: the palette stays shown while the app is away");
                last = Some(out);
            }
            last.expect("a frame ran")
        };
        away(gone_within);
        let out = away(1);
        assert!(MenuUnderPalette::lifted(&out).is_none(), "{os:?}: the menu's window goes with the app's focus");
        assert!(texts_of(&out, ViewportId::ROOT).iter().any(|(text, _)| text == "Item"), "{os:?}: the menu stays open in the main window");
        assert!(bed.closed.borrow().is_empty(), "{os:?}: nothing closed the menu");
        let expected = if os == Os::Mac { egui::WindowLevel::Normal } else { egui::WindowLevel::AlwaysOnBottom };
        assert_eq!(builder_titled(&out, "tool").1.window_level, Some(expected), "{os:?}: the palette drops when the app is away");
        bed.windows.root_info(root(true));
        for _ in 0..3 {
            assert!(MenuUnderPalette::palette_shown(&bed.frame(vec![]), true), "{os:?}: the palette stays shown as the app returns");
        }
        let tool = builder_titled(&bed.frame(vec![]), "tool").0;
        assert_eq!(bed.window(), window, "{os:?}: the menu shows above the palette again");
        assert!(bed.windows.in_front(window, tool), "{os:?}: the menu's window is in front of the palette again");
    }
}

/// A press that gives the menu's window above a palette the focus does not count as leaving the app, though neither it nor
/// the main window reports the focus for some frames: the menu's window stays.
#[trial]
fn a_menu_above_a_palette_stays_while_the_focus_moves_between_its_windows() {
    let bed = MenuUnderPalette::open();
    let window = bed.window();
    for _ in 0..40 {
        bed.frame(vec![]);
    }
    let at = bed.row_in(window);
    bed.windows.send(window, vec![moved(at), press(at)]);
    bed.frame(vec![]);
    bed.windows.root_info(ViewportInfo {
        focused: Some(false),
        inner_rect: Some(Rect::from_min_size(Pos2::ZERO + MenuUnderPalette::ORIGIN, Vec2::new(800.0, 600.0))),
        ..ViewportInfo::default()
    });
    for frame in 0..5 {
        let out = bed.frame(vec![]);
        assert!(MenuUnderPalette::lifted(&out).is_some(), "the menu's window stays in frame {frame} without the focus");
    }
}

/// A refused lifted window is tried once while its layer stays open, hides the palette, and is tried again after reopening.
#[trial]
fn a_refused_menu_window_above_a_palette_waits_until_the_layer_reopens() {
    let bed = MenuUnderPalette::open();
    let window = bed.window();
    bed.open.set(false);
    for _ in 0..3 {
        bed.frame(vec![]);
    }
    bed.windows.refuse(window);
    bed.open.set(true);
    let mut shown = true;
    for _ in 0..5 {
        let out = bed.frame(vec![]);
        let (tool, _) = builder_titled(&out, "tool");
        for (id, command) in out.commands {
            if let (true, ViewportCommand::Visible(visible)) = (id == tool, command) {
                shown = visible;
            }
        }
    }
    assert_eq!(bed.windows.refused_attempts(window), 1, "the open layer attempts its refused window only once");
    assert!(!shown, "the palette hides while the root's popup cannot be lifted");
    bed.open.set(false);
    for _ in 0..3 {
        bed.frame(vec![]);
    }
    bed.open.set(true);
    for _ in 0..3 {
        bed.frame(vec![]);
    }
    assert_eq!(bed.windows.refused_attempts(window), 2, "reopening the layer makes one new attempt");
}

/// A menu's window that showed above a palette and cannot show any more hides the palette in the next frame, which the
/// failing one schedules, and ends the press the window held.
#[trial]
fn a_menu_window_lost_above_a_palette_hides_the_palette_at_once() {
    let bed = MenuUnderPalette::open();
    let window = bed.window();
    let at = bed.row_in(window);
    bed.windows.send(window, vec![moved(at), press(at)]);
    let shown = MenuUnderPalette::palette_shown(&bed.frame(vec![]), true);
    assert!(MenuUnderPalette::palette_shown(&bed.frame(vec![]), shown), "the palette shows under the lifted menu");
    assert!(bed.down.get(), "the main window holds the press");
    bed.windows.refuse(window);
    let failing = bed.frame(vec![]);
    assert!(failing.root_repaint.is_zero(), "the failed window schedules the frame that hides the palette");
    assert!(!MenuUnderPalette::palette_shown(&bed.frame(vec![]), true), "the palette hides in the frame after the failed one");
    bed.frame(vec![]);
    assert!(!bed.down.get(), "the press of the lost window ended");
}

/// A tooltip of a menu whose window above a palette cannot show any more shows in no window either, from that frame on.
#[trial]
fn a_tooltip_over_a_lost_menu_window_shows_in_no_window() {
    let windows = on_x11();
    let desktop = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
    windows.root_info(ViewportInfo { focused: Some(true), inner_rect: Some(desktop), ..ViewportInfo::default() });
    let palette = Rect::from_min_size(Pos2::ZERO, Vec2::splat(300.0));
    let frame = || {
        windows.child_info(ViewportInfo { focused: Some(false), inner_rect: Some(palette), outer_rect: Some(palette), ..ViewportInfo::default() });
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
            Modal { common: Common::new(), props: menu_layer() }.id_salt("menu").show(ui, |ui, _| {
                let props = ContainerProps::new().mount(Mount::Layer(layer_at_the_menu(Overlay::tooltip())));
                Modal { common: Common::new(), props }.id_salt("tip").show(ui, |_, _| {});
            });
        })
    };
    let passes = |out: &Out| -> Vec<(ViewportId, bool)> {
        let layer = |id: ViewportId| {
            out.builders.iter().find(|(of, builder)| *of == id && builder.title.as_deref().is_some_and(|title| title.starts_with("layer ")))
        };
        out.trees.iter().filter_map(|(id, _)| layer(*id)).map(|(id, builder)| (*id, builder.mouse_passthrough == Some(true))).collect()
    };
    for _ in 0..4 {
        frame();
    }
    let shown = passes(&frame());
    let [(menu, false), (_, true)] = shown[..] else { panic!("the menu and its tooltip show above the palette: {shown:?}") };
    windows.refuse(menu);
    for lost in 0..3 {
        assert_eq!(passes(&frame()), [], "frame {lost} without the menu's window shows no tooltip window");
    }
}

/// A menu's window above a palette that a press gave the focus hands it back to the main window, which reads as focused
/// meanwhile and gets the keys.
#[trial]
fn a_root_menu_above_a_palette_leaves_the_keys_with_the_main_window() {
    let bed = MenuUnderPalette::open();
    let window = bed.window();
    let outs: Vec<Out> = (0..2).map(|_| bed.frame(vec![])).collect();
    assert_eq!(outs.iter().map(|out| focus_requests(out, ViewportId::ROOT)).sum::<usize>(), 0, "nothing asks for a focus that did not move");
    bed.windows.focus(window);
    bed.windows.root_info(ViewportInfo {
        focused: Some(false),
        inner_rect: Some(Rect::from_min_size(Pos2::ZERO + MenuUnderPalette::ORIGIN, Vec2::new(800.0, 600.0))),
        ..ViewportInfo::default()
    });
    let outs: Vec<Out> = vec![bed.frame(vec![Event::WindowFocused(false)]), bed.frame(vec![])];
    assert_eq!(outs.iter().map(|out| focus_requests(out, ViewportId::ROOT)).sum::<usize>(), 1, "the main window asks for the focus back once");
    let focused = WindowHost::of(&bed.windows.ctx).facts(ViewportId::ROOT).map(|facts| facts.focused);
    assert_eq!(focused, Some(true), "the main window reads as focused");
    bed.windows.send(window, vec![key_press(egui::Key::Escape, egui::Modifiers::NONE)]);
    bed.frame(vec![]);
    bed.frame(vec![]);
    assert_eq!(bed.closed.borrow().first(), Some(&CloseReason::Escape), "a key pressed in the menu's window reaches the menu");
}

/// The window of a menu above a palette takes the focus while a native dialog is open: the main window asks for it back
/// only once the dialog is closed and the app is active. So it does when the menu's window had the focus before the
/// dialog and gets it again.
#[trial]
fn a_root_menu_above_a_palette_gives_the_focus_back_after_a_native_dialog() {
    let system = Arc::new(FakeSystem::new());
    system.set_app_active(Some(true));
    let bed = MenuUnderPalette::in_windows(Windows::with(InstallSpec::new(linux_on(Backend::X11), system.clone())));
    bed.open.set(true);
    after_frames(2, || bed.frame(vec![]));
    let window = bed.window();
    let requests = || (0..3).map(|_| focus_requests(&bed.frame(vec![]), ViewportId::ROOT)).sum::<usize>();
    bed.windows.external_modal(true);
    bed.windows.focus(window);
    let main = Rect::from_min_size(Pos2::ZERO + MenuUnderPalette::ORIGIN, Vec2::new(800.0, 600.0));
    bed.windows.root_info(ViewportInfo { focused: Some(false), inner_rect: Some(main), ..ViewportInfo::default() });
    assert_eq!(requests(), 0, "the dialog is open");
    assert!(MenuUnderPalette::lifted(&bed.frame(vec![])).is_some(), "premise: the menu's window stays open");
    system.set_app_active(Some(false));
    bed.windows.external_modal(false);
    let inactive = bed.frame(vec![]);
    assert_eq!(MenuUnderPalette::lifted(&inactive).map(|(id, _)| id), Some(window), "premise: the same menu window stays open");
    assert_eq!(bed.windows.facts(window).focused, Some(true), "premise: the menu's window still reports the focus");
    assert_eq!(focus_requests(&inactive, ViewportId::ROOT), 0, "the dialog is closed and the system reports the app inactive");
    system.set_app_active(Some(true));
    assert_eq!(requests(), 1, "the system reports the app active again");

    // The main window still reports the focus it lost to the native dialog.
    bed.windows.root_info(ViewportInfo { focused: Some(true), inner_rect: Some(main), ..ViewportInfo::default() });
    bed.windows.external_modal(true);
    bed.windows.focus(ViewportId::from_hash_of("the dialog"));
    assert_eq!(requests(), 0, "the dialog has the focus");
    bed.windows.external_modal(false);
    bed.windows.focus(window);
    assert_eq!(requests(), 1, "the menu's window has the focus again after the dialog");
}

/// On macOS a menu's window can open while the main window still reports the focus it lost to a native dialog. The
/// main window sends no focus request.
#[trial]
fn a_root_menu_above_a_palette_leaves_the_focus_with_a_native_dialog_on_macos() {
    let bed = MenuUnderPalette::in_windows(windows_on(Os::Mac));
    bed.windows.external_modal(true);
    bed.open.set(true);
    let outs: Vec<Out> = (0..4).map(|_| bed.frame(vec![])).collect();
    assert!(outs.iter().any(|out| MenuUnderPalette::lifted(out).is_some()), "premise: the menu's window opens");
    assert_eq!(
        outs.iter().map(|out| focus_requests(out, ViewportId::ROOT)).sum::<usize>(),
        0,
        "the main window leaves the focus to the native dialog"
    );
}

/// macOS gives a window that appears the focus: the main window asks for it back in the frame its menu's window opens
/// in, and an app without the focus opens no such window and asks for nothing.
#[trial]
fn a_root_menu_above_a_palette_leaves_the_focus_with_the_main_window_on_macos() {
    for focused in [true, false] {
        let shell = ShellInfo::default().os(Os::Mac).caps(Caps::native(Os::Mac));
        let bed = MenuUnderPalette::in_windows(Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new()))));
        let main = Rect::from_min_size(Pos2::ZERO + MenuUnderPalette::ORIGIN, Vec2::new(800.0, 600.0));
        bed.windows.root_info(ViewportInfo { focused: Some(focused), inner_rect: Some(main), ..ViewportInfo::default() });
        bed.frame(vec![]);
        bed.open.set(true);
        let outs: Vec<Out> = (0..4).map(|_| bed.frame(vec![])).collect();
        let opens = outs.iter().position(|out| MenuUnderPalette::lifted(out).is_some());
        assert_eq!(opens.is_some(), focused, "the menu's window opens while the app has the focus");
        let asked: Vec<usize> = outs.iter().map(|out| focus_requests(out, ViewportId::ROOT)).collect();
        let expected: Vec<usize> = (0..outs.len()).map(|frame| usize::from(opens == Some(frame))).collect();
        assert_eq!(asked, expected, "asked in the opening frame alone, with the main window's focus {focused}");
    }
}

/// On Windows the menu's window above a palette opens hidden and shows after its first pass, which already looks for the
/// OS window to route its presses: no press reaches the window before its routing was tried.
#[trial]
fn a_root_menu_above_a_palette_is_routed_before_it_shows_on_windows() {
    let shell = ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows));
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
    let desktop = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
    let scaled = |focused, rect| ViewportInfo {
        focused: Some(focused),
        inner_rect: Some(rect),
        outer_rect: Some(rect),
        native_pixels_per_point: Some(1.0),
        ..ViewportInfo::default()
    };
    windows.root_info(scaled(true, desktop));
    let frame = |menu: bool| {
        windows.child_info(scaled(false, Rect::from_min_size(Pos2::ZERO, Vec2::splat(300.0))));
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
            if menu {
                Modal { common: Common::new(), props: menu_layer() }.id_salt("menu").show(ui, |_, _| {});
            }
        })
    };
    for _ in 0..3 {
        frame(false);
    }
    let Some((out, (window, builder))) = (0..4).map(|_| frame(true)).find_map(|out| MenuUnderPalette::lifted(&out).map(|lifted| (out, lifted)))
    else {
        panic!("the menu shows above the palette")
    };
    assert_eq!(builder.visible, Some(false), "the window opens hidden");
    assert!(out.commands.contains(&(window, ViewportCommand::Visible(true))), "it shows after its first pass");
    assert_eq!(
        craft_ui::testing::windows::first_route_while_hidden(&windows.ctx, window),
        Some(true),
        "routing was attempted while the lift was hidden"
    );
}

/// The menu's window above a palette is not one of the app's windows: the main window is the one under its place, and a
/// press does not activate it.
#[trial]
fn a_root_menu_above_a_palette_is_no_window_of_the_app() {
    use craft_window::native::Hits as _;
    let bed = MenuUnderPalette::open();
    let window = bed.window();
    let Some(place) = bed.windows.facts(window).inner_rect else { panic!("the menu's window has a place") };
    let host = WindowHost::of(&bed.windows.ctx);
    let under = host.viewports_at(place.center());
    assert!(under.contains(&ViewportId::ROOT) && !under.contains(&window), "the windows under the menu: {under:?}");
    assert!(!host.install_hit_sink(window).activates(), "a press leaves the keyboard where it is");
    assert!(host.install_hit_sink(ViewportId::ROOT).activates(), "a press in the main window activates it");
}

/// A primary-selection paste in a menu above a palette reaches its owner at the same place, with or without focus.
#[trial]
fn a_middle_click_paste_in_a_menu_above_a_palette_reaches_its_owner() {
    for focused in [false, true] {
        let bed = MenuUnderPalette::open();
        let window = bed.window();
        let at = bed.row_in(window);
        let owner_at = bed.row.borrow().rect.center();
        if focused {
            bed.windows.focus(window);
        }
        bed.windows.send(window, vec![Event::MiddleClickPaste { pos: at, text: "primary selection".to_owned() }]);
        bed.frame(vec![]);
        bed.frame(vec![]);
        assert_eq!(
            bed.pasted.borrow().as_slice(),
            [(owner_at, "primary selection".to_owned())],
            "the paste reaches the owner once at the row's center with focus {focused}"
        );
    }
}

/// Text and an image pasted while the window of a popover above a palette has the focus run the app's Paste, as they do
/// in the window of the popover's owner. Without the focus the popover's window hands on neither.
#[trial]
fn a_paste_in_a_popover_above_a_palette_reaches_its_owner() {
    let image = Event::PasteImage(Arc::new(egui::ColorImage::filled([1, 1], egui::Color32::RED)));
    for paste in [Event::Paste("text".to_owned()), image] {
        let windows = on_x11();
        let main = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
        windows.root_info(ViewportInfo { focused: Some(true), inner_rect: Some(main), ..ViewportInfo::default() });
        let frame = |events: Vec<Event>| {
            let place = Some(Rect::from_min_size(Pos2::ZERO, Vec2::splat(300.0)));
            windows.child_info(ViewportInfo { focused: Some(false), inner_rect: place, outer_rect: place, ..ViewportInfo::default() });
            windows.frame(events, vec![], |ui| {
                Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
                let props = ContainerProps::new().mount(Mount::Layer(layer_at_the_menu(Overlay::popover())));
                Modal { common: Common::new(), props }.id_salt("popover").show(ui, |_, _| {});
            })
        };
        let Some((popover, _)) = MenuUnderPalette::lifted(&after_frames(4, || frame(vec![]))) else {
            panic!("the popover shows in a window above the palette")
        };
        frame(vec![paste.clone()]);
        assert_eq!(pastes_run(&windows), 1, "CONTROL: {paste:?} in the owner's own window runs Paste");
        for focused in [false, true] {
            if focused {
                windows.focus(popover);
            }
            windows.send(popover, vec![paste.clone()]);
            after_frames(2, || frame(vec![]));
            assert_eq!(pastes_run(&windows), usize::from(focused), "{paste:?} in the popover's window with the focus {focused}");
        }
    }
}

/// Closing a document with a menu above a palette removes its lifted-layer state without another document input.
#[trial]
fn a_closed_document_leaves_no_lifted_layer_state() {
    use craft_ui::testing::windows::has_lift_state;

    let windows = on_x11();
    let main = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
    windows.root_info(ViewportInfo { focused: Some(true), inner_rect: Some(main), ..ViewportInfo::default() });
    let frame = |document: bool| {
        let place = Some(Rect::from_min_size(Pos2::ZERO, Vec2::splat(300.0)));
        windows.child_info(ViewportInfo { focused: Some(false), inner_rect: place, outer_rect: place, ..ViewportInfo::default() });
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
            let menu = |ui: &mut egui::Ui| {
                Modal { common: Common::new(), props: menu_layer() }.id_salt("menu").show(ui, |_, _| {});
            };
            menu(ui);
            if document {
                Palette::new("document", Some(WindowSpec::document())).show(ui, |ui, _| menu(ui));
            }
        })
    };
    for _ in 0..4 {
        frame(false);
    }
    let out = frame(true);
    let (document, _) = builder_titled(&out, "document");
    assert!(has_lift_state(&windows.ctx, document), "a newly opened document keeps its lift before it is reported");
    let out = frame(true);
    let document_at = out.trees.iter().position(|(window, _)| *window == document).expect("the document ran");
    let lifted = out.trees[..document_at].iter().rev().find(|(window, _)| {
        out.builders.iter().any(|(id, builder)| id == window && builder.title.as_deref().is_some_and(|title| title.starts_with("layer ")))
    });
    let Some((lifted, _)) = lifted else { panic!("the document's menu shows above the palette") };
    let size = windows.facts(*lifted).inner_rect.expect("the lifted window has a place").size();
    let at = Rect::from_min_size(Pos2::ZERO, size).center();
    windows.send(*lifted, vec![moved(at), press(at)]);
    frame(true);
    frame(false);
    assert!(has_lift_state(&windows.ctx, document), "the recently shown lift keeps its owner through the reporting delay");
    for _ in 0..3 {
        frame(false);
    }
    assert!(!has_lift_state(&windows.ctx, document), "the root end hook drops all state of the closed document");
    assert!(has_lift_state(&windows.ctx, ViewportId::ROOT), "the open root keeps its lifted menu");
}

/// Two windows each have a menu shown above a palette: the pointer entering the one menu does not keep it in the other.
#[trial]
fn the_pointer_leaves_one_windows_menu_above_a_palette_for_anothers() {
    let windows = on_x11();
    let main = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
    windows.root_info(ViewportInfo { focused: Some(true), inner_rect: Some(main), ..ViewportInfo::default() });
    let pointer = Cell::new(None);
    let frame = || {
        // The palette and the document window share one place.
        let place = Some(Rect::from_min_size(Pos2::ZERO, Vec2::splat(300.0)));
        windows.child_info(ViewportInfo { focused: Some(false), inner_rect: place, outer_rect: place, ..ViewportInfo::default() });
        windows.frame(vec![], vec![], |ui| {
            pointer.set(ui.ctx().input(|input| input.pointer.latest_pos()));
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
            let menu = |ui: &mut egui::Ui| {
                Modal { common: Common::new(), props: menu_layer() }.id_salt("menu").show(ui, |_, _| {});
            };
            menu(ui);
            Palette::new("document", Some(WindowSpec::document())).show(ui, |ui, _| menu(ui));
        })
    };
    for _ in 0..4 {
        frame();
    }
    let out = frame();
    let menu = |window: &ViewportId| {
        let title = out.builders.iter().find(|(id, _)| id == window).and_then(|(_, builder)| builder.title.as_deref());
        *window != ViewportId::ROOT && !matches!(title, Some("tool" | "document"))
    };
    // The main window's menu opens its window first.
    let menus: Vec<ViewportId> = out.trees.iter().map(|(window, _)| *window).filter(menu).collect();
    let [root_window, document_window] = menus[..] else { panic!("both menus show above the palette: {menus:?}") };
    let at = Pos2::new(10.0, 10.0);
    windows.send(root_window, vec![moved(at)]);
    frame();
    windows.send(document_window, vec![moved(at)]);
    frame();
    assert!(pointer.get().is_some(), "the pointer is in the main window's menu until it leaves it");
    windows.send(root_window, vec![Event::PointerGone]);
    frame();
    frame();
    assert_eq!(pointer.get(), None, "the pointer left the main window's menu");
}

/// `overlay` placed over [`menu_layer`].
fn layer_at_the_menu(overlay: Overlay) -> Overlay {
    use craft_behavior::overlay::{Align, Side};
    use craft_ui::contract::overlay::{Anchor, Place};
    let anchor = Rect::from_min_size(Pos2::new(40.0, 20.0), Vec2::splat(10.0));
    overlay.place(Place::anchored(Anchor::Rect(anchor), Side::Below, Align::Start))
}

/// The window of a popup that takes no pointer lets it through and takes no focus, whether a palette covers the popup in
/// the main window or it opens from a palette's window. A menu's window in the same places takes the pointer.
#[trial]
fn a_passive_popups_window_lets_the_pointer_through() {
    let desktop = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
    let passive = || {
        let mut overlay = Overlay::status(desktop, egui::Align2::LEFT_TOP);
        overlay.rank = craft_ui::runtime::overlay::Rank::Popup;
        overlay
    };
    for from_palette in [false, true] {
        for takes_pointer in [false, true] {
            let windows = on_x11();
            windows.root_info(ViewportInfo { focused: Some(true), inner_rect: Some(desktop), ..ViewportInfo::default() });
            let place = Some(Rect::from_min_size(Pos2::ZERO, Vec2::splat(300.0)));
            let frame = || {
                windows.child_info(ViewportInfo { focused: Some(false), inner_rect: place, outer_rect: place, ..ViewportInfo::default() });
                let popup = |ui: &mut egui::Ui| {
                    let overlay = layer_at_the_menu(if takes_pointer { Overlay::menu() } else { passive() });
                    let props = ContainerProps::new().mount(Mount::Layer(overlay));
                    Modal { common: Common::new(), props }.id_salt("popup").show(ui, |_, _| {});
                };
                windows.frame(vec![], vec![], |ui| {
                    Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| {
                        if from_palette {
                            popup(ui);
                        }
                    });
                    if !from_palette {
                        popup(ui);
                    }
                })
            };
            let outs: Vec<Out> = (0..5).map(|_| frame()).collect();
            let Some((_, builder)) = outs.iter().rev().find_map(MenuUnderPalette::lifted) else {
                panic!("the popup shows in a window, from a palette {from_palette}, taking the pointer {takes_pointer}")
            };
            assert_eq!(
                builder.mouse_passthrough == Some(true),
                !takes_pointer,
                "the pointer goes through, from a palette {from_palette}, taking the pointer {takes_pointer}"
            );
            assert!(takes_pointer || builder.active == Some(false), "a passive popup's window opens without the focus");
        }
    }
}

/// On Windows a popup that reopens during its exit fade paints in its owner until its lift can take over.
#[trial]
fn a_windows_popup_with_an_open_fade_stays_visible_until_its_lift_opens() {
    let shell = ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows));
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
    let desktop = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
    windows.root_info(ViewportInfo { focused: Some(true), inner_rect: Some(desktop), ..ViewportInfo::default() });
    let palette = Rect::from_min_size(Pos2::ZERO, Vec2::splat(300.0));
    let closed = RefCell::new(Vec::new());
    let opacity = Cell::new(None);
    let frame = |mut open| {
        opacity.set(None);
        windows.child_info(ViewportInfo { focused: Some(false), inner_rect: Some(palette), outer_rect: Some(palette), ..ViewportInfo::default() });
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
            let overlay = layer_at_the_menu(Overlay::menu().motion(craft_ui::runtime::motion::spec::OPEN_FADE));
            let props = ContainerProps::new().mount(Mount::Layer(overlay));
            Sheet { common: Common::new(), props, open: Some(Bind::bound(&mut open)), closed: &closed }.id_salt("fading popup").show(ui, |ui, _| {
                if !ui.is_sizing_pass() {
                    opacity.set(Some(ui.opacity()));
                }
                ui.label("Fading row");
            });
        })
    };
    for _ in 0..4 {
        frame(false);
    }
    let mut shown = true;
    for _ in 0..5 {
        let out = frame(true);
        shown = MenuUnderPalette::palette_shown(&out, shown);
    }
    let mut closing_opacity = Vec::new();
    for _ in 0..3 {
        let out = frame(false);
        shown = MenuUnderPalette::palette_shown(&out, shown);
        closing_opacity.push(opacity.get());
    }
    let fading = |alpha: Option<f32>| alpha.is_some_and(|alpha| 0.0 < alpha && alpha < 1.0);
    assert!(closing_opacity.iter().copied().any(fading), "the popup is still partially visible as it closes: {closing_opacity:?}");

    let mut frames = Vec::new();
    let paints_row = |out: &Out, viewport| {
        out.texts
            .iter()
            .filter(|(window, _)| *window == viewport)
            .flat_map(|(_, texts)| texts)
            .any(|text| text.text == "Fading row" && text.visible_bounds.is_positive())
    };
    for _ in 0..20 {
        let out = frame(true);
        shown = MenuUnderPalette::palette_shown(&out, shown);
        let owner_paints = paints_row(&out, ViewportId::ROOT);
        let lifted_paints = MenuUnderPalette::lifted(&out).is_some_and(|(window, builder)| {
            let visible = out.commands.iter().rev().find_map(|(id, command)| match (window == *id, command) {
                (true, ViewportCommand::Visible(visible)) => Some(*visible),
                _ => None,
            });
            visible.or(builder.visible).unwrap_or(true) && paints_row(&out, window)
        });
        frames.push((shown, lifted_paints, owner_paints, opacity.get()));
    }
    assert!(
        frames.iter().any(|(shown, lifted, paints, alpha)| !shown && !lifted && *paints && fading(*alpha)),
        "the overlapping palette yields while the reopening popup paints inline: {frames:?}"
    );
    assert!(
        frames.iter().all(|(shown, lifted, paints, _)| *lifted || (!shown && *paints)),
        "the popup is visible in every reopening frame: {frames:?}"
    );
    assert!(matches!(frames.last(), Some((true, true, _, _))), "after the fade the popup lifts and the palette returns: {frames:?}");
}

/// A passive popup can become interactive without reopening its native window.
#[trial]
fn a_lift_updates_pointer_passthrough_when_its_popup_becomes_interactive() {
    let windows = on_x11();
    let desktop = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
    windows.root_info(ViewportInfo { focused: Some(true), inner_rect: Some(desktop), ..ViewportInfo::default() });
    let palette = Rect::from_min_size(Pos2::ZERO, Vec2::splat(300.0));
    let frame = |interactive| {
        windows.child_info(ViewportInfo { focused: Some(false), inner_rect: Some(palette), outer_rect: Some(palette), ..ViewportInfo::default() });
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
            let overlay = if interactive {
                Overlay::menu()
            } else {
                let mut overlay = Overlay::status(desktop, egui::Align2::LEFT_TOP);
                overlay.rank = craft_ui::runtime::overlay::Rank::Popup;
                overlay
            };
            let props = ContainerProps::new().mount(Mount::Layer(layer_at_the_menu(overlay)));
            Modal { common: Common::new(), props }.id_salt("popup").show(ui, |_, _| {});
        })
    };
    for _ in 0..5 {
        frame(false);
    }
    let passive = frame(false);
    let (id, builder) = MenuUnderPalette::lifted(&passive).expect("the passive popup has a window");
    assert_eq!(builder.mouse_passthrough, Some(true));
    let interactive = frame(true);
    let (current, builder) = MenuUnderPalette::lifted(&interactive).expect("the interactive popup still has its window");
    assert_eq!(current, id);
    assert_eq!(builder.mouse_passthrough, Some(false));
    assert!(interactive.commands.contains(&(id, ViewportCommand::MousePassthrough(false))));
}

/// A popup fading out over a palette can still paint while clicks pass through it.
#[trial]
fn a_closing_x11_lift_lets_the_pointer_through() {
    let windows = on_x11();
    let desktop = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
    windows.root_info(ViewportInfo { focused: Some(true), inner_rect: Some(desktop), ..ViewportInfo::default() });
    let palette = Rect::from_min_size(Pos2::ZERO, Vec2::splat(300.0));
    let closed = RefCell::new(Vec::new());
    let frame = |mut open| {
        windows.child_info(ViewportInfo { focused: Some(false), inner_rect: Some(palette), outer_rect: Some(palette), ..ViewportInfo::default() });
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
            let overlay = layer_at_the_menu(Overlay::menu().motion(craft_ui::runtime::motion::spec::OPEN_FADE));
            let props = ContainerProps::new().mount(Mount::Layer(overlay));
            Sheet { common: Common::new(), props, open: Some(Bind::bound(&mut open)), closed: &closed }.id_salt("closing popup").show(ui, |ui, _| {
                ui.label("Closing row");
            });
        })
    };
    for _ in 0..19 {
        frame(true);
    }
    let open = frame(true);
    let (window, builder) = MenuUnderPalette::lifted(&open).expect("the open popup has a lift");
    assert_eq!(builder.mouse_passthrough, Some(false));
    let closing = (0..6)
        .map(|_| frame(false))
        .find(|out| texts_of(out, window).iter().any(|(label, _)| label == "Closing row"))
        .expect("the closing row still paints in the lift");
    let (current, builder) = MenuUnderPalette::lifted(&closing).expect("the closing popup still has a lift");
    assert_eq!(current, window);
    assert_eq!(builder.mouse_passthrough, Some(true));
    assert!(closing.commands.contains(&(window, ViewportCommand::MousePassthrough(true))));
}

/// A layer opened from a menu that shows above a palette shows above the menu's window where it covers it, and a
/// tooltip there lets the pointer through. A tooltip of the main window itself opens no window.
#[trial]
fn a_layer_over_a_root_menu_above_a_palette_shows_above_it() {
    let windows = on_x11();
    let desktop = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
    windows.root_info(ViewportInfo { focused: Some(true), inner_rect: Some(desktop), ..ViewportInfo::default() });
    let palette = Rect::from_min_size(Pos2::ZERO, Vec2::splat(300.0));
    let frame = |menu: bool| {
        windows.child_info(ViewportInfo { focused: Some(false), inner_rect: Some(palette), outer_rect: Some(palette), ..ViewportInfo::default() });
        let tooltip = |ui: &mut egui::Ui| {
            let props = ContainerProps::new().mount(Mount::Layer(layer_at_the_menu(Overlay::tooltip())));
            Modal { common: Common::new(), props }.id_salt("tip").show(ui, |_, _| {});
        };
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
            if menu {
                Modal { common: Common::new(), props: menu_layer() }.id_salt("menu").show(ui, |ui, _| tooltip(ui));
            } else {
                tooltip(ui);
            }
        })
    };
    // Each layer's window and whether it lets the pointer through, in pass order.
    let layers = |out: &Out| -> Vec<(ViewportId, bool)> {
        let builder = |window: ViewportId| out.builders.iter().find(|(id, _)| *id == window).map(|(_, builder)| builder);
        let passes = out.trees.iter().map(|(window, _)| *window).filter(|window| *window != ViewportId::ROOT);
        passes
            .filter_map(|window| {
                let builder = builder(window)?;
                (builder.title.as_deref() != Some("tool")).then_some((window, builder.mouse_passthrough == Some(true)))
            })
            .collect()
    };
    for _ in 0..4 {
        assert!(layers(&frame(false)).is_empty(), "the main window's tooltip stays in it");
    }
    let opened = (0..4).map(|_| layers(&frame(true))).find(|shown| !shown.is_empty()).expect("both layers open their windows");
    let [(menu, false), (tooltip, true)] = opened[..] else {
        panic!("the menu opens before the tooltip and only the tooltip lets the pointer through: {opened:?}")
    };
    for _ in 0..4 {
        frame(true);
    }
    assert!(windows.in_front(tooltip, menu), "the tooltip's window stacks above the menu's window");
}

/// A menu opened from another one that alone lies under a palette stays above it when the palette moves over both: the
/// outer menu's window opens later, and the inner one comes in front of it.
#[trial]
fn a_menu_opened_from_a_menu_stays_above_it_when_the_outer_one_is_lifted_later() {
    use craft_behavior::overlay::{Align, Side};
    use craft_ui::contract::overlay::{Anchor, Place};
    let windows = on_x11();
    let desktop = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
    windows.root_info(ViewportInfo { focused: Some(true), inner_rect: Some(desktop), ..ViewportInfo::default() });
    let frame = |palette: Rect| {
        windows.child_info(ViewportInfo { focused: Some(false), inner_rect: Some(palette), outer_rect: Some(palette), ..ViewportInfo::default() });
        let anchor = Rect::from_min_size(desktop.center(), Vec2::splat(10.0));
        let inner = Overlay::menu().place(Place::anchored(Anchor::Rect(anchor), Side::Below, Align::Start));
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
            Modal { common: Common::new(), props: menu_layer() }.id_salt("outer").show(ui, |ui, _| {
                let props = ContainerProps::new().mount(Mount::Layer(inner.clone()));
                Modal { common: Common::new(), props }.id_salt("inner").show(ui, |_, _| {});
            });
        })
    };
    let lifted = |out: &Out| -> Vec<ViewportId> {
        let layer = |(_, builder): &&(ViewportId, ViewportBuilder)| builder.title.as_deref().is_some_and(|title| title.starts_with("layer "));
        out.builders.iter().filter(layer).map(|(id, _)| *id).collect()
    };
    let beside = Rect::from_min_max(desktop.center(), desktop.max);
    for _ in 0..5 {
        frame(beside);
    }
    let inner = lifted(&frame(beside));
    assert_eq!(inner.len(), 1, "only the inner menu lies under the palette");
    let inner = inner[0];
    for later in 0..3 {
        let both = lifted(&frame(desktop));
        let Some(outer) = both.iter().copied().find(|id| *id != inner).filter(|_| both.len() == 2) else {
            panic!("both menus show above the palette: {both:?}")
        };
        // The frame that shows the outer window raises the inner one in no set order; the next one raises it above.
        assert!(later == 0 || windows.in_front(inner, outer), "the inner menu's window is in front in frame {later} after the outer one's opened");
    }
}

#[trial]
fn an_open_submenu_is_raised_after_its_menu_is_restacked() {
    for windows in [on_x11(), on_mac()] {
        submenu_is_raised_after_its_menu_is_restacked(&windows);
    }
}

fn submenu_is_raised_after_its_menu_is_restacked(windows: &Windows) {
    let desktop = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
    windows.root_info(ViewportInfo { focused: Some(true), inner_rect: Some(desktop), ..ViewportInfo::default() });
    let palette = Rect::from_min_size(Pos2::ZERO, Vec2::splat(300.0));
    let frame = |second, nested| {
        windows.child_info(ViewportInfo { focused: Some(false), inner_rect: Some(palette), outer_rect: Some(palette), ..ViewportInfo::default() });
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
            if second {
                Palette::new("extra tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
            }
            Modal { common: Common::new(), props: menu_layer() }.id_salt("outer").show(ui, |ui, _| {
                if nested {
                    let props = ContainerProps::new().mount(Mount::Layer(layer_at_the_menu(Overlay::menu())));
                    Modal { common: Common::new(), props }.id_salt("inner").show(ui, |_, _| {});
                }
            });
        })
    };
    let lifted = |out: &Out| {
        out.builders
            .iter()
            .filter(|(_, builder)| builder.title.as_deref().is_some_and(|title| title.starts_with("layer ")))
            .map(|(window, _)| *window)
            .collect::<Vec<_>>()
    };
    for _ in 0..5 {
        frame(false, false);
    }
    let outer = lifted(&frame(false, false));
    let [outer] = outer[..] else { panic!("only the outer menu must be lifted: {outer:?}") };
    for _ in 0..5 {
        frame(false, true);
    }
    let inner = lifted(&frame(false, true));
    let inner = inner.into_iter().find(|window| *window != outer).expect("the inner menu must be lifted too");
    assert!(windows.in_front(inner, outer), "the submenu is initially above the outer menu");
    let raises: Vec<Out> = (0..7).map(|_| frame(true, true)).collect();
    let raised = |out: &Out, window| out.raises(window) > 0;
    let outer_frame = raises.iter().rposition(|out| raised(out, outer)).expect("the second palette restacks the outer menu");
    assert!(
        raises[outer_frame + 1..].iter().any(|out| raised(out, inner)),
        "the submenu is raised in a later frame so native output order cannot leave it below the outer menu"
    );
    assert!(windows.in_front(inner, outer), "the submenu ends above the outer menu");
}

#[trial]
fn a_translucent_menu_does_not_open_an_opaque_lift_on_windows() {
    let shell = ShellInfo::default().os(Os::Windows).backend(Backend::X11).caps(Caps::native(Os::Windows));
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
    windows.root_env(RootEnv::default().motion(craft_behavior::MotionMode::Off));
    let desktop = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
    windows.root_info(ViewportInfo { focused: Some(true), inner_rect: Some(desktop), ..ViewportInfo::default() });
    let palette = Rect::from_min_size(Pos2::ZERO, Vec2::splat(300.0));
    let frame = |menu| {
        windows.child_info(ViewportInfo { focused: Some(false), inner_rect: Some(palette), outer_rect: Some(palette), ..ViewportInfo::default() });
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
            if menu {
                let props = ContainerProps::new().mount(Mount::Layer(layer_at_the_menu(Overlay::menu().opacity(0.6))));
                Modal { common: Common::new(), props }.id_salt("translucent menu").show(ui, |ui, _| {
                    ui.label("Item");
                });
            }
        })
    };
    for _ in 0..4 {
        frame(false);
    }
    let open: Vec<Out> = (0..5).map(|_| frame(true)).collect();
    assert!(
        open.iter().all(|out| MenuUnderPalette::lifted(out).is_none()),
        "the translucent popup stays in the window that can paint its background"
    );
    assert!(!open.iter().fold(true, |shown, out| MenuUnderPalette::palette_shown(out, shown)), "the overlapping palette yields to the inline menu");
    let settled = open.last().expect("the open menu has drawn");
    let owner_copies = settled
        .texts
        .iter()
        .filter(|(window, _)| *window == ViewportId::ROOT)
        .flat_map(|(_, texts)| texts)
        .filter(|text| text.text == "Item" && text.visible_bounds.is_positive())
        .count();
    assert_eq!(owner_copies, 1, "the owner shows one visible menu item");
}

/// A menu and the submenu opened from it in a later frame both show above a palette that they cover. The palette stays
/// shown in every frame: as the submenu opens, as another one takes its place, and as both close.
#[trial]
fn a_palette_stays_shown_under_a_menu_and_the_submenus_it_opens() {
    use craft_behavior::overlay::{Align, Side};
    use craft_ui::contract::overlay::{Anchor, Place};
    let windows = on_x11();
    let desktop = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
    windows.root_info(ViewportInfo { focused: Some(true), inner_rect: Some(desktop), ..ViewportInfo::default() });
    let frame = |menu: bool, submenu: Option<usize>| {
        windows.child_info(ViewportInfo { focused: Some(false), inner_rect: Some(desktop), outer_rect: Some(desktop), ..ViewportInfo::default() });
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
            if menu {
                Modal { common: Common::new(), props: menu_layer() }.id_salt("menu").show(ui, |ui, _| {
                    if let Some(at) = submenu {
                        let row = Rect::from_min_size(Pos2::new(60.0, 40.0 + 30.0 * at as f32), Vec2::splat(10.0));
                        let overlay = Overlay::menu().place(Place::anchored(Anchor::Rect(row), Side::End, Align::Start));
                        let props = ContainerProps::new().mount(Mount::Layer(overlay));
                        Modal { common: Common::new(), props }.id_salt(("submenu", at)).show(ui, |_, _| {});
                    }
                });
            }
        })
    };
    for _ in 0..4 {
        frame(false, None);
    }
    let mut shown = true;
    for (menu, submenu, lifts) in [(true, None, 1), (true, Some(0), 2), (true, Some(1), 2), (true, None, 1), (true, Some(0), 2), (false, None, 0)] {
        for step in 0..4 {
            let out = frame(menu, submenu);
            shown = MenuUnderPalette::palette_shown(&out, shown);
            assert!(shown, "menu {menu}, submenu {submenu:?}: the palette shows in frame {step}");
            let layers = out.builders.iter().filter(|(_, builder)| builder.title.as_deref().is_some_and(|title| title.starts_with("layer "))).count();
            // A layer that opens has its size, and with it its window, from its second frame on.
            assert!(step == 0 || layers == lifts, "menu {menu}, submenu {submenu:?}: {layers} windows above the palette in frame {step}");
        }
    }
}

/// A palette-level document window (a floating document kept above the main window) stays shown while the root window
/// shows an app-modal layer, where a dialog may preview on its document, and a menu over its window: it keeps its place
/// above the main window, which is not raised in front of it, while each is open and once each closed.
#[trial]
fn a_palette_level_document_window_stays_shown_under_a_modal_or_menu_of_the_root() {
    for os in EVERY_OS {
        document_window_stays_under_a_layer_on(os);
    }
}

fn document_window_stays_under_a_layer_on(os: Os) {
    let windows = windows_on(os);
    windows.root_info(ViewportInfo {
        focused: Some(true),
        inner_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))),
        ..ViewportInfo::default()
    });
    let document = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0));
    let frame = |modal: bool, menu: bool| {
        windows.child_info(ViewportInfo { inner_rect: Some(document), outer_rect: Some(document), focused: Some(false), ..ViewportInfo::default() });
        windows.frame(vec![], vec![], |ui| {
            Palette::new("document", Some(WindowSpec::document().level(WindowLevel::Palette))).show(ui, |_, _| {});
            if modal {
                let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                Modal { common: Common::new(), props }.id_salt("dialog").show(ui, |_, _| {});
            }
            if menu {
                Modal { common: Common::new(), props: menu_layer() }.id_salt("menu").show(ui, |ui, _| {
                    ui.label("Item");
                });
            }
        })
    };
    let hidden = |out: &Out| out.commands.iter().any(|(id, command)| *id != ViewportId::ROOT && *command == ViewportCommand::Visible(false));
    let level = |out: &Out| builder_titled(out, "document").1.window_level;
    let on_top = Some(egui::WindowLevel::AlwaysOnTop);
    for _ in 0..4 {
        assert!(!hidden(&frame(false, false)), "{os:?}: the document window shows before any layer opens");
    }
    let under_modal: Vec<Out> = (0..4).map(|_| frame(true, false)).collect();
    assert!(!under_modal.iter().any(hidden), "{os:?}: the document window stays shown under the modal");
    assert!(under_modal.iter().all(|out| level(out) == on_top), "{os:?}: it stands above the main window under the modal");
    assert!(
        !under_modal
            .iter()
            .flat_map(|out| &out.commands)
            .any(|(id, command)| *id == ViewportId::ROOT && matches!(command, ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop))),
        "{os:?}: the main window is not raised above the document window"
    );
    let after: Vec<Out> = (0..3).map(|_| frame(false, false)).collect();
    assert!(!after.iter().any(hidden), "{os:?}: the document window does not hide as the modal closes");
    assert_eq!(after.last().and_then(level), on_top, "{os:?}: it stands above the main window again");
    let menu: Vec<Out> = (0..4).map(|_| frame(false, true)).chain((0..3).map(|_| frame(false, false))).collect();
    assert!(!menu.iter().any(hidden), "{os:?}: the document window stays shown under the menu and as it closes");
    assert_eq!(menu.last().and_then(level), on_top, "{os:?}: it stands above the main window after the menu");
}

/// A palette-level document window opened while the main window's modal is already up, after the modal's window was
/// raised above the palettes it lowered, gets the modal's window raised above it too, once. The modal covers its whole
/// window, so it has no window of its own above the documents.
#[trial]
fn a_document_window_opened_under_a_raised_modal_of_the_root_gets_the_modal_raised_above_it() {
    for os in EVERY_OS {
        modal_raised_above_a_later_document_on(os);
    }
}

fn modal_raised_above_a_later_document_on(os: Os) {
    let windows = windows_on(os);
    windows.root_info(ViewportInfo {
        focused: Some(true),
        inner_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))),
        ..ViewportInfo::default()
    });
    let document = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0));
    let frame = |second: bool| {
        windows.child_info(ViewportInfo { inner_rect: Some(document), outer_rect: Some(document), focused: Some(false), ..ViewportInfo::default() });
        windows.frame(vec![], vec![], |ui| {
            Palette::new("document", Some(WindowSpec::document().level(WindowLevel::Palette))).show(ui, |_, _| {});
            if second {
                Palette::new("second", Some(WindowSpec::document().level(WindowLevel::Palette))).show(ui, |_, _| {});
            }
            let props = ContainerProps::new().mount(Mount::Layer(Overlay::full_window(FocusPolicy::DIALOG)));
            Modal { common: Common::new(), props }.id_salt("dialog").show(ui, |_, _| {});
        })
    };
    let raises = |outs: &[Out]| {
        outs.iter()
            .flat_map(|out| &out.commands)
            .filter(|(id, command)| *id == ViewportId::ROOT && matches!(command, ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop)))
            .count()
    };
    let first: Vec<Out> = (0..6).map(|_| frame(false)).collect();
    assert!(raises(&first) > 0, "{os:?}: the main window, which holds the dialog, is raised above the first document window");
    let opened: Vec<Out> = (0..6).map(|_| frame(true)).collect();
    assert!(raises(&opened) > 0, "{os:?}: it is raised again above the document window opened under the modal");
    let later: Vec<Out> = (0..6).map(|_| frame(true)).collect();
    assert_eq!(raises(&later), 0, "{os:?}: and not again while the same windows stay lowered");
}

#[trial]
fn a_modal_raise_waits_for_a_new_root_frame() {
    for os in EVERY_OS {
        let (scheduled, resumed) = raise_after_another_palette(os, true);
        assert_eq!(scheduled, 0, "{os:?}: an extra pass must not send the raise in the palette's own root frame");
        assert!(resumed > 0, "{os:?}: the modal raises in front of the palette in a later root frame");
    }
}

#[trial]
fn a_dialog_opening_before_a_palette_in_the_same_frame_waits_for_it_on_windows() {
    let shell = ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows));
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
    let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
    windows.root_info(ViewportInfo { focused: Some(true), inner_rect: Some(rect), ..ViewportInfo::default() });
    let frame = || {
        windows.child_info(ViewportInfo { focused: Some(false), inner_rect: Some(rect), outer_rect: Some(rect), ..ViewportInfo::default() });
        windows.frame(vec![], vec![], |ui| {
            Palette::full_window("Dialog").show(ui, |_, _| {});
            Palette::new("Tool", Some(WindowSpec::tool().owned(false))).show(ui, |_, _| {});
        })
    };
    let opening = frame();
    let (dialog, builder) = builder_titled(&opening, "Dialog");
    assert_eq!(builder.visible, Some(false), "the dialog opens hidden even when the tool mounts after it");
    assert!(!opening.commands.contains(&(dialog, ViewportCommand::Visible(true))), "the dialog cannot reveal in that opening frame");
    let frames: Vec<_> = (0..4).map(|_| frame()).collect();
    let shown = frames
        .iter()
        .position(|out| out.commands.contains(&(dialog, ViewportCommand::Visible(true))))
        .expect("the dialog reveals in a later frame after the tool is lowered");
    // The tool opens topmost and lowers in a later pass of the opening frame or in a frame after it.
    let (tool, _) = builder_titled(&opening, "Tool");
    assert!(
        std::iter::once(&opening)
            .chain(frames.iter().take(shown))
            .any(|out| out.commands.contains(&(tool, ViewportCommand::WindowLevel(egui::WindowLevel::Normal)))),
        "the tool receives the ordinary level in a completed frame before the dialog reveals"
    );
}

#[trial]
fn a_dialog_waits_for_a_lifted_menu_above_an_owned_palette_on_windows() {
    let shell = ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows));
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
    windows.ctx.options_mut(|options| options.max_passes = std::num::NonZeroUsize::MIN);
    windows.root_env(RootEnv::default().motion(craft_behavior::MotionMode::Off));
    let desktop = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
    windows.root_info(ViewportInfo { focused: Some(true), inner_rect: Some(desktop), ..ViewportInfo::default() });
    let place = Rect::from_min_size(Pos2::ZERO, Vec2::splat(300.0));
    let frame = |menu, dialog| {
        windows.child_info(ViewportInfo { focused: Some(false), inner_rect: Some(place), outer_rect: Some(place), ..ViewportInfo::default() });
        windows.frame(vec![], vec![], |ui| {
            if dialog {
                Palette::full_window("Dialog").show(ui, |_, _| {});
            }
            if menu {
                let overlay = layer_at_the_menu(Overlay::menu().dismiss(Dismiss::new().modal(false)));
                let props = ContainerProps::new().mount(Mount::Layer(overlay));
                Modal { common: Common::new(), props }.id_salt("menu").show(ui, |ui, _| {
                    ui.label("Main menu");
                });
            }
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
        })
    };
    for _ in 0..4 {
        frame(false, false);
    }
    let settled = after_frames(6, || frame(true, false));
    let (tool, builder) = builder_titled(&settled, "tool");
    assert_eq!(builder.owner, Some(ViewportId::ROOT), "the main window owns the tool palette");
    assert_eq!(builder.window_level, Some(egui::WindowLevel::Normal), "the owned tool stands at the ordinary level");
    let (lift, builder) = MenuUnderPalette::lifted(&settled).expect("the menu has a lifted window");
    assert_eq!(builder.window_level, Some(egui::WindowLevel::AlwaysOnTop), "the menu stands at the topmost level");
    assert!(windows.in_front(lift, tool), "the lifted menu stands above the tool palette");

    let frames: Vec<_> = (0..5).map(|_| frame(true, true)).collect();
    let (dialog, _) = builder_titled(&frames[0], "Dialog");
    let lowered = frames
        .iter()
        .position(|out| out.builders.iter().any(|(id, builder)| *id == lift && builder.window_level == Some(egui::WindowLevel::Normal)))
        .expect("the lifted menu is built at the ordinary level");
    let shown = frames.iter().position(|out| out.commands.contains(&(dialog, ViewportCommand::Visible(true)))).expect("the dialog reveals");
    assert!(lowered < shown, "the lifted menu is built at the ordinary level in a completed frame before the dialog reveals");
    assert!(
        frames[lowered..=shown].iter().all(|out| !out.commands.contains(&(lift, ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop)))),
        "the lifted menu receives no topmost command from lowering through the dialog reveal"
    );
}

#[trial]
fn a_modal_raise_waits_for_the_app_to_return_to_the_foreground() {
    for os in EVERY_OS {
        let (while_away, resumed) = raise_after_another_palette(os, false);
        assert_eq!(while_away, 0, "{os:?}: a scheduled raise must not put the modal above another app");
        assert!(resumed > 0, "{os:?}: when the app regains focus the modal still raises above the palettes");
    }
}

/// Open a second palette-level document on `os` under a settled modal that covers its window, and count the raises in
/// the scheduling frame or while the app is away, then after normal painting resumes.
fn raise_after_another_palette(os: Os, extra_pass: bool) -> (usize, usize) {
    let windows = windows_on(os);
    if !extra_pass {
        windows.ctx.options_mut(|options| options.max_passes = std::num::NonZeroUsize::MIN);
    }
    let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
    let focus_main = |on| {
        windows.root_info(ViewportInfo { focused: Some(on), inner_rect: Some(rect), ..ViewportInfo::default() });
    };
    focus_main(true);
    let frame = |second, discard| {
        let discard = Cell::new(discard);
        windows.child_info(ViewportInfo { inner_rect: Some(rect), outer_rect: Some(rect), focused: Some(false), ..ViewportInfo::default() });
        windows.frame(vec![], vec![], |ui| {
            Palette::new("document", Some(WindowSpec::document().level(WindowLevel::Palette))).show(ui, |_, _| {});
            if second {
                Palette::new("second", Some(WindowSpec::document().level(WindowLevel::Palette))).show(ui, |_, _| {});
            }
            let props = ContainerProps::new().mount(Mount::Layer(Overlay::full_window(FocusPolicy::DIALOG)));
            Modal { common: Common::new(), props }.id_salt("dialog").show(ui, |_, _| {});
            if discard.replace(false) {
                ui.ctx().request_discard("relayout within the same root frame");
            }
        })
    };
    let raises = |out: &Out| {
        out.commands
            .iter()
            .filter(|(id, command)| *id == ViewportId::ROOT && *command == ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop))
            .count()
    };
    assert!((0..6).map(|_| raises(&frame(false, false))).sum::<usize>() > 0, "{os:?}: the original palette lowered");
    let scheduling = raises(&frame(true, extra_pass));
    let early = if extra_pass {
        scheduling
    } else {
        assert_eq!(scheduling, 0, "{os:?}: the second palette schedules a later raise");
        focus_main(false);
        let away = (0..3).map(|_| raises(&frame(true, false))).sum();
        focus_main(true);
        away
    };
    (early, (0..4).map(|_| raises(&frame(true, false))).sum())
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

/// A press that a palette's own menu takes to close itself also closes the menu that is open in the main window.
#[trial]
fn a_press_that_a_palettes_menu_absorbs_closes_the_root_menu_too() {
    for os in EVERY_OS {
        let windows = windows_on(os);
        windows.root_info(focus(true));
        let palette = Rect::from_min_size(Pos2::new(600.0, 100.0), Vec2::new(400.0, 300.0));
        let (root_closed, palette_closed) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
        let received = Cell::new(false);
        let frame = |child: Vec<Event>| {
            windows.child_info(ViewportInfo { inner_rect: Some(palette), outer_rect: Some(palette), focused: Some(true), ..ViewportInfo::default() });
            windows.frame(vec![], child, |ui| {
                Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| {
                    received.set(received.get() || ui.ctx().input(|input| input.pointer.primary_pressed()));
                    Capture { common: Common::new(), props: menu_layer(), closed: &palette_closed }.id_salt("palette menu").show(ui, |_, _| {});
                });
                Capture { common: Common::new(), props: menu_layer(), closed: &root_closed }.id_salt("menu").show(ui, |_, _| {});
            })
        };
        let at = Pos2::new(350.0, 250.0);
        for _ in 0..4 {
            frame(vec![]);
        }
        frame(vec![moved(at)]);
        assert_eq!((root_closed.borrow().len(), palette_closed.borrow().len()), (0, 0), "{os:?}: both menus stay open without a press");
        frame(vec![press(at), release(at)]);
        frame(vec![]);
        assert!(!received.get(), "{os:?}: the palette's menu takes the press");
        assert_eq!(palette_closed.borrow().first(), Some(&CloseReason::Outside), "{os:?}: the press closes the palette's menu");
        assert_eq!(root_closed.borrow().first(), Some(&CloseReason::Outside), "{os:?}: the press closes the main window's menu");
    }
}

/// A press in a window that a modal in another window blocks closes the menu open inside the modal, as a press beside the
/// menu in the modal's own window does, whichever button it is of. It reaches no window. One that an armed window pick
/// takes leaves the menu open.
#[trial]
fn a_press_that_a_modal_blocks_closes_the_menu_inside_the_modal() {
    let (primary, secondary) = (egui::PointerButton::Primary, egui::PointerButton::Secondary);
    let ways = [(false, primary, false), (true, primary, false), (false, secondary, false), (true, secondary, false), (true, primary, true)];
    for (os, (own_window, button, picks)) in EVERY_OS.into_iter().flat_map(|os| ways.map(|way| (os, way))) {
        let windows = windows_on(os);
        windows.root_info(focus(true));
        let place = Rect::from_min_size(Pos2::new(600.0, 100.0), Vec2::new(400.0, 300.0));
        let (open, closed, received) = (Cell::new(false), RefCell::new(Vec::new()), Cell::new(false));
        let menu = |ui: &mut egui::Ui| {
            if open.get() {
                Capture { common: Common::new(), props: menu_layer(), closed: &closed }.id_salt("menu").show(ui, |_, _| {});
            }
        };
        let hears = |ui: &egui::Ui| received.set(received.get() || ui.ctx().input(|input| input.pointer.any_pressed()));
        // The main window is the blocked one when the modal has a window of its own, else the palette is.
        let frame = |blocked: Vec<Event>| {
            windows.child_info(ViewportInfo { inner_rect: Some(place), outer_rect: Some(place), focused: Some(false), ..ViewportInfo::default() });
            let (root, child) = if own_window { (blocked, vec![]) } else { (vec![], blocked) };
            windows.frame(root, child, |ui| {
                if picks {
                    craft_ui::runtime::sampler::arm_window_pick(ui.ctx());
                }
                if own_window {
                    hears(ui);
                    let props = ContainerProps::new().mount(Mount::viewport_with(Overlay::modal(), WindowSpec::dialog()));
                    Modal { common: Common::new(), props }.label("dialog").id_salt("dialog").show(ui, |ui, _| menu(ui));
                } else {
                    // Unowned: Windows hides a palette the modal's window owns.
                    Palette::new("tool", Some(WindowSpec::tool().owned(false))).show(ui, |ui, _| hears(ui));
                    let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                    Modal { common: Common::new(), props }.id_salt("modal").show(ui, |ui, _| menu(ui));
                }
            })
        };
        let case = format!("{os:?}, the modal in a window of its own: {own_window}, {button:?}, a pick armed: {picks}");
        let at = Pos2::new(250.0, 250.0);
        let turned = |pressed: bool| Event::PointerButton { pos: at, button, pressed, modifiers: egui::Modifiers::NONE };
        after_frames(4, || frame(vec![]));
        open.set(true);
        after_frames(4, || frame(vec![]));
        frame(vec![moved(at)]);
        assert_eq!(*closed.borrow(), [], "{case}: the menu stays open without a press");
        frame(vec![turned(true), turned(false)]);
        frame(vec![]);
        let expected = (!picks).then_some(CloseReason::Outside);
        assert_eq!(closed.borrow().first(), expected.as_ref(), "{case}: what the blocked press closes the menu for");
        assert!(!received.get(), "{case}: the press reaches no window");
    }
}

/// The press that a modal's window blocks still closes the menu inside the modal when only a discarded pass, the one that
/// got the press, leaves that window out, also when a plugin that runs after the runtime asks for the discard.
#[trial]
fn a_press_blocked_in_a_discarded_pass_without_the_modal_closes_the_menu_inside_it() {
    for late in [false, true] {
        let windows = on_x11();
        let discards = Discards::on(&windows, late);
        windows.root_info(focus(true));
        windows.child_info(focus(false));
        let (open, leaves_out, closed) = (Cell::new(false), Cell::new(false), RefCell::new(Vec::new()));
        let frame = |blocked: Vec<Event>| {
            windows.frame(blocked, vec![], |ui| {
                if leaves_out.take() {
                    discards.ask(ui.ctx());
                    return;
                }
                let props = ContainerProps::new().mount(Mount::viewport_with(Overlay::modal(), WindowSpec::dialog()));
                Modal { common: Common::new(), props }.label("dialog").id_salt("dialog").show(ui, |ui, _| {
                    if open.get() {
                        Capture { common: Common::new(), props: menu_layer(), closed: &closed }.id_salt("menu").show(ui, |_, _| {});
                    }
                });
            })
        };
        let at = Pos2::new(250.0, 250.0);
        after_frames(4, || frame(vec![]));
        open.set(true);
        after_frames(4, || frame(vec![]));
        frame(vec![moved(at)]);
        assert_eq!(*closed.borrow(), [], "late {late}: the menu stays open without a press");
        leaves_out.set(true);
        frame(vec![press(at), release(at)]);
        assert!(!leaves_out.get(), "late {late}: the pass that left the dialog out ran");
        frame(vec![]);
        assert_eq!(closed.borrow().first(), Some(&CloseReason::Outside), "late {late}: the blocked press closes the menu");
    }
}

/// A menu that stays open under a modal in another window takes no press for its own: one that the modal blocks, and one
/// in the modal's window, leave it open. So does a blocked one in the frame in which the modal closes.
#[trial]
fn a_menu_under_a_modal_in_another_window_stays_open_on_presses_around_it() {
    // The menu shows in the main window, or in a popup window of a palette.
    for in_palette in [false, true] {
        for (in_modal, closes) in [(false, false), (true, false), (false, true)] {
            let windows = on_x11();
            windows.root_info(focus(true));
            windows.child_info(focus(false));
            let (modal, closed) = (Cell::new(false), RefCell::new(Vec::new()));
            let menu = |ui: &mut egui::Ui| {
                let overlay = layer_at_the_menu(Overlay::menu().dismiss(Dismiss::new().outside(Outside::Absorb).modal(false)));
                let props = ContainerProps::new().mount(Mount::Layer(overlay));
                Capture { common: Common::new(), props, closed: &closed }.id_salt("menu").show(ui, |_, _| {});
            };
            let frame = |root: Vec<Event>| {
                windows.frame(root, vec![], |ui| {
                    if in_palette {
                        Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| menu(ui));
                    } else {
                        menu(ui);
                    }
                    if modal.get() {
                        let props = ContainerProps::new().mount(Mount::viewport_with(Overlay::modal(), WindowSpec::dialog()));
                        Modal { common: Common::new(), props }.label("dialog").id_salt("dialog").show(ui, |_, _| {});
                    }
                })
            };
            let case = format!("the menu of a palette: {in_palette}, the press in the modal's window: {in_modal}, the modal closes: {closes}");
            after_frames(4, || frame(vec![]));
            modal.set(true);
            let dialog = builder_titled(&after_frames(4, || frame(vec![])), "dialog").0;
            assert_eq!(*closed.borrow(), [], "{case}: the menu stays open under the modal");
            let at = Pos2::new(250.0, 250.0);
            let pressed = vec![moved(at), press(at), release(at)];
            // The modal still blocks the input of the frame that no longer shows it.
            modal.set(!closes);
            if in_modal {
                windows.send(dialog, pressed);
                frame(vec![]);
            } else {
                frame(pressed);
            }
            after_frames(3, || frame(vec![]));
            assert_eq!(*closed.borrow(), [], "{case}: the press is not the menu's");
        }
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
    for os in EVERY_OS {
        palette_opened_as_a_modal_closes_appears_on(os);
    }
}

fn palette_opened_as_a_modal_closes_appears_on(os: Os) {
    let windows = windows_on(os);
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
    let out = frame(false, true);
    let (tool, builder) = builder_titled(&out, "tool");
    let mut shown = builder.visible != Some(false);
    assert!(!shown, "{os:?}: it opens hidden while the palettes yield");
    for out in [out].into_iter().chain((0..3).map(|_| frame(false, true))) {
        for (id, command) in out.commands {
            if let (true, ViewportCommand::Visible(visible)) = (id == tool, command) {
                shown = visible;
            }
        }
    }
    assert!(shown, "{os:?}: it appears once the modal is gone");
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

/// `ToggleMaximize` and `WindowHost::maximized_now` go by the state the platform tells of the window with that title, and
/// by the reported one where it tells none. In full screen, `maximized_now` is false whatever the platform tells.
#[trial]
fn toggle_maximize_goes_by_the_state_the_platform_tells() {
    let toggled = |asked: &str, reported: bool, fullscreen: bool| {
        let system = Arc::new(FakeSystem::new());
        system.set_window_maximized(asked, !reported);
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Mac).caps(Caps::native(Os::Mac)), system));
        windows.root_info(ViewportInfo {
            title: Some("Poster".to_owned()),
            ..reported_root(Rect::from_min_size(Pos2::new(100.0, 60.0), Vec2::new(800.0, 510.0)), reported, fullscreen)
        });
        windows.frame(vec![], vec![], |_| {});
        let now = Cell::new(false);
        let out = windows.frame(vec![], vec![], |ui| {
            let host = WindowHost::of(ui.ctx());
            now.set(host.maximized_now(ViewportId::ROOT));
            host.act(ViewportId::ROOT, WindowAction::ToggleMaximize);
        });
        let sent = out.commands.into_iter().find_map(|(_, command)| match command {
            ViewportCommand::Maximized(on) => Some(on),
            _ => None,
        });
        (now.get(), sent)
    };
    assert_eq!(toggled("Poster", true, false), (false, Some(true)), "the window is not zoomed any more");
    assert_eq!(toggled("Poster", false, false), (true, Some(false)), "the user zoomed the window");
    assert_eq!(toggled("Another window", true, false), (true, Some(false)), "nothing is told of this window");
    assert_eq!(toggled("Poster", false, true), (false, None), "full screen is not maximized, and the toggle is refused there");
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

#[trial]
fn an_absorbed_physical_press_leaves_pen_readings_for_the_next_physical_pass() {
    use craft_behavior::{PointerEvent, PointerSample};
    use craft_ui::runtime::pen::PenSource;
    use craft_ui::runtime::pointer::with_pass_pointer;
    use craft_ui::runtime::windows::InjectedPointer;
    use craft_ui::testing::{Frames, install_spec};

    let source = PenSource::default();
    let mut frames = Frames::uninstalled();
    craft_ui::install(&frames.ctx, install_spec().pen(source.clone())).unwrap();
    let show_menu = |ui: &mut egui::Ui| {
        Modal { common: Common::new(), props: menu_layer() }.id_salt("pen-menu").show(ui, |_, _| {});
    };
    frames.idle(3, show_menu);
    let outside = Pos2::new(300.0, 200.0);
    let injected = Pos2::new(240.0, 180.0);
    WindowHost::of(&frames.ctx).inject_pointer(ViewportId::ROOT, InjectedPointer::move_to(injected, Mods::NONE, None));
    // H0 defers the injected move behind this press in the menu family. On
    // the next pass it precedes the new physical press that the menu absorbs.
    let opener =
        Event::PointerButton { pos: Pos2::new(25.0, 25.0), button: egui::PointerButton::Secondary, pressed: true, modifiers: egui::Modifiers::NONE };
    frames.frame(vec![opener], show_menu);
    source.set(Some(PointerSample::new(0.7)));
    source.set(None);
    let mut mixed = false;
    frames.frame(vec![press(outside)], |ui| {
        if WindowHost::of(ui.ctx()).injected_pass() {
            ui.ctx().input(|input| {
                assert!(input.raw.events.iter().any(|event| matches!(event, Event::PointerMoved(pos) if *pos == injected)));
                assert!(!input.raw.events.iter().any(|event| matches!(event, Event::PointerButton { pos, pressed: true, .. } if *pos == outside)));
            });
            with_pass_pointer(ui.ctx(), |pass| {
                assert!(pass.events.iter().any(|event| matches!(event, PointerEvent::Moved { .. })));
            });
            mixed = true;
        }
    });
    assert!(mixed, "the mixed pass absorbed the press and delivered the injected move");

    let mut pressure = None;
    frames.frame(vec![moved(outside)], |ui| {
        with_pass_pointer(ui.ctx(), |pass| {
            pressure = pass.frame.as_ref().and_then(|frame| frame.sample).map(|sample| sample.pressure);
        });
    });
    assert_eq!(pressure, Some(0.7), "only the next delivered physical input consumes the pen batch");
}

/// A real contract part publishes its caption rect to the native hit sink without an OS window.
#[derive(craft_ui::contract::Component)]
struct CaptionOriginProbe<'a> {
    #[common]
    common: Common,
    clicks: &'a Cell<usize>,
}

const CAPTION_ORIGIN_PART: craft_behavior::PartKey = craft_behavior::PartKey::new("origin-caption");

impl Component for CaptionOriginProbe<'_> {
    const ROLE: Role = Role::None;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: CaptionOriginProbeStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::new(80.0, 40.0))
    }
    fn sense(&self) -> Sense {
        Sense::empty()
    }
    fn parts(&mut self, rect: Rect, cx: &mut craft_ui::contract::PartsCx<'_, Self>) {
        cx.part(CAPTION_ORIGIN_PART, rect)
            .sense(Sense::CLICK)
            .exclusive(craft_ui::runtime::windows::WindowHit::Caption(craft_window::Button::Maximize));
    }
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        use craft_ui::contract::Pointer as _;
        if matches!(cx.part(CAPTION_ORIGIN_PART).press.phase, craft_behavior::PressPhase::Release { click: true, .. }) {
            self.clicks.set(self.clicks.get() + 1);
        }
    }
    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

fn caption_origin_probe(ui: &mut egui::Ui, clicks: &Cell<usize>) {
    CaptionOriginProbe { common: Common::new(), clicks }.show_at(ui, Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(80.0, 40.0)));
}

fn caption_origin_fixture() -> (Frames, craft_ui::runtime::pen::PenSource, craft_ui::runtime::windows::HitSink) {
    let source = craft_ui::runtime::pen::PenSource::default();
    let frames = Frames::uninstalled();
    let os = Os::Windows;
    let shell = ShellInfo::default().os(os).caps(Caps::native(os)).window(WindowInfo::new(WindowKind::Main).chrome(WindowChrome::Integrated));
    craft_ui::install(&frames.ctx, InstallSpec::new(shell, Arc::new(NoWindows)).pen(source.clone())).unwrap();
    let sink = WindowHost::of(&frames.ctx).install_hit_sink(ViewportId::ROOT);
    (frames, source, sink)
}

#[trial]
fn caption_cancel_ends_the_press_without_consuming_a_physical_origin() {
    use craft_behavior::PointerKind;
    use craft_ui::runtime::pointer::with_pass_pointer;
    use craft_window::native::{CaptionEvent, Hits};
    for lifted_contact in [false, true] {
        let (mut frames, source, sink) = caption_origin_fixture();
        let clicks = Cell::new(0);
        frames.idle(2, |ui| caption_origin_probe(ui, &clicks));
        assert!(matches!(sink.answer(Pos2::new(60.0, 40.0)), Some(craft_ui::runtime::windows::WindowHit::Caption(_))));
        for event in [CaptionEvent::Hover(craft_window::Button::Maximize), CaptionEvent::Press(craft_window::Button::Maximize)] {
            source.set_with_verified_kind(None, Some(PointerKind::Mouse));
            sink.caption(event);
            frames.frame(vec![], |ui| {
                caption_origin_probe(ui, &clicks);
                with_pass_pointer(ui.ctx(), |pass| assert_eq!(pass.frame.as_ref().unwrap().verified_kind, Some(PointerKind::Mouse)));
            });
        }
        // A queued pen reading followed by Mouse is genuinely mixed origin. Cleanup
        // must preserve that uncertainty, while the origin-only case stays known Mouse.
        if lifted_contact {
            source.set(Some(craft_behavior::PointerSample::new(0.7)));
        }
        source.set_with_verified_kind(None, Some(PointerKind::Mouse));
        sink.caption(CaptionEvent::Cancel);
        frames.frame(vec![], |ui| {
            caption_origin_probe(ui, &clicks);
            assert!(!ui.ctx().input(|input| input.pointer.any_down()));
            with_pass_pointer(ui.ctx(), |pass| {
                let frame = pass.frame.as_ref().unwrap();
                assert_eq!(frame.verified_kind, None, "Cancel is not physical origin delivery");
                assert_eq!(frame.sample.map(|sample| sample.pressure), lifted_contact.then_some(0.7));
            });
        });
        frames.frame(vec![moved(Pos2::new(130.0, 80.0))], |ui| {
            caption_origin_probe(ui, &clicks);
            with_pass_pointer(ui.ctx(), |pass| {
                let frame = pass.frame.as_ref().unwrap();
                assert_eq!(frame.verified_kind, (!lifted_contact).then_some(PointerKind::Mouse), "Cancel leaves the real origin queued");
                assert_eq!(frame.kind, PointerKind::Mouse);
                assert_eq!(frame.sample, None, "Cancel retired the lifted numeric contact");
            });
        });
        source.set_with_verified_kind(None, Some(PointerKind::Mouse));
        frames.frame(vec![moved(Pos2::new(140.0, 80.0))], |ui| {
            caption_origin_probe(ui, &clicks);
            with_pass_pointer(ui.ctx(), |pass| {
                let frame = pass.frame.as_ref().unwrap();
                assert_eq!(frame.verified_kind, Some(PointerKind::Mouse));
                assert_eq!(frame.kind, PointerKind::Mouse);
                assert_eq!(frame.sample, None);
            });
        });
        frames.idle(2, |ui| caption_origin_probe(ui, &clicks));
        assert_eq!(clicks.get(), 0, "Cancel cleanup never activates the caption");
    }
}

#[trial]
fn client_leave_rewritten_to_a_caption_move_consumes_only_its_real_origin() {
    use craft_behavior::PointerKind;
    use craft_ui::runtime::pointer::with_pass_pointer;
    use craft_window::native::{CaptionEvent, Hits};
    for hover in [false, true] {
        let (mut frames, source, sink) = caption_origin_fixture();
        let clicks = Cell::new(0);
        frames.idle(2, |ui| caption_origin_probe(ui, &clicks));
        if hover {
            sink.caption(CaptionEvent::Hover(craft_window::Button::Maximize));
            frames.frame(vec![], |ui| caption_origin_probe(ui, &clicks));
        }
        source.set_with_verified_kind(None, Some(PointerKind::Mouse));
        frames.frame(vec![Event::PointerGone], |ui| {
            caption_origin_probe(ui, &clicks);
            with_pass_pointer(ui.ctx(), |pass| assert_eq!(pass.frame.as_ref().unwrap().verified_kind, hover.then_some(PointerKind::Mouse)));
        });
        frames.frame(vec![moved(Pos2::new(130.0, 80.0))], |ui| {
            caption_origin_probe(ui, &clicks);
            with_pass_pointer(ui.ctx(), |pass| assert_eq!(pass.frame.as_ref().unwrap().verified_kind, (!hover).then_some(PointerKind::Mouse)));
        });
    }
}

/// A later resize supersedes the size a content-sized mount sent. Position-only corrections and lagging child
/// reports must keep that last command visible to placement readers.
#[trial]
fn a_position_only_merge_keeps_the_latest_native_resize() {
    use craft_ui::runtime::windows::WindowAction;
    for os in [Os::Linux, Os::Mac] {
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())));
        let at = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(400.0, 300.0));
        let report = |at| ViewportInfo { inner_rect: Some(at), outer_rect: Some(at), native_pixels_per_point: Some(1.0), ..ViewportInfo::default() };
        windows.child_info(report(at));
        let viewport = Cell::new(None);
        let pending_checked = Cell::new(false);
        let frame = |content: Vec2, resize: bool| {
            windows.frame(vec![], vec![], |ui| {
                let root_frame = WindowHost::of(ui.ctx()).root_frame();
                let overlay = Overlay::floating().placed(Rect::from_min_size(at.min, content));
                let props = ContainerProps::new().mount(Mount::viewport_with(overlay, WindowSpec::tool()));
                Palette { common: Common::new(), props }.label("tool").id_salt("tool").show(ui, |ui, _| {
                    ui.allocate_exact_size(content, egui::Sense::hover());
                    let host = WindowHost::of(ui.ctx());
                    if host.current() != ViewportId::ROOT && !ui.is_sizing_pass() {
                        assert_eq!(host.root_frame(), root_frame, "the child shares the root frame number");
                        viewport.set(Some(host.current()));
                        if resize {
                            let place = host.placement(host.current(), None).expect("the pending placement");
                            assert_eq!(place.normal.size, [content.x, content.y], "a lagging child report keeps the pending mount size");
                            pending_checked.set(true);
                        }
                    }
                });
                if resize {
                    let host = WindowHost::of(ui.ctx());
                    let viewport = viewport.get().expect("the palette opened");
                    let original = host.observed_placement(viewport, None).expect("the observed geometry");
                    assert_eq!(original.normal.size, [410.0, 310.0], "the OS report is available beside the pending mount size");
                    assert_eq!(host.keep_merged(viewport, Some(at.min + Vec2::splat(10.0)), None), None);
                    assert_eq!(
                        host.observed_placement(viewport, None).expect("the observed geometry").normal.size,
                        original.normal.size,
                        "a position correction leaves the observed size available"
                    );
                    let size = Vec2::new(320.0, 240.0);
                    let position = host.placement(viewport, None).expect("the position before resizing").position();
                    assert!(host.act(viewport, WindowAction::SetInnerSize(size)));
                    assert_eq!(
                        host.placement(viewport, None).expect("the position after resizing").position(),
                        position,
                        "{os:?}: resizing keeps the pending position rather than the lagging report"
                    );
                    assert_eq!(host.keep_merged_with_status(viewport, Some(at.min + Vec2::splat(20.0)), None), (true, None));
                    assert_eq!(
                        host.placement(viewport, None).expect("the placement").normal.size,
                        [size.x, size.y],
                        "{os:?}: the later resize survives the position correction"
                    );
                }
            })
        };
        frame(Vec2::new(200.0, 100.0), false);
        frame(Vec2::new(200.0, 100.0), false);
        windows.child_info(report(Rect::from_min_size(at.min + Vec2::splat(10.0), at.size() + Vec2::splat(10.0))));
        frame(Vec2::new(250.0, 120.0), true);
        assert!(pending_checked.get(), "the actual child pass checked the pending placement");
    }
}

#[trial]
fn a_macos_resize_keeps_an_explicit_outer_position_from_an_earlier_frame() {
    use craft_ui::contract::overlay::OverlayFit;
    use craft_ui::runtime::windows::WindowAction;

    let os = Os::Mac;
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())));
    let at = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(400.0, 300.0));
    let frame = |inner: Rect, outer, action: Option<WindowAction>| {
        windows.child_info(ViewportInfo {
            inner_rect: Some(inner),
            outer_rect: outer,
            native_pixels_per_point: Some(1.0),
            ..ViewportInfo::default()
        });
        windows.frame(vec![], vec![], |ui| {
            let overlay = Overlay::floating().fit(OverlayFit::Resizable);
            let props = ContainerProps::new().mount(Mount::viewport_with(overlay, WindowSpec::tool()));
            Palette { common: Common::new(), props }.label("tool").id_salt("tool").show(ui, |ui, _| {
                let host = WindowHost::of(ui.ctx());
                if let Some(action) = action.clone()
                    && host.current() != ViewportId::ROOT
                    && !ui.is_sizing_pass()
                {
                    assert!(host.act(host.current(), action));
                }
            });
        })
    };
    let opened = frame(at, None, None);
    let viewport = builder_titled(&opened, "tool").0;
    let geometry = |out: Out| {
        out.commands
            .into_iter()
            .filter_map(|(id, cmd)| {
                (id == viewport && matches!(cmd, ViewportCommand::InnerSize(_) | ViewportCommand::OuterPosition(_))).then_some(cmd)
            })
            .collect::<Vec<_>>()
    };
    let size = at.size() + Vec2::new(0.0, 75.0);
    let resize = || Some(WindowAction::SetInnerSize(size));
    assert_eq!(geometry(frame(at, None, resize())), [ViewportCommand::InnerSize(size)]);
    let commanded = at.min + Vec2::splat(45.0);
    assert_eq!(geometry(frame(at, None, Some(WindowAction::SetOuterPosition(commanded)))), [ViewportCommand::OuterPosition(commanded)]);

    for inner in [at, at.translate(Vec2::new(10.0, 25.0))] {
        assert_eq!(
            geometry(frame(inner, None, resize())),
            [ViewportCommand::InnerSize(size), ViewportCommand::OuterPosition(commanded)],
            "inner origins leave the explicit corner alone"
        );
    }
    let reported = at.translate(Vec2::splat(95.0));
    assert_eq!(
        geometry(frame(reported, Some(reported), resize())),
        [ViewportCommand::InnerSize(size), ViewportCommand::OuterPosition(reported.min)],
        "an outer report can replace the corner"
    );
    assert_eq!(geometry(frame(reported, None, resize())), [ViewportCommand::InnerSize(size)], "the superseded command stays retired");
}

#[trial]
fn a_macos_resize_uses_the_outer_report_that_constrained_a_move_in_its_frame() {
    use craft_ui::contract::overlay::OverlayFit;
    use craft_ui::runtime::windows::WindowAction;

    let os = Os::Mac;
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())));
    let at = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(400.0, 300.0));
    let report =
        |rect| ViewportInfo { inner_rect: Some(rect), outer_rect: Some(rect), native_pixels_per_point: Some(1.0), ..ViewportInfo::default() };
    let show = |ui: &mut egui::Ui| {
        let overlay = Overlay::floating().fit(OverlayFit::Resizable);
        let props = ContainerProps::new().mount(Mount::viewport_with(overlay, WindowSpec::tool()));
        Palette { common: Common::new(), props }.label("Tool").id_salt("tool").show(ui, |_, _| {});
    };
    windows.child_info(report(at));
    let opened = windows.frame(vec![], vec![], show);
    let viewport = builder_titled(&opened, "Tool").0;
    let requested = at.min + Vec2::splat(80.0);
    let constrained = at.translate(Vec2::new(30.0, 50.0));
    windows.child_info(report(constrained));
    windows.frame(vec![], vec![], |ui| {
        let host = WindowHost::of(ui.ctx());
        assert!(host.act(viewport, WindowAction::SetOuterPosition(requested)));
        show(ui);
        assert_eq!(host.placement(viewport, None).and_then(|place| place.position()), Some(requested.into()), "the queue wins in its own frame");
        assert_eq!(host.observed_placement(viewport, None).and_then(|place| place.position()), Some(constrained.min.into()));
    });
    // The test host applies moves verbatim. The OS in this case continues to report the constrained corner.
    windows.child_info(report(constrained));
    let size = at.size() + Vec2::new(0.0, 75.0);
    let out = windows.frame(vec![], vec![], |ui| {
        show(ui);
        let host = WindowHost::of(ui.ctx());
        assert!(host.act(viewport, WindowAction::SetInnerSize(size)));
    });
    let geometry: Vec<_> = out
        .commands
        .into_iter()
        .filter_map(|(id, cmd)| (id == viewport && matches!(cmd, ViewportCommand::InnerSize(_) | ViewportCommand::OuterPosition(_))).then_some(cmd))
        .collect();
    assert_eq!(
        geometry,
        [ViewportCommand::InnerSize(size), ViewportCommand::OuterPosition(constrained.min)],
        "a later resize keeps the corner the OS reported"
    );
}

#[trial]
fn a_macos_resize_keeps_a_move_when_the_first_outer_report_is_stale() {
    resize_after_first_stale_outer_report(Vec2::ZERO);
}

#[trial]
fn a_macos_resize_keeps_a_move_when_the_first_outer_report_adds_decoration() {
    resize_after_first_stale_outer_report(Vec2::new(8.0, 32.0));
}

fn resize_after_first_stale_outer_report(decoration: Vec2) {
    use craft_ui::contract::overlay::OverlayFit;
    use craft_ui::runtime::windows::WindowAction;

    let os = Os::Mac;
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())));
    let at = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(400.0, 300.0));
    let report = |outer_rect| ViewportInfo { inner_rect: Some(at), outer_rect, native_pixels_per_point: Some(1.0), ..ViewportInfo::default() };
    let show = |ui: &mut egui::Ui| {
        let overlay = Overlay::floating().fit(OverlayFit::Resizable);
        let props = ContainerProps::new().mount(Mount::viewport_with(overlay, WindowSpec::tool()));
        Palette { common: Common::new(), props }.label("Tool").id_salt("tool").show(ui, |_, _| {});
    };
    windows.child_info(report(None));
    let opened = windows.frame(vec![], vec![], show);
    let viewport = builder_titled(&opened, "Tool").0;
    let requested = at.min + Vec2::splat(80.0);
    let outer = Rect::from_min_max(at.min - decoration, at.max);
    windows.child_info(report(Some(outer)));
    windows.frame(vec![], vec![], |ui| {
        assert!(WindowHost::of(ui.ctx()).act(viewport, WindowAction::SetOuterPosition(requested)));
        show(ui);
    });

    // The child adds an outer rect before the first move reaches the OS, and its report still lags the resize.
    windows.child_info(report(Some(outer)));
    let size = at.size() + Vec2::new(0.0, 75.0);
    let out = windows.frame(vec![], vec![], |ui| {
        show(ui);
        assert!(WindowHost::of(ui.ctx()).act(viewport, WindowAction::SetInnerSize(size)));
    });
    let geometry: Vec<_> = out
        .commands
        .into_iter()
        .filter_map(|(id, cmd)| (id == viewport && matches!(cmd, ViewportCommand::InnerSize(_) | ViewportCommand::OuterPosition(_))).then_some(cmd))
        .collect();
    assert_eq!(geometry, [ViewportCommand::InnerSize(size), ViewportCommand::OuterPosition(requested)]);
}

/// A host can mount a viewport without accepting geometry commands.
#[trial]
fn a_merge_reports_rejected_geometry_and_accepts_an_already_placed_window() {
    let shell = ShellInfo::default().os(Os::Linux).caps(Caps::VIEWPORTS);
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
    let at = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(400.0, 300.0));
    windows.child_info(ViewportInfo { inner_rect: Some(at), outer_rect: Some(at), native_pixels_per_point: Some(1.0), ..ViewportInfo::default() });
    let viewport = Cell::new(None);
    let frame = |check| {
        windows.frame(vec![], vec![], |ui| {
            let overlay = Overlay::floating().placed(at);
            let props = ContainerProps::new().mount(Mount::viewport_with(overlay, WindowSpec::tool()));
            Palette { common: Common::new(), props }.label("tool").id_salt("tool").show(ui, |ui, _| {
                let host = WindowHost::of(ui.ctx());
                if host.current() != ViewportId::ROOT && !ui.is_sizing_pass() {
                    viewport.set(Some(host.current()));
                }
            });
            if check {
                let host = WindowHost::of(ui.ctx());
                let viewport = viewport.get().expect("the host opened the viewport");
                assert_eq!(host.keep_merged_with_status(viewport, Some(at.min), Some(at.size())), (true, Some(at.size())));
                let moved = at.min + Vec2::splat(20.0);
                let grown = at.size() + Vec2::splat(20.0);
                assert_eq!(host.keep_merged_with_status(viewport, Some(moved), None), (false, None));
                assert_eq!(host.keep_merged_with_status(viewport, None, Some(grown)), (false, Some(grown)));
                let legacy_size: Option<Vec2> = host.keep_merged(viewport, None, Some(grown));
                assert_eq!(legacy_size, Some(grown), "the size-only API reports the size even when a command is rejected");
                assert_eq!(host.keep_merged_with_status(viewport, Some(moved), Some(grown)), (false, Some(grown)));
                assert_eq!(host.keep_merged_with_status(viewport, Some(at.min), Some(at.size())), (true, Some(at.size())));
            }
        })
    };
    frame(false);
    let out = frame(true);
    assert!(!out.commands.iter().any(|(_, command)| matches!(command, ViewportCommand::OuterPosition(_) | ViewportCommand::InnerSize(_))));
}

/// A backend without desktop positions can still accept a size in the same request as an unsupported move.
#[trial]
fn a_positionless_merge_rejects_the_move_and_applies_the_size() {
    let shell = ShellInfo::default().os(Os::Linux).backend(Backend::Wayland).caps(Caps::native(Os::Linux));
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
    let at = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0));
    windows.child_info(ViewportInfo { inner_rect: Some(at), native_pixels_per_point: Some(1.0), ..ViewportInfo::default() });
    let show = |ui: &mut egui::Ui| {
        let overlay = Overlay::floating().placed(at);
        let props = ContainerProps::new().mount(Mount::viewport_with(overlay, WindowSpec::tool()));
        Palette { common: Common::new(), props }.label("Positionless").id_salt("positionless").show(ui, |_, _| {});
    };
    let opened = windows.frame(vec![], vec![], show);
    let viewport = builder_titled(&opened, "Positionless").0;
    let grown = at.size() + Vec2::splat(20.0);
    let out = windows.frame(vec![], vec![], |ui| {
        show(ui);
        let host = WindowHost::of(ui.ctx());
        assert_eq!(host.keep_merged_with_status(viewport, None, Some(at.size())), (true, Some(at.size())));
        assert_eq!(host.keep_merged_with_status(viewport, Some(at.min), None), (false, None), "the content origin is not a desktop position");
        let moved = at.min + Vec2::splat(20.0);
        assert_eq!(host.keep_merged_with_status(viewport, Some(moved), Some(grown)), (false, Some(grown)));
        assert_eq!(host.keep_merged_with_status(viewport, None, Some(grown)), (true, Some(grown)));
    });
    let geometry: Vec<_> = out
        .commands
        .into_iter()
        .filter(|(id, command)| *id == viewport && matches!(command, ViewportCommand::OuterPosition(_) | ViewportCommand::InnerSize(_)))
        .collect();
    assert_eq!(geometry, vec![(viewport, ViewportCommand::InnerSize(grown))]);
}

/// Commands stay pending across root passes. After their frame ends, a report may update one geometry axis while
/// another still reports the value from before the command.
#[trial]
fn native_geometry_survives_root_passes_and_reports_only_update_changed_axes() {
    use craft_ui::runtime::windows::WindowAction;
    for os in [Os::Linux, Os::Mac] {
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())));
        let at = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(400.0, 300.0));
        let report =
            |rect| ViewportInfo { inner_rect: Some(rect), outer_rect: Some(rect), native_pixels_per_point: Some(1.0), ..ViewportInfo::default() };
        let show = |ui: &mut egui::Ui, size| {
            let overlay = Overlay::floating().placed(Rect::from_min_size(at.min, size));
            let props = ContainerProps::new().mount(Mount::viewport_with(overlay, WindowSpec::tool()));
            Palette { common: Common::new(), props }.label("Pending").id_salt("Pending").show(ui, |_, _| {});
        };
        windows.child_info(report(at));
        let opened = windows.frame(vec![], vec![], |ui| show(ui, at.size()));
        let viewport = builder_titled(&opened, "Pending").0;
        windows.frame(vec![], vec![], |ui| show(ui, at.size()));
        let pending = Vec2::new(320.0, 240.0);
        let desired = Cell::new(at.size());
        let passes = Cell::new(0);
        let stale = Rect::from_min_size(at.min + Vec2::splat(10.0), at.size() + Vec2::splat(10.0));
        windows.frame(vec![], vec![], |ui| {
            passes.set(passes.get() + 1);
            show(ui, desired.get());
            let host = WindowHost::of(ui.ctx());
            if passes.get() == 1 {
                assert!(host.act(viewport, WindowAction::SetInnerSize(pending)));
                desired.set(pending);
                windows.child_info(report(stale));
                ui.ctx().request_discard("read another child report before the commands leave this root frame");
            } else {
                assert_eq!(
                    host.placement(viewport, None).expect("the pending resize").normal.size,
                    [pending.x, pending.y],
                    "{os:?}: another root pass preserves the command"
                );
            }
        });
        assert!(passes.get() > 1, "a later root pass checked the pending command");
        let width = stale.width() + 20.0;
        let next = Rect::from_min_size(at.min + Vec2::splat(20.0), Vec2::new(width, stale.height()));
        windows.child_info(report(next));
        windows.frame(vec![], vec![], |ui| {
            show(ui, desired.get());
            let place = WindowHost::of(ui.ctx()).placement(viewport, None).expect("the partially acknowledged resize");
            assert_eq!(
                place.normal.size,
                [width, pending.y],
                "{os:?}: the changed width wins, and the unchanged report does not erase the pending height"
            );
        });
        desired.set(Vec2::new(width, pending.y));
        let height = pending.y + 20.0;
        windows.child_info(report(Rect::from_min_size(next.min, Vec2::new(width, height))));
        windows.frame(vec![], vec![], |ui| {
            show(ui, desired.get());
            let place = WindowHost::of(ui.ctx()).placement(viewport, None).expect("the updated height");
            assert_eq!(place.normal.size, [width, height], "{os:?}: a later height report replaces the pending height");
        });
    }
}
