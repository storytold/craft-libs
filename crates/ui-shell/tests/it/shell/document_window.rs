//! Zoom-to-window sizing of a document window: the canvas size a zoom asks for (`zoom::wrapped_canvas`), the window
//! size between its minimum and the screen (`placement::capped`), and the window taking it when its body files the
//! request (`DocumentWindow::wrap_in`).

use craft_behavior::canvas::CanvasView;
use craft_behavior::canvas::zoom::wrapped_canvas;
use craft_behavior::kurbo::{Point, Size};
use craft_behavior::placement::capped;
use craft_behavior::{Monitor, MonitorKey};
use craft_host::target::{Backend, Caps, Os, ShellInfo};
use craft_ui::contract::MAX_EXTENT;
use craft_ui::contract::{Props as _, Role, ShowContainer as _, SizeLimits};
use craft_ui::runtime::InstallSpec;
use craft_ui::runtime::env::{RootEnv, Scale};
use craft_ui::runtime::windows::WindowHost;
use craft_ui::shell::{DocumentWindow, ViewportWindow, Wrapped};
use craft_ui::testing::trial;
use craft_ui::testing::windows::FakeSystem;
use craft_ui_test_kit::windows::{Out, Windows};
use egui::{Pos2, Rect, Vec2, ViewportCommand, ViewportId, ViewportInfo, pos2, vec2};
use std::sync::Arc;

/// A window that follows another one cascades at the scale of that window, also under a palette of another scale that
/// stays on top of it.
#[trial]
fn a_cascaded_window_takes_the_scale_of_the_window_it_follows() {
    let system = FakeSystem::new();
    system.set_monitors(vec![
        Monitor::new(MonitorKey::new("DP-1", [1920, 1080]), [0, 0], [1920, 1080], 1.0),
        Monitor::new(MonitorKey::new("DP-2", [3840, 2160]), [1920, 0], [3840, 2160], 2.0),
    ]);
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Linux).caps(Caps::native(Os::Linux)), Arc::new(system)));
    let content = Rect::from_min_size(pos2(1300.0, 130.0), vec2(600.0, 400.0));
    let document = normal(content);
    let outer = document.outer_rect.expect("the document has a frame");
    windows.root_info(document);
    // Most of the palette is on the second display. In pixels, twice its points, it reaches over the middle of the
    // document, and so do its points as numbers, by which `cascaded` looks up a place that comes without a scale.
    let palette = Rect::from_min_max(pos2(780.0, 130.0), pos2(1640.0, 360.0));
    windows.child_info(ViewportInfo { native_pixels_per_point: Some(2.0), ..normal(palette) });
    // The place of the window as its outer rect, and as `DocumentWindowOutput::placed` reports it.
    for previous in [outer, Rect::from_min_size(outer.min, vec2(600.0, 400.0))] {
        let mut cascaded = None;
        for _ in 0..4 {
            windows.frame(vec![], vec![], |ui| {
                let _ = ViewportWindow::new("Tools").show(ui, |_, _| {});
                let host = WindowHost::of(ui.ctx());
                let scales = |under: Vec<ViewportId>| -> Vec<_> {
                    under.into_iter().map(|viewport| host.facts(viewport).and_then(|facts| facts.scale)).collect()
                };
                let middle = previous.center();
                let on_desktop = scales(host.viewports_under(ViewportId::ROOT, middle - content.min.to_vec2()));
                let by_number = scales(host.viewports_at(middle));
                cascaded = Some((on_desktop, by_number, DocumentWindow::cascaded(ui, previous, outer.size(), 24.0)));
            });
        }
        let (on_desktop, by_number, rect) = cascaded.expect("the frame ran");
        assert_eq!(on_desktop, [Some(2.0), Some(1.0)], "the palette lies over the document on the desktop");
        assert_eq!(by_number, [Some(2.0), Some(1.0)], "the lookup without a scale finds the palette first");
        assert_eq!(rect, Rect::from_min_size(pos2(0.0, outer.min.y + 24.0), outer.size()), "the window starts again at the monitor's edge");
    }
}

/// A window that follows one whose scale the platform does not tell steps on without a monitor's bounds, whether that
/// window is the topmost one under the place or the one at its corner. Regression: the next window's scale counted.
#[trial]
fn a_cascaded_window_takes_no_other_windows_scale_for_an_unknown_one() {
    // A window without a scale of its own has its monitor's, so one that starts above the monitor has none.
    let unknown = |inner: Rect| ViewportInfo { native_pixels_per_point: None, ..normal(inner) };
    let on_monitor = Rect::from_min_size(pos2(1300.0, 130.0), vec2(600.0, 400.0));
    let above = unknown(Rect::from_min_max(pos2(1300.0, -60.0), on_monitor.max));
    let place = above.outer_rect.expect("the document has a frame");
    let small = normal(Rect::from_center_size(place.center(), vec2(200.0, 200.0)));
    let beside = on_monitor.translate(vec2(20.0, 20.0));
    let tall = unknown(Rect::from_min_max(pos2(1500.0, -60.0), pos2(1800.0, 500.0)));
    let cases = [("topmost", normal(on_monitor), tall, beside, [None, Some(1.0)]), ("followed", above, small, place, [Some(1.0), None])];
    for (case, document, palette, previous, expected) in cases {
        let system = FakeSystem::new();
        system.set_monitors(vec![Monitor::new(MonitorKey::new("DP-1", [1920, 1080]), [0, 0], [1920, 1080], 1.0)]);
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Linux).caps(Caps::native(Os::Linux)), Arc::new(system)));
        windows.root_info(document);
        windows.child_info(palette);
        let mut cascaded = None;
        for _ in 0..4 {
            windows.frame(vec![], vec![], |ui| {
                let _ = ViewportWindow::new("Tools").show(ui, |_, _| {});
                let host = WindowHost::of(ui.ctx());
                let scale = |viewport| host.facts(viewport).and_then(|facts| facts.scale);
                let scales: Vec<_> = host.viewports_at(previous.center()).into_iter().map(scale).collect();
                cascaded = Some((scales, DocumentWindow::cascaded(ui, previous, previous.size(), 24.0)));
            });
        }
        let (scales, rect) = cascaded.expect("the frame ran");
        assert_eq!(scales, expected, "{case}: the palette lies in front of the document");
        assert_eq!(rect, previous.translate(Vec2::splat(24.0)), "{case}: the window steps on past the monitor's edge");
    }
}

/// Two monitors of 1000 pixels side by side at scale 1.
fn side_by_side() -> Vec<Monitor> {
    vec![
        Monitor::new(MonitorKey::new("DP-1", [1000, 1000]), [0, 0], [1000, 1000], 1.0),
        Monitor::new(MonitorKey::new("DP-2", [1000, 1000]), [1000, 0], [1000, 1000], 1.0),
    ]
}

/// A window cascades on the monitor of the window it follows. At an interface zoom the desktop pixels of a place are its
/// points times the zoom and the scale. On macOS, where points are the desktop's, the monitor is the one that shows most
/// of the followed window in points, whatever scale that window reports.
#[trial]
fn a_cascaded_window_stays_on_the_monitor_of_the_followed_one_at_an_interface_zoom() {
    // In points, 1600 wide at scale 1, and 800 wide at scale 2 right of it.
    let mixed = vec![
        Monitor::new(MonitorKey::new("External", [1600, 1000]), [0, 0], [1600, 1000], 1.0),
        Monitor::new(MonitorKey::new("Built-in", [1600, 1200]), [3200, 0], [1600, 1200], 2.0),
    ];
    let cases = [
        // Pixels 1200 to 1400 across: the second monitor, points 500 to 1000 across and 0 to 500 down. A step down passes its foot.
        ("zoom 2", Os::Linux, side_by_side(), 2.0, Rect::from_min_size(pos2(600.0, 400.0), vec2(100.0, 80.0)), pos2(624.0, 0.0)),
        // Pixels 900 to 950 across: the first monitor, points 0 to 2000 on both axes, which has room for the step.
        ("zoom 0.5", Os::Linux, side_by_side(), 0.5, Rect::from_min_size(pos2(1800.0, 1700.0), vec2(100.0, 80.0)), pos2(1824.0, 1724.0)),
        // Points 1500 to 1900 across: most of it is on the second monitor, which starts at 1600.
        ("macOS", Os::Mac, mixed, 1.0, Rect::from_min_size(pos2(1500.0, 100.0), vec2(400.0, 200.0)), pos2(1600.0, 124.0)),
    ];
    for (case, os, monitors, zoom, previous, expected) in cases {
        let system = FakeSystem::new();
        system.set_monitors(monitors);
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(system)));
        windows.root_env(RootEnv::new().scale(Scale::new(zoom)));
        windows.root_info(normal(Rect::from_min_max(previous.min + vec2(0.0, TITLE), previous.max)));
        let mut cascaded = None;
        for _ in 0..4 {
            windows.frame(vec![], vec![], |ui| cascaded = Some(DocumentWindow::cascaded(ui, previous, previous.size(), 24.0)));
        }
        let rect = cascaded.expect("the frame ran");
        assert!((rect.min - expected).length() <= TOLERANCE && near(rect.size(), previous.size()), "{case}: {rect:?} opens at {expected:?}");
    }
}

/// Zoom-to-window at an interface zoom caps the window at the work area of the monitor it is on, both in points of which
/// each is the zoom times the scale in desktop pixels. A size that fits the work area is kept and is not capped. The
/// whole window is in the work area after it, also where it would pass an edge about its center.
#[trial]
fn a_wrapped_document_window_is_capped_to_its_monitor_at_an_interface_zoom() {
    let (first, second) = (100.0, 2000.0);
    let cases = [
        // The zoom, the window's left edge in pixels, the canvas size asked for, and the inner size in points.
        (2.0, first, vec2(1400.0, 900.0), Wrapped::Capped, vec2(960.0, 520.0 - TITLE)),
        (2.0, first, vec2(800.0, 400.0), Wrapped::Fits, vec2(800.0, 430.0)),
        (2.0, second, vec2(1400.0, 900.0), Wrapped::Capped, vec2(500.0, 300.0 - TITLE)),
        (0.5, first, vec2(3000.0, 1800.0), Wrapped::Fits, vec2(3000.0, 1830.0)),
        (0.5, first, vec2(5000.0, 3000.0), Wrapped::Capped, vec2(3840.0, 2080.0 - TITLE)),
        (1.5, first, vec2(333.3, 400.0), Wrapped::Fits, vec2(333.3, 430.0)),
    ];
    for (zoom, left, wanted, wrapped, size) in cases {
        let case = format!("zoom {zoom}, {wanted:?} at {left} pixels");
        let system = FakeSystem::new();
        system.set_monitors(vec![
            Monitor::new(MonitorKey::new("DP-1", [1920, 1080]), [0, 0], [1920, 1080], 1.0).with_work_px([0, 0], [1920, 1040]),
            Monitor::new(MonitorKey::new("DP-2", [1000, 640]), [1920, 0], [1000, 640], 1.0).with_work_px([1920, 0], [1000, 600]),
        ]);
        let windows = Windows::with(InstallSpec::new(ShellInfo::default(), Arc::new(system)));
        windows.root_env(RootEnv::new().scale(Scale::new(zoom)));
        let inner = Rect::from_min_size(pos2(left / zoom, 100.0), vec2(300.0, 200.0));
        let canvas = Rect::from_min_size(pos2(0.0, 30.0), vec2(300.0, 170.0));
        for _ in 0..3 {
            wrap_frame(&windows, normal(inner), None);
        }
        let pass = wrap_frame(&windows, normal(inner), Some((canvas, wanted)));
        assert_eq!(pass.wrapped, Some(wrapped), "{case}");
        let sent = pass.size.unwrap_or_else(|| panic!("{case}: the window gets a size"));
        assert!((sent - size).length() <= 0.1, "{case}: the window is {size:?}: {sent:?}");
        let work = if left == first {
            Rect::from_min_max(Pos2::ZERO, pos2(1920.0, 1040.0))
        } else {
            Rect::from_min_max(pos2(1920.0, 0.0), pos2(2920.0, 600.0))
        };
        let outer = Rect::from_min_size(pass.pos.unwrap_or_else(|| panic!("{case}: the window gets a place")), sent + vec2(0.0, TITLE));
        let room = Rect::from_min_max(work.min / zoom, work.max / zoom).expand(0.1);
        assert!(room.contains_rect(outer), "{case}: the window {outer:?} is in the work area {room:?}");
    }
}

/// Outside macOS a window's points are its pixels over its own scale, also on a monitor of another scale: the size of a
/// window that lies across two monitors is capped in those points, like its place.
#[trial]
fn a_wrapped_document_window_across_two_scales_stays_on_its_monitor() {
    let system = FakeSystem::new();
    system.set_monitors(side_by_side());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows)), Arc::new(system)));
    windows.root_env(RootEnv::new().scale(Scale::new(0.5)));
    // At scale 2 and zoom 0.5 a point is a pixel: pixels 900 to 2100, most of them on the second monitor.
    let inner = Rect::from_min_size(pos2(900.0, 100.0), vec2(1200.0, 400.0));
    let info = || ViewportInfo { native_pixels_per_point: Some(2.0), ..normal(inner) };
    let canvas = Rect::from_min_size(pos2(0.0, 30.0), vec2(1200.0, 370.0));
    for _ in 0..3 {
        wrap_frame(&windows, info(), None);
    }
    let pass = wrap_frame(&windows, info(), Some((canvas, vec2(4000.0, 3000.0))));
    assert_eq!(pass.wrapped, Some(Wrapped::Capped));
    let (at, size) = pass.pos.zip(pass.size).expect("the window gets a place and a size");
    let outer = Rect::from_min_size(at, size + vec2(0.0, TITLE));
    let second = Rect::from_min_max(pos2(1000.0, 0.0), pos2(2000.0, 1000.0));
    assert!(second.expand(0.1).contains_rect(outer), "the window {outer:?} is on the second monitor {second:?}");
    assert!((outer.width() - second.width()).abs() <= 0.1, "it is as wide as that monitor: {outer:?}");
}

/// The window's own minimum, as an app sets it through the fallback layer.
const MIN: Vec2 = Vec2::new(240.0, 160.0);

/// The window's decoration above its inner rect: the OS title bar.
const TITLE: f32 = 30.0;

/// The slack of a size comparison after f32 maths, in points.
const TOLERANCE: f32 = 0.01;

fn near(a: Vec2, b: Vec2) -> bool {
    (a - b).length() < TOLERANCE
}

/// The facts of a normal window whose inner rect is `inner`, under a title bar, at scale 1.
fn normal(inner: Rect) -> ViewportInfo {
    ViewportInfo {
        inner_rect: Some(inner),
        outer_rect: Some(Rect::from_min_max(inner.min - vec2(0.0, TITLE), inner.max)),
        native_pixels_per_point: Some(1.0),
        ..ViewportInfo::default()
    }
}

/// What one frame of the document window did: what it reported, and the last inner size and outer position it sent
/// its OS window.
struct Pass {
    wrapped: Option<Wrapped>,
    size: Option<Vec2>,
    pos: Option<Pos2>,
}

/// One frame of the document window with the window facts `info`, its body calling `wrap_in` with `ask` when set.
fn wrap_frame(windows: &Windows, info: ViewportInfo, ask: Option<(Rect, Vec2)>) -> Pass {
    windows.child_info(info);
    let mut wrapped = None;
    let out = windows.frame(vec![], vec![], |ui| {
        let shown = DocumentWindow::new("Landscape.psd").id_salt("landscape").overlay(|overlay| overlay.size_limits(SizeLimits::at_least(MIN))).show(
            ui,
            |_, body| {
                if let Some((canvas, wanted)) = ask {
                    DocumentWindow::wrap_in(body, canvas, wanted);
                }
            },
        );
        wrapped = shown.output.wrapped;
    });
    let sent = || out.commands.iter().rev().filter(|(id, _)| *id != ViewportId::ROOT).map(|(_, command)| command);
    let size = sent().find_map(|command| match command {
        ViewportCommand::InnerSize(size) => Some(*size),
        _ => None,
    });
    let pos = sent().find_map(|command| match command {
        ViewportCommand::OuterPosition(pos) => Some(*pos),
        _ => None,
    });
    Pass { wrapped, size, pos }
}

/// The production rules of zoom-to-window: the canvas size is the turned document's box plus the rulers and
/// scrollbars; the window size stays between its minimum and the monitor's work area less the frame, the cap winning;
/// the window takes it about its centre and reports `Fits` or `Capped`; a maximised or full-screen window, a window
/// that has not reported its facts, and the fallback layer without OS windows keep their size and report nothing.
#[trial]
fn a_wrapped_document_window_takes_the_document_between_its_minimum_and_the_screen() {
    // The canvas with rulers along the top and the start edge (20 points) and scrollbars along the far edges (15).
    let canvas = Rect::from_min_size(Pos2::ZERO, vec2(500.0, 400.0));
    let view_rect = Rect::from_min_max(pos2(20.0, 20.0), pos2(485.0, 385.0));
    let document = Size::new(300.0, 200.0);
    let turned_45 = 1000.0 * std::f32::consts::FRAC_1_SQRT_2 + 35.0;
    for (rotation, expected) in [(0.0, vec2(635.0, 435.0)), (90.0, vec2(435.0, 635.0)), (45.0, Vec2::splat(turned_45))] {
        let view = CanvasView::new(view_rect, Point::new(150.0, 100.0), 2.0).rotation(rotation);
        let wanted = wrapped_canvas(&view, document, canvas);
        assert!(near(wanted, expected), "{rotation}°: the turned document at zoom 2 plus the rulers and scrollbars, got {wanted:?}");
    }

    let screen = Monitor::new(MonitorKey::new("DP-1", [1920, 1080]), [0, 0], [1920, 1080], 1.0);
    let retina = Monitor::new(MonitorKey::new("Built-in", [2880, 1800]), [0, 0], [2880, 1800], 2.0).with_work_px([0, 50], [2880, 1700]);
    let frame = vec2(0.0, TITLE);
    let rows = [
        (&screen, vec2(800.0, 600.0), MIN, vec2(800.0, 600.0), "a size inside the work area stays"),
        (&screen, vec2(100.0, 50.0), MIN, MIN, "the minimum raises a small size"),
        (&screen, vec2(3000.0, 2000.0), MIN, vec2(1920.0, 1002.0), "the screen less its taskbar room and the frame caps a large size"),
        (&screen, vec2(100.0, 100.0), vec2(2000.0, 1200.0), vec2(1920.0, 1002.0), "the cap wins over the minimum"),
        (&retina, vec2(2000.0, 2000.0), MIN, vec2(1440.0, 820.0), "a reported work area caps in the monitor's points"),
    ];
    for (monitor, size, min, expected, why) in rows {
        let got = capped(size, monitor, frame, min);
        assert!(near(got, expected), "{why}: {size:?} became {got:?}");
    }

    let system = FakeSystem::new();
    system.set_monitors(vec![screen.clone().with_work_px([0, 0], [1920, 1040])]);
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), Arc::new(system)));
    let inner = Rect::from_min_size(pos2(100.0, 100.0), vec2(600.0, 400.0));
    // The body's canvas: the whole inner rect below the app's own 30-point title bar.
    let body_canvas = Rect::from_min_size(pos2(0.0, 30.0), vec2(600.0, 370.0));

    let unreported = wrap_frame(&windows, ViewportInfo::default(), Some((body_canvas, vec2(800.0, 500.0))));
    assert_eq!(unreported.wrapped, None, "a window that has not reported its facts is not sized");
    for _ in 0..3 {
        wrap_frame(&windows, normal(inner), None);
    }
    assert_eq!(wrap_frame(&windows, normal(inner), None).wrapped, None, "a pass with no request reports nothing");

    let fits = wrap_frame(&windows, normal(inner), Some((body_canvas, vec2(800.0, 500.0))));
    assert_eq!(fits.wrapped, Some(Wrapped::Fits));
    assert!(fits.size.is_some_and(|size| near(size, vec2(800.0, 530.0))), "the inner size grows by what the canvas asks: {:?}", fits.size);
    // The outer rect (100, 70)–(700, 500) keeps its centre (400, 285) at the new outer size 800 × 560.
    assert!(fits.pos.is_some_and(|pos| near(pos.to_vec2(), vec2(0.0, 5.0))), "the window keeps its centre: {:?}", fits.pos);

    let small = wrap_frame(&windows, normal(inner), Some((body_canvas, vec2(100.0, 40.0))));
    assert_eq!(small.wrapped, Some(Wrapped::Fits), "the minimum still shows the whole document");
    assert!(small.size.is_some_and(|size| near(size, MIN)), "the window's own minimum holds: {:?}", small.size);

    let large = wrap_frame(&windows, normal(inner), Some((body_canvas, vec2(2500.0, 1500.0))));
    assert_eq!(large.wrapped, Some(Wrapped::Capped));
    assert!(large.size.is_some_and(|size| near(size, vec2(1920.0, 1010.0))), "the work area less the frame caps it: {:?}", large.size);

    for (state, info) in [
        ("maximised", ViewportInfo { maximized: Some(true), ..normal(inner) }),
        ("full screen", ViewportInfo { fullscreen: Some(true), ..normal(inner) }),
    ] {
        let kept = wrap_frame(&windows, info, Some((body_canvas, vec2(800.0, 500.0))));
        assert_eq!(kept.wrapped, None, "a {state} window reports nothing");
        assert_eq!(kept.size, None, "a {state} window keeps its size");
    }

    let shell = ShellInfo::default();
    let shell = shell.clone().caps(shell.caps.difference(Caps::VIEWPORTS));
    let layered = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
    for _ in 0..3 {
        wrap_frame(&layered, normal(inner), None);
    }
    let fallback = wrap_frame(&layered, normal(inner), Some((body_canvas, vec2(800.0, 500.0))));
    assert_eq!(fallback.wrapped, None, "the fallback layer has no OS window to size");
    assert_eq!(fallback.size, None, "nothing goes out without OS windows");
}

/// A body that fills its room gets the window's room, not a scroll region's unbounded extent, in the OS window and
/// on the fallback layer.
#[trial]
fn a_document_window_body_fills_the_windows_room_and_does_not_scroll() {
    let inner = Rect::from_min_size(pos2(100.0, 100.0), vec2(600.0, 400.0));
    let layered_shell = {
        let shell = ShellInfo::default();
        shell.clone().caps(shell.caps.difference(Caps::VIEWPORTS))
    };
    let system = FakeSystem::new();
    system.set_monitors(vec![Monitor::new(MonitorKey::new("DP-1", [1920, 1080]), [0, 0], [1920, 1080], 1.0)]);
    for (mount, windows) in [
        ("OS window", Windows::with(InstallSpec::new(ShellInfo::default(), Arc::new(system)))),
        ("fallback layer", Windows::with(InstallSpec::new(layered_shell, Arc::new(FakeSystem::new())))),
    ] {
        let mut height = f32::NAN;
        for _ in 0..4 {
            windows.child_info(normal(inner));
            windows.frame(vec![], vec![], |ui| {
                DocumentWindow::new("Landscape.psd").id_salt("landscape").show(ui, |ui, _| {
                    height = ui.max_rect().height();
                });
            });
        }
        assert!(height < MAX_EXTENT / 2.0, "{mount}: the body's height is the window's room, got {height}");
    }
}

/// Whether any viewport's tree of `out` shows a heading named `name`.
fn heading_shown(out: &Out, name: &str) -> bool {
    out.trees.iter().any(|(_, tree)| tree.with_role(Role::HEADING).into_iter().any(|key| tree.name_of(key) == Some(name)))
}

/// A full-screen document window in its own OS window has no fallback title row: the app's title bar is in its body.
/// The fallback title row shows when the opener itself is full screen or maximized on Wayland.
#[trial]
fn a_fullscreen_os_document_window_keeps_only_the_app_title_bar() {
    let inner = Rect::from_min_size(pos2(100.0, 100.0), vec2(600.0, 400.0));
    for (label, opener) in [("normal", normal(inner)), ("full screen", ViewportInfo { fullscreen: Some(true), ..normal(inner) })] {
        let windows = Windows::new();
        windows.root_info(opener);
        windows.child_info(ViewportInfo { fullscreen: Some(true), ..normal(inner) });
        let mut out = None;
        for _ in 0..4 {
            out = Some(windows.frame(vec![], vec![], |ui| {
                let _ = DocumentWindow::new("Landscape.psd").id_salt("landscape").show(ui, |_, _| {});
            }));
        }
        let out = out.expect("a frame ran");
        let own_window = out.trees.iter().any(|(viewport, _)| *viewport != ViewportId::ROOT);
        if label == "normal" {
            assert!(own_window, "the normal opener gives the document an OS window");
            assert!(!heading_shown(&out, "Landscape.psd"), "a full-screen OS document window draws no fallback title row");
        } else {
            assert!(heading_shown(&out, "Landscape.psd"), "a full-screen opener shows the fallback title row");
        }
    }

    let maximized = ViewportInfo { maximized: Some(true), ..normal(inner) };
    let shell = ShellInfo::default().os(Os::Linux).backend(Backend::Wayland);
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
    windows.root_info(maximized);
    windows.child_info(normal(inner));
    let mut out = None;
    for _ in 0..4 {
        out = Some(windows.frame(vec![], vec![], |ui| {
            let _ = DocumentWindow::new("Landscape.psd").id_salt("landscape").show(ui, |_, _| {});
        }));
    }
    let out = out.expect("a frame ran");
    assert!(heading_shown(&out, "Landscape.psd"), "a Wayland-maximized opener shows the fallback title row");
}

/// A framed document body keeps its requested size in the fallback layer, and an OS window keeps its frame-less body
/// filling the window (a frame inset applies only to the fallback layer).
#[trial]
fn a_framed_document_window_insets_only_its_fallback_body() {
    let inner = Rect::from_min_size(pos2(100.0, 100.0), vec2(600.0, 400.0));
    let shell = {
        let shell = ShellInfo::default();
        shell.clone().caps(shell.caps.difference(Caps::VIEWPORTS))
    };
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
    let (mut layer, mut body) = (Rect::NOTHING, Rect::NOTHING);
    for _ in 0..4 {
        let _ = windows.frame(vec![], vec![], |ui| {
            let shown = DocumentWindow::new("Landscape.psd")
                .id_salt("landscape")
                .framed_body(true)
                .overlay(|overlay| overlay.body_size(vec2(500.0, 100.0)))
                .show(ui, |_, cx| body = cx.rect);
            layer = shown.output.response.rect;
        });
    }
    assert!(near(body.size(), vec2(500.0, 100.0)), "the fallback body keeps its requested size inside the frame: {:?}", body.size());
    assert!(
        near(Vec2::new(body.left() - layer.left(), layer.right() - body.right()), Vec2::splat(6.0)),
        "the frame keeps 6 pt at the sides: {layer:?}, {body:?}"
    );
    assert!((layer.bottom() - body.bottom() - 6.0).abs() <= TOLERANCE, "the frame keeps 6 pt at the bottom: {layer:?}, {body:?}");

    let windows = Windows::new();
    windows.root_info(normal(inner));
    windows.child_info(normal(inner));
    let mut os_window = Vec2::ZERO;
    for _ in 0..4 {
        let _ = windows.frame(vec![], vec![], |ui| {
            let _ = DocumentWindow::new("Landscape.psd").id_salt("landscape").framed_body(true).show(ui, |_, cx| os_window = cx.rect.size());
        });
    }
    assert!(near(os_window, inner.size()), "an OS window keeps its frame-less body: {os_window:?}");
}

/// A document window tells its focus and becomes the list's active window as it gains it, also where the window system
/// tells no window position, as on Wayland.
#[trial]
fn a_document_window_without_a_position_becomes_active_with_the_focus() {
    let windows = Windows::new();
    let mut list = craft_window::WindowList::new();
    let (first, second) = (list.open(()), list.open(()));
    let mut frame = |on: bool| {
        windows.child_info(ViewportInfo { focused: Some(on), ..ViewportInfo::default() });
        let mut seen = (false, false);
        windows.frame(vec![], vec![], |ui| {
            let shown = DocumentWindow::new("Landscape.psd").id_salt("landscape").in_list(&mut list, first).show(ui, |_, _| {});
            seen = (shown.output.focused, shown.output.focus_gained);
        });
        (seen, list.active())
    };
    for _ in 0..2 {
        assert_eq!(frame(false), ((false, false), Some(second)), "a window without the focus leaves the active one");
    }
    assert_eq!(frame(true), ((true, true), Some(first)), "the window gains the focus and is the active one");
    assert_eq!(frame(true), ((true, false), Some(first)), "it gains the focus once");
}

/// A document window at the palette level stands above the app's main window while the app is active (photocraft
/// floating documents, as the references keep them); without a level it is an ordinary window. On Windows it is an
/// ordinary window that the main window owns, which Windows keeps above its owner. Elsewhere it is topmost.
#[trial]
fn a_document_window_at_the_palette_level_stands_above_the_main_window() {
    for os in [Os::Windows, Os::Linux, Os::Mac] {
        let stands = |palette: bool| {
            let shell = ShellInfo::default().os(os).caps(Caps::native(os));
            let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
            windows.root_info(ViewportInfo { focused: Some(true), ..ViewportInfo::default() });
            let mut seen = None;
            for _ in 0..3 {
                let out = windows.frame(vec![], vec![], |ui| {
                    windows.child_info(ViewportInfo { focused: Some(false), ..ViewportInfo::default() });
                    let window = DocumentWindow::new("Landscape.psd");
                    let window = if palette { window.level(craft_ui::runtime::windows::WindowLevel::Palette) } else { window };
                    window.show(ui, |_, _| {});
                });
                if let Some((_, builder)) = out.builders.iter().find(|(_, builder)| builder.title.as_deref() == Some("Landscape.psd")) {
                    seen = Some((builder.window_level, builder.owner == Some(ViewportId::ROOT)));
                }
            }
            seen.expect("the document window asked to open")
        };
        let (level, owned) = stands(true);
        if os == Os::Windows {
            assert_eq!((level, owned), (Some(egui::WindowLevel::Normal), true), "the main window owns a palette-level document window");
        } else {
            assert_eq!(level, Some(egui::WindowLevel::AlwaysOnTop), "{os:?}: a palette-level document window stands above the main window");
        }
        let (level, owned) = stands(false);
        assert_ne!(level, Some(egui::WindowLevel::AlwaysOnTop), "{os:?}: an ordinary document window does not");
        assert!(!owned, "{os:?}: and the main window does not own it");
    }
}

/// On the fallback layer, a document window dragged by its title row reports where it went, and a host that places it
/// there shows it there: its access node, which tests and assistive tools read its bounds from, moves with the drag.
#[trial]
fn a_fallback_document_window_dragged_by_its_title_reports_where_it_went() {
    use craft_ui::testing::Fixture;
    use std::cell::Cell;
    use std::rc::Rc;

    let place = Rc::new(Cell::new(Rect::from_min_size(pos2(100.0, 80.0), vec2(400.0, 300.0))));
    let kept = place.clone();
    let mut fixture = Fixture::new(move |ui| {
        let shown = DocumentWindow::new("Landscape.psd").id_salt("landscape").first_placed(kept.get()).show(ui, |_, _| {});
        if let Some(rect) = shown.output.placed {
            kept.set(rect);
        }
    });
    fixture.settle();
    let window = |fixture: &Fixture| fixture.by_label("Landscape.psd").expect("the window's node names it").rect;
    let before = window(&fixture);
    let title = fixture.by_role(craft_ui::contract::Role::HEADING).into_iter().next().expect("the fallback layer shows its title row");
    fixture.drag(&title, vec2(50.0, 30.0)).settle();
    let after = window(&fixture);
    assert!(after.min.x > before.min.x && after.min.y > before.min.y, "the window follows the drag: {before:?} to {after:?}");
    assert!(near(after.size(), before.size()), "a move keeps the window's size: {before:?} to {after:?}");
    assert_eq!(place.get(), after, "the host keeps the window where the drag reported it");
}

/// On the fallback layer, `raise` brings a document window in front of one opened after it in the pass it is set, as a
/// press on its layer does. Guards against a raise that only asked an OS window for focus, so the layer stayed behind.
#[trial]
fn a_raised_fallback_document_window_comes_to_the_front() {
    use craft_ui::runtime::overlay;
    use craft_ui::testing::Fixture;
    use std::cell::Cell;
    use std::rc::Rc;

    let (raise, first, top) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(None)), Rc::new(Cell::new(None)));
    let (asked, seen, front) = (raise.clone(), first.clone(), top.clone());
    let mut fixture = Fixture::new(move |ui| {
        front.set(overlay::top(ui.ctx()));
        for (name, at) in [("First.psd", 40.0), ("Second.psd", 80.0)] {
            let window = DocumentWindow::new(name).id_salt(name).first_placed(Rect::from_min_size(pos2(at, at), vec2(300.0, 200.0)));
            let raised = name == "First.psd" && asked.get();
            let shown = if raised { window.raise() } else { window }.show(ui, |_, _| {});
            if name == "First.psd" {
                seen.set(Some(shown.output.response.id));
            }
        }
    });
    fixture.settle();
    assert!(first.get().is_some() && top.get() != first.get(), "the window opened last is in front");
    raise.set(true);
    fixture.frame(Vec::new());
    raise.set(false);
    fixture.frame(Vec::new());
    assert_eq!(top.get(), first.get(), "the raised window is in front");
}

/// A document window raised in the pass the windows show again after a pass with none shown (Presentation Mode ending)
/// comes to the front where the windows overlap. egui raises every layer that shows again and keeps the old order
/// among them, so a raise asked in that pass alone left the window behind the one opened after it.
#[trial]
fn a_window_raised_as_the_windows_show_again_comes_to_the_front() {
    use craft_ui::testing::Fixture;
    use std::cell::Cell;
    use std::rc::Rc;

    let overlap = pos2(200.0, 200.0);
    let (showing, raise, first, top) = (Rc::new(Cell::new(true)), Rc::new(Cell::new(false)), Rc::new(Cell::new(None)), Rc::new(Cell::new(None)));
    let (shows, asked, seen, front) = (showing.clone(), raise.clone(), first.clone(), top.clone());
    let mut fixture = Fixture::new(move |ui| {
        front.set(ui.ctx().layer_id_at(overlap));
        if !shows.get() {
            return;
        }
        for (name, at) in [("First.psd", 40.0), ("Second.psd", 80.0)] {
            let window = DocumentWindow::new(name).id_salt(name).first_placed(Rect::from_min_size(pos2(at, at), vec2(300.0, 200.0)));
            let raised = name == "First.psd" && asked.get();
            if raised { window.raise() } else { window }.show(ui, |ui, _| {
                if name == "First.psd" {
                    seen.set(Some(ui.layer_id()));
                }
            });
        }
    });
    fixture.settle();
    assert!(first.get().is_some() && top.get() != first.get(), "the window opened last is in front");
    showing.set(false);
    fixture.frame(Vec::new());
    showing.set(true);
    raise.set(true);
    fixture.frame(Vec::new());
    raise.set(false);
    fixture.frame(Vec::new());
    fixture.frame(Vec::new());
    assert_eq!(top.get(), first.get(), "the window raised as they showed again is in front");
}

/// A document window raised in the passes after another one's raise was carried over (a window first showed in that
/// pass) comes in front of it, and the window raised first stays in front of the one that showed. egui keeps the old
/// order among the layers it moves to the top in one pass, so the carried raise and the newer one going up together
/// left the window raised first in front.
#[trial]
fn a_window_raised_after_a_carried_raise_comes_in_front_of_it() {
    use craft_ui::testing::Fixture;
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;
    use std::rc::Rc;

    // First and Second overlap at `first_second`, First and Third (which shows later) at `first_third`.
    let (first_second, first_third) = (pos2(300.0, 150.0), pos2(100.0, 220.0));
    let places = [("First.psd", pos2(40.0, 40.0)), ("Second.psd", pos2(200.0, 120.0)), ("Third.psd", pos2(40.0, 200.0))];
    let third_shows = Rc::new(Cell::new(false));
    let raised: Rc<Cell<Option<&str>>> = Rc::new(Cell::new(None));
    let layers = Rc::new(RefCell::new(HashMap::new()));
    let tops = Rc::new(Cell::new((None, None)));
    let (shows, raise, seen, front) = (third_shows.clone(), raised.clone(), layers.clone(), tops.clone());
    let mut fixture = Fixture::new(move |ui| {
        front.set((ui.ctx().layer_id_at(first_second), ui.ctx().layer_id_at(first_third)));
        for (name, at) in places {
            if name == "Third.psd" && !shows.get() {
                continue;
            }
            let window = DocumentWindow::new(name).id_salt(name).first_placed(Rect::from_min_size(at, vec2(300.0, 200.0)));
            if raise.get() == Some(name) { window.raise() } else { window }.show(ui, |ui, _| {
                seen.borrow_mut().insert(name, ui.layer_id());
            });
        }
    });
    fixture.settle();
    let layer = |name: &str| layers.borrow().get(name).copied();
    assert_eq!(tops.get().0, layer("Second.psd"), "the window opened last is in front");
    // Third shows in the pass First is raised in, so First's raise is carried to the next pass.
    third_shows.set(true);
    raised.set(Some("First.psd"));
    fixture.frame(Vec::new());
    // Second is raised in three passes in a row, as a body that asks for it while it is current does.
    // Each frame reads the order the pass before it left.
    raised.set(Some("Second.psd"));
    fixture.frame(Vec::new());
    fixture.frame(Vec::new());
    assert_eq!(tops.get().0, layer("Second.psd"), "the window raised last is in front of the one raised before it");
    fixture.frame(Vec::new());
    assert_eq!(tops.get().0, layer("Second.psd"), "the window raised last stays in front");
    assert_eq!(tops.get().1, layer("First.psd"), "the carried raise goes up while Second is still raised in every pass");
    raised.set(None);
    fixture.frame(Vec::new());
    fixture.frame(Vec::new());
    assert_eq!(tops.get().0, layer("Second.psd"), "the window raised last stays in front once its raise ends");
    assert_eq!(tops.get().1, layer("First.psd"), "the window raised first is in front of the one that showed as it was raised");
}

/// A native window's outer position and content size are the placement its caller can feed back to first_placed.
/// System borders must not become extra content size after each move or resize (vectorcraft#10505).
#[trial]
fn a_native_document_window_round_trips_placement_without_growing_its_content() {
    for scale in [1.0, 1.25, 2.0] {
        let windows = Windows::new();
        let initial = Rect::from_min_size(pos2(100.0, 70.0), vec2(600.0, 400.0));
        let mut place = initial;
        let facts = |place: Rect| ViewportInfo {
            inner_rect: Some(Rect::from_min_size(place.min + vec2(8.0, 30.0), place.size())),
            outer_rect: Some(Rect::from_min_size(place.min, place.size() + vec2(16.0, 38.0))),
            native_pixels_per_point: Some(scale),
            ..ViewportInfo::default()
        };
        let first = placed_frame(&windows, facts(initial), &mut place).0;
        let opening = first.builders.iter().find(|(_, builder)| builder.title.as_deref() == Some("Placed document"));
        assert!(
            opening.and_then(|(_, builder)| builder.inner_size).is_some_and(|size| near(size, initial.size())),
            "first_placed opens with the caller's content size, before any native placement report"
        );
        for _ in 0..3 {
            placed_frame(&windows, facts(initial), &mut place);
        }
        for target in [initial.translate(vec2(45.0, 25.0)), Rect::from_min_size(pos2(145.0, 95.0), vec2(730.0, 470.0))] {
            let mut reported = false;
            for _ in 0..4 {
                let (_, changed) = placed_frame(&windows, facts(target), &mut place);
                reported |= changed.is_some();
            }
            assert!(reported, "the native move or resize reaches the caller at scale {scale}");
            assert!(near(place.min.to_vec2(), target.min.to_vec2()), "the native outer position is preserved: {place:?} vs {target:?}");
            assert!(near(place.size(), target.size()), "borders do not enter the caller's content size: {place:?} vs {target:?}");
            for _ in 0..4 {
                let (out, _) = placed_frame(&windows, facts(target), &mut place);
                assert!(
                    !out.commands.iter().any(|(id, command)| *id != ViewportId::ROOT && matches!(command, ViewportCommand::InnerSize(_))),
                    "feeding the reported placement back must not repeatedly enlarge the window: {:?}",
                    out.commands
                );
            }
        }
    }
}

/// Maximizing, minimizing or entering full screen does not replace the normal placement an app keeps for restore.
#[trial]
fn a_native_document_window_keeps_its_normal_placement_until_restored() {
    let windows = Windows::new();
    let normal_place = Rect::from_min_size(pos2(100.0, 70.0), vec2(600.0, 400.0));
    let normal_info = ViewportInfo {
        inner_rect: Some(Rect::from_min_size(pos2(108.0, 100.0), normal_place.size())),
        outer_rect: Some(Rect::from_min_size(normal_place.min, normal_place.size() + vec2(16.0, 38.0))),
        native_pixels_per_point: Some(1.0),
        ..ViewportInfo::default()
    };
    let mut place = normal_place;
    for _ in 0..4 {
        placed_frame(&windows, normal_info.clone(), &mut place);
    }
    for state in ["maximized", "minimized", "fullscreen"] {
        let mut info = ViewportInfo {
            inner_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 900.0))),
            outer_rect: Some(Rect::from_min_size(pos2(-8.0, -30.0), vec2(1616.0, 938.0))),
            ..normal_info.clone()
        };
        match state {
            "maximized" => info.maximized = Some(true),
            "minimized" => info.minimized = Some(true),
            _ => info.fullscreen = Some(true),
        }
        for _ in 0..3 {
            let (_, reported) = placed_frame(&windows, info.clone(), &mut place);
            assert_eq!(reported, None, "a {state} window does not replace the caller's normal placement");
        }
        assert_eq!(place, normal_place);
        for _ in 0..4 {
            placed_frame(&windows, normal_info.clone(), &mut place);
        }
        assert_eq!(place, normal_place, "restoring keeps the normal content size and outer position");
    }
}

fn placed_frame(windows: &Windows, info: ViewportInfo, place: &mut Rect) -> (craft_ui_test_kit::windows::Out, Option<Rect>) {
    windows.child_info(info);
    let mut reported = None;
    let out = windows.frame(vec![], vec![], |ui| {
        let shown = DocumentWindow::new("Placed document").id_salt("placed-document").first_placed(*place).show(ui, |_, _| {});
        if let Some(rect) = shown.output.placed {
            *place = rect;
            reported = Some(rect);
        }
    });
    (out, reported)
}

/// A document window its caller places only when it opens (a second window of a document) keeps the minimum its
/// caller set: its content gives its OS window no minimum, so the user can make it smaller than its content.
#[trial]
fn a_document_window_placed_only_when_it_opens_keeps_its_callers_minimum() {
    const CONTENT: Vec2 = Vec2::new(400.0, 300.0);
    let windows = Windows::new();
    let place = Rect::from_min_size(pos2(100.0, 70.0), vec2(500.0, 350.0));
    let mut least = None;
    for pass in 0..6 {
        windows.child_info(normal(place));
        let out = windows.frame(vec![], vec![], |ui| {
            let window =
                DocumentWindow::new("Second window").id_salt("second-window").overlay(|overlay| overlay.size_limits(SizeLimits::at_least(MIN)));
            let window = if pass == 0 { window.first_placed(place) } else { window };
            window.show(ui, |ui, _| {
                ui.allocate_exact_size(CONTENT, egui::Sense::hover());
            });
        });
        let sent = out.builders.iter().rev().find(|(id, builder)| *id != ViewportId::ROOT && builder.min_inner_size.is_some());
        least = sent.and_then(|(_, builder)| builder.min_inner_size).or(least);
    }
    let least = least.expect("the document window's OS window has a minimum size");
    assert!(least.x < CONTENT.x && least.y < CONTENT.y, "the window's minimum {least:?} is its caller's, smaller than its content {CONTENT:?}");
}
