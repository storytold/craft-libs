//! The view tools: what a gesture asks the app's view to become, and the checks every tool owes the canvas.

use craft_behavior::canvas::zoom;
use craft_behavior::kurbo::Vec2 as DocVec;
use craft_behavior::kurbo::{Point, Rect, Size};
use craft_behavior::{CanvasView, ZoomScheme};
use craft_keymap::Mods;
use craft_ui::canvas::{
    Autoscroll, Canvas, CanvasTool, HandTool, LayerBounds, Momentary, MomentaryCommands, MomentaryShift, MomentaryTool, NavigationOptions,
    RotateViewTool, ToolHost, ToolReadout, ViewCommands, ViewFit, ViewRequest, ViewTarget, ZoomDrag, ZoomTool, tool_pass,
};
use craft_ui::contract::{Bind, ShowContainer as _};
use craft_ui::runtime::access::Role;
use craft_ui::runtime::commands::{self, FirePhase, FireSource};
use craft_ui::runtime::env::with_env;
use craft_ui::testing::{Fixture, ToolFixture, pointer, trial};
use egui::{Event, Modifiers, Pos2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[path = "zoom_min_toggle_tests.rs"]
pub(crate) mod zoom_min_toggle_tests;

#[path = "../../../src/canvas/zoom_marquee_autoscroll_tests.rs"]
pub(crate) mod zoom_marquee_autoscroll_tests;

#[path = "../../../src/canvas/zoom_motion_scrub_shift_snap_tests.rs"]
pub(crate) mod zoom_motion_scrub_shift_snap_tests;

#[path = "../../../src/canvas/zoom_motion_scrub_slow_pass_tests.rs"]
pub(crate) mod zoom_motion_scrub_slow_pass_tests;

#[path = "../../../src/canvas/zoom_motion_scrub_start_tests.rs"]
pub(crate) mod zoom_motion_scrub_start_tests;

/// The document the rigs show.
const DOCUMENT: Size = Size::new(1200.0, 900.0);

/// The step of one pass, in seconds: the clock step `Fixture::frame` takes on its own.
pub(super) const FRAME: f64 = 1.0 / 60.0;

/// A tool on a canvas whose view the rig keeps across frames as the host reports it, with the pans the host reported.
pub(super) struct Rig {
    pub(super) fixture: Fixture,
    view: Rc<Cell<Option<CanvasView>>>,
    pans: Rc<RefCell<Vec<(DocVec, bool)>>>,
    /// The readout the host reported in the last frame.
    readout: Rc<RefCell<Option<ToolReadout>>>,
}

impl Rig {
    pub(super) fn new<T: CanvasTool + 'static>(tool: T, start: impl Fn(egui::Rect) -> CanvasView + 'static) -> Self {
        Self::scaled(tool, 1.0, NavigationOptions::default(), start)
    }

    /// A rig whose canvas shows at `ppp` pixels per point from its first frame, with the canvas's navigation options
    /// `navigation`.
    fn scaled<T: CanvasTool + 'static>(tool: T, ppp: f32, navigation: NavigationOptions, start: impl Fn(egui::Rect) -> CanvasView + 'static) -> Self {
        Self::scaled_document(tool, ppp, navigation, DOCUMENT, ZoomScheme::PHOTOSHOP, start)
    }

    /// A rig on a `document` under the zoom `scheme`.
    fn scaled_document<T: CanvasTool + 'static>(
        tool: T,
        ppp: f32,
        navigation: NavigationOptions,
        document: Size,
        scheme: ZoomScheme,
        start: impl Fn(egui::Rect) -> CanvasView + 'static,
    ) -> Self {
        let tool = Rc::new(RefCell::new(tool));
        let view = Rc::new(Cell::new(None::<CanvasView>));
        let pans = Rc::new(RefCell::new(Vec::<(DocVec, bool)>::new()));
        let readout = Rc::new(RefCell::new(None::<ToolReadout>));
        let (shown_tool, shown_view, shown_pans, shown_readout) = (Rc::clone(&tool), Rc::clone(&view), Rc::clone(&pans), Rc::clone(&readout));
        let mut fixture = Fixture::new(move |ui| {
            let room = ui.available_rect_before_wrap();
            let current = shown_view.get().unwrap_or_else(|| start(room));
            let mut reply = None;
            let shown = with_env(
                ui,
                |scope| {
                    scope.values.set(scheme);
                },
                |ui| {
                    Canvas::new("Document").document(ViewTarget::from(document)).navigation(navigation).view(current).show(ui, |ui, body| {
                        if let Some(pass) = tool_pass(&body.env) {
                            reply = Some(ToolHost::new().run(ui, &pass, &mut *shown_tool.borrow_mut()));
                        }
                    })
                },
            );
            let reply = reply.unwrap_or_default();
            shown_readout.replace(reply.readout.clone());
            if let Some(pan) = reply.pan {
                shown_pans.borrow_mut().push((pan.delta, pan.scroll_all));
            }
            let mut next = reply.view.or(shown.output.view).unwrap_or(current);
            if let Some(step) = reply.scroll {
                Autoscroll::scroll(&mut next, step, document);
            }
            shown_view.set(Some(next));
        });
        fixture.pixels_per_point(ppp);
        fixture.settle();
        Rig { fixture, view, pans, readout }
    }

    pub(super) fn view(&self) -> CanvasView {
        self.view.get().expect("the rig has shown a frame")
    }

    /// The values of the readout the host reported in the last frame.
    fn readout(&self) -> Option<Vec<String>> {
        self.readout.borrow().as_ref().map(|readout| readout.rows.iter().map(|(_, value)| value.clone()).collect())
    }

    fn ppp(&self) -> f32 {
        self.fixture.ctx().pixels_per_point()
    }

    pub(super) fn device(&self) -> f64 {
        zoom::device(&self.view(), self.ppp())
    }

    pub(super) fn centre(&self) -> Pos2 {
        self.view().rect.center()
    }

    /// One frame `dt` seconds after the previous one: the fixture's frame moves the clock by [`FRAME`], the rig by the
    /// rest.
    fn tick(&mut self, dt: f64, events: Vec<Event>) {
        self.fixture.advance(dt - FRAME);
        self.fixture.frame(events);
    }

    /// Hovers and presses at `at` in separate frames.
    pub(super) fn press(&mut self, at: Pos2) {
        self.tick(FRAME, vec![pointer::moved(at)]);
        self.fixture.frame_held(vec![pointer::press(at)]);
    }

    /// Moves from `from` to `to` in `steps` frames of `dt` seconds.
    pub(super) fn drag_to(&mut self, from: Pos2, to: Pos2, steps: usize, dt: f64) {
        for step in 1..=steps {
            let at = from + (to - from) * (step as f32 / steps as f32);
            self.tick(dt, vec![pointer::moved(at)]);
        }
    }

    /// Releases at `at` in a frame `dt` seconds on, then one idle frame of the same step.
    pub(super) fn release(&mut self, at: Pos2, dt: f64) {
        self.tick(dt, vec![pointer::release(at)]);
        self.tick(dt, Vec::new());
    }

    fn click(&mut self, at: Pos2) {
        self.press(at);
        self.release(at, FRAME);
    }
}

/// `set` applied to the default navigation options.
pub(super) fn options(set: impl FnOnce(&mut NavigationOptions)) -> NavigationOptions {
    let mut options = NavigationOptions::default();
    set(&mut options);
    options
}

pub(super) fn plain(room: egui::Rect) -> CanvasView {
    CanvasView::new(room, Point::new(600.0, 450.0), 2.0)
}

fn turned(room: egui::Rect, rotation: f64, flip_x: bool) -> CanvasView {
    let mut view = CanvasView::new(room, Point::new(600.0, 450.0), 0.5);
    view.rotation = rotation;
    view.flip_x = flip_x;
    view
}

/// Whether the document point `before` showed at `at` is still at `at` in `after`.
fn pinned(before: &CanvasView, after: &CanvasView, at: Pos2) -> bool {
    (after.to_screen(before.to_doc(at)) - at).length() < 0.5
}

#[trial]
fn each_view_tool_owes_the_canvas_its_checks() {
    ToolFixture::new("Hand", HandTool::new(NavigationOptions::default())).check();
    ToolFixture::new("Zoom", ZoomTool::new(NavigationOptions::default())).check();
    ToolFixture::new("Rotate View", RotateViewTool::default()).check();
}

/// The view commands that read a fact of the document beyond its size: each runs with its fact, and without it is
/// disabled and leaves the view as it is.
#[trial]
fn view_commands_run_with_their_facts_and_are_disabled_without() {
    let ppp = 2.0;
    let size = Size::new(4000.0, 3000.0);
    let board = Rect::new(2500.0, 400.0, 3500.0, 1200.0);
    let layers = Rect::new(100.0, 2000.0, 300.0, 2900.0);
    let full = ViewTarget::new(size).artboard(board).ppi(300.0);
    let bare = ViewTarget::from(size);
    let bounds = || Some(layers);
    let given: Option<LayerBounds<'_>> = Some(&bounds);
    let start = CanvasView::new(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0)), Point::new(2000.0, 1500.0), 0.1);
    let device = |view: &CanvasView| zoom::device(view, ppp);
    let shows = |view: &CanvasView, rect: Rect| {
        [rect.origin(), Point::new(rect.x1, rect.y1)].iter().all(|corner| view.rect.expand(0.5).contains(view.to_screen(*corner)))
    };
    // What each command owes the view it changed.
    type Owed<'a> = &'a dyn Fn(&CanvasView) -> bool;
    let rows: [(ViewCommands, Owed<'_>); 4] = [
        (ViewCommands::TwoHundredPercent, &|view| (device(view) - 2.0).abs() < 1e-9 && view.center == start.center),
        // Print Size: the screen's 72 ppi over the document's 300.
        (ViewCommands::PrintSize, &|view| (device(view) - 72.0 / 300.0).abs() < 1e-9 && view.center == start.center),
        (ViewCommands::FitArtboard, &|view| view.center == board.center() && shows(view, board) && device(view) > device(&start)),
        (ViewCommands::FitLayers, &|view| view.center == layers.center() && shows(view, layers) && device(view) > device(&start)),
    ];
    for (command, owed) in rows {
        let mut view = start;
        assert!(command.available(&start, &full, given, ppp, &craft_behavior::ZoomScheme::PHOTOSHOP), "{command:?} runs with its fact");
        assert!(command.apply(&mut view, &full, given, ppp, &craft_behavior::ZoomScheme::PHOTOSHOP) && owed(&view), "{command:?} gives {view:?}");
        if command == ViewCommands::TwoHundredPercent {
            assert!(command.available(&start, &bare, None, ppp, &craft_behavior::ZoomScheme::PHOTOSHOP), "200% needs no fact");
            continue;
        }
        let mut view = start;
        assert!(!command.available(&start, &bare, None, ppp, &craft_behavior::ZoomScheme::PHOTOSHOP), "{command:?} is disabled without its fact");
        assert!(
            !command.apply(&mut view, &bare, None, ppp, &craft_behavior::ZoomScheme::PHOTOSHOP) && view == start,
            "{command:?} leaves the view without its fact"
        );
    }
}

/// A document with no edges has no size for Fill Screen to cover: the command is disabled and leaves the view as it is.
#[trial]
fn fill_screen_is_disabled_on_a_document_with_no_edges() {
    let ppp = 2.0;
    let scheme = craft_behavior::ZoomScheme::PHOTOSHOP;
    let start = CanvasView::new(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0)), Point::new(2000.0, 1500.0), 0.1);
    let open = ViewTarget::unbounded(Rect::new(0.0, 0.0, 4000.0, 3000.0));
    let mut view = start;
    assert!(!ViewCommands::FillScreen.available(&start, &open, None, ppp, &scheme), "Fill Screen needs a document with edges");
    assert!(!ViewCommands::FillScreen.apply(&mut view, &open, None, ppp, &scheme) && view == start, "Fill Screen leaves the view");
    let edged = ViewTarget::from(Size::new(4000.0, 3000.0));
    assert!(ViewCommands::FillScreen.available(&start, &edged, None, ppp, &scheme), "a document with edges still fills");
}

/// Fit on Screen with no margin fills the view edge to edge on the fitted side; the default leaves room around it.
#[trial]
fn fit_on_screen_with_no_margin_fills_the_view_edge_to_edge() {
    let ppp = 1.0;
    let size = Size::new(1000.0, 1000.0);
    let start = CanvasView::new(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0)), Point::new(500.0, 500.0), 0.1);
    let scheme = craft_behavior::ZoomScheme::PHOTOSHOP;
    let fitted = |target: ViewTarget| {
        let mut view = start;
        ViewCommands::FitOnScreen.apply(&mut view, &target.fit_ceiling(scheme.max_device()), None, ppp, &scheme);
        let corners = [Point::ZERO, Point::new(size.width, size.height)].map(|corner| view.to_screen(corner));
        egui::Rect::from_two_pos(corners[0], corners[1])
    };
    let edge = fitted(ViewTarget::new(size).fit_margin(0.0));
    let margined = fitted(ViewTarget::new(size));
    assert!(start.rect.expand(0.5).contains_rect(edge), "the image stays inside the view: {edge:?}");
    assert!((edge.height() - start.rect.height()).abs() < 0.5, "the image spans the view's height: {edge:?} in {:?}", start.rect);
    assert!(margined.height() < edge.height(), "the default margin leaves room around the image: {margined:?} against {edge:?}");
}

/// Fit on Screen with a fit area shows the area and the document with the document centred, and an area inside the
/// document changes nothing.
#[trial]
fn fit_on_screen_shows_the_fit_area_around_the_centred_document() {
    let size = Size::new(800.0, 500.0);
    let start = CanvasView::new(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0)), Point::ZERO, 0.5);
    let scheme = craft_behavior::ZoomScheme::PHOTOSHOP;
    let fitted = |target: ViewTarget| {
        let mut view = start;
        ViewCommands::FitOnScreen.apply(&mut view, &target, None, 1.0, &scheme);
        view
    };
    let plain = fitted(ViewTarget::new(size));
    for area in [Rect::new(0.0, 0.0, 2400.0, 1500.0), Rect::new(-1500.0, 100.0, -1200.0, 300.0), Rect::new(300.0, -4000.0, 400.0, 100.0)] {
        let view = fitted(ViewTarget::new(size).fit_area(area));
        assert_eq!(view.center, plain.center, "{area:?}: the document stays centred");
        for corner in [Point::new(area.x0, area.y0), Point::new(area.x1, area.y1), Point::ZERO, Point::new(size.width, size.height)] {
            assert!(start.rect.contains(view.to_screen(corner)), "{area:?}: {corner:?} shows");
        }
    }
    for ignored in [Rect::new(100.0, 100.0, 400.0, 300.0), Rect::new(f64::NAN, 0.0, 2400.0, 1500.0), Rect::new(0.0, 0.0, f64::INFINITY, 1500.0)] {
        assert_eq!(fitted(ViewTarget::new(size).fit_area(ignored)), plain, "{ignored:?}: inside the document, or not finite");
    }
    for edge in [-f64::MAX, -1e300] {
        let far = ViewTarget::new(size).fit_area(Rect::new(edge, 0.0, 0.0, 1.0));
        assert_eq!(far.fitted_bounds(), far.bounds(), "{edge}: an area too far away to grow to is ignored");
        assert_eq!(fitted(far), plain, "{edge}: the document alone is fitted");
    }
    let extent = Rect::new(0.0, 0.0, 4000.0, 3000.0);
    assert_eq!(ViewTarget::unbounded(extent).fitted_bounds(), extent, "a document with no edges fits its extent");
}

#[trial]
fn edge_to_edge_fitting_fills_within_the_scoped_zoom_room_and_preserves_editor_fitting() {
    let document = Size::new(120.0, 80.0);
    let room = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(480.0, 320.0));
    for ppp in [1.0, 2.0] {
        let mut fitted = Vec::new();
        for (fit, ceiling, max) in
            [(ViewFit::Editor, 1.0, 128.0), (ViewFit::Editor, 16.0, 128.0), (ViewFit::EdgeToEdge, 1.0, 128.0), (ViewFit::EdgeToEdge, 1.0, 3.0)]
        {
            let mut scheme = craft_behavior::ZoomScheme::PHOTOSHOP;
            scheme.max = max;
            let target = ViewTarget::new(document).fit_ceiling(ceiling);
            let target = if fit == ViewFit::EdgeToEdge { target.fit(fit) } else { target };
            let view = Rc::new(Cell::new(CanvasView::new(egui::Rect::NOTHING, Point::ZERO, 1.0)));
            let queue = Rc::new(RefCell::new(Vec::<ViewRequest>::new()));
            let (shown, asked) = (Rc::clone(&view), Rc::clone(&queue));
            let mut options = NavigationOptions::default();
            options.animated_zoom = false;
            let mut fixture = Fixture::new(move |ui| {
                let requests = std::mem::take(&mut *asked.borrow_mut());
                with_env(
                    ui,
                    |scope| {
                        scope.values.set(scheme);
                    },
                    |ui| {
                        let given = shown.get();
                        let output = Canvas::new("Document")
                            .document(target)
                            .view(given)
                            .navigation(options)
                            .queued(&requests)
                            .show_at(ui, room, |_, _| {})
                            .output;
                        shown.set(output.view.unwrap_or(given));
                    },
                );
            });
            fixture.pixels_per_point(ppp);
            fixture.room(room.size()).settle();
            let initial = view.get();
            assert!(zoom::device(&initial, ppp) <= scheme.max_device(), "initial fitting stays inside the scope's ceiling");
            let mut moved = initial;
            moved.zoom *= 0.5;
            moved.center += DocVec::new(10.0, -10.0);
            view.set(moved);
            queue.borrow_mut().push(ViewRequest::Command(ViewCommands::FitOnScreen));
            fixture.frame(vec![]);
            assert!(
                (view.get().zoom - initial.zoom).abs() < 1e-6 && view.get().center == initial.center,
                "Fit on Screen uses the initial-fit policy"
            );
            fitted.push(initial);
        }
        let [default, margin, edge, capped] = fitted.as_slice() else { panic!("four fit policies were exercised") };
        let extent = |view: &CanvasView| view.extent(Rect::from_origin_size(Point::ZERO, document));
        assert!(zoom::device(default, ppp) <= ViewTarget::new(document).fit_ceiling, "the default keeps the editor's magnification ceiling");
        assert!(extent(margin).x < room.width() && extent(margin).y < room.height(), "an editor that permits magnification still leaves its margin");
        assert!(edge.zoom > margin.zoom && edge.zoom > default.zoom, "edge-to-edge fitting uses the room beyond the editor margin and ceiling");
        assert!((extent(edge) - room.size()).length() < 0.5, "a matching aspect fills both edges");
        assert!(capped.zoom < edge.zoom, "the scoped ceiling limits edge-to-edge fitting");
    }
}

/// A canvas fits its document with the theme's `space.inset.fit` at each side, so an app whose editor kept a wider
/// margin (DeckCraft's slide) sets it in its sizes rather than every app taking it.
#[trial]
fn a_canvas_fits_its_document_inside_the_themes_fit_inset() {
    let document = Size::new(1600.0, 900.0);
    let room = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0));
    let fitted = |inset: Option<f32>| {
        let mut sizes = craft_theme::AppSizes::default();
        if let Some(inset) = inset {
            sizes.all.insert("space.inset.fit".to_owned(), craft_theme::SizeValue::Number(inset));
        }
        let mut root = craft_ui::runtime::env::RootEnv::default();
        root.sizes = std::sync::Arc::new(sizes);
        let view = Rc::new(Cell::new(CanvasView::new(egui::Rect::NOTHING, Point::ZERO, 1.0)));
        let shown = Rc::clone(&view);
        let mut fixture = Fixture::new(move |ui| {
            let given = shown.get();
            let output = Canvas::new("Document").document(ViewTarget::new(document)).view(given).show_at(ui, room, |_, _| {}).output;
            shown.set(output.view.unwrap_or(given));
        });
        fixture.root(root).room(room.size()).settle();
        view.get().extent(Rect::from_origin_size(Point::ZERO, document))
    };
    let standard = fitted(None);
    let wide = fitted(Some(60.0));
    assert!(wide.x < standard.x - 1.0, "a wider fit inset fits the document smaller: {standard:?} then {wide:?}");
    assert!(wide.x <= room.width() - 2.0 * 60.0 + 0.5, "the document leaves the inset at each side: {wide:?} in {room:?}");
}

#[trial]
fn zoom_drag_keeps_the_press_point_and_fits_the_rectangle() {
    // Device zoom is the view's zoom times the pixels per point, so each case runs at 1 and at 2. Overscroll is on, so
    // the canvas keeps the view the tool set: off, a zoom out that leaves the document smaller than the view centres it.
    let free = options(|o| o.overscroll = true);
    for (rotation, ppp) in [(-45.0, 1.0f32), (-45.0, 2.0), (90.0, 1.0), (90.0, 2.0)] {
        for flip_x in [false, true] {
            let start = move |room: egui::Rect| turned(room, rotation, flip_x);
            let label = format!("rotation {rotation}, flip {flip_x}, {ppp} pixels per point");

            // A click zooms in (Alt: out) about the clicked point.
            for out in [false, true] {
                let mut rig = Rig::scaled(ZoomTool::new(options(|o| o.animated_zoom = false)), ppp, free, start);
                let (before, at, device) = (rig.view(), rig.centre() + egui::vec2(80.0, 50.0), rig.device());
                if out {
                    rig.fixture.hold(Modifiers::ALT);
                }
                rig.click(at);
                assert!(pinned(&before, &rig.view(), at), "{label}: the clicked point stays under the pointer (out {out})");
                assert_eq!(rig.device() > device, !out, "{label}: a click zooms {}", if out { "out" } else { "in" });
                assert_ne!(rig.device(), device, "{label}: the click changes the zoom");
            }

            // A scrub of one doubling keeps the press point.
            let mut rig = Rig::scaled(ZoomTool::new(options(|o| (o.animated_zoom, o.scrubby_zoom) = (false, true))), ppp, free, start);
            let (before, at, device) = (rig.view(), rig.centre() + egui::vec2(-70.0, 30.0), rig.device());
            rig.press(at);
            rig.drag_to(at, at + egui::vec2(100.0, 0.0), 5, FRAME);
            rig.release(at + egui::vec2(100.0, 0.0), FRAME);
            assert!(pinned(&before, &rig.view(), at), "{label}: a scrub keeps the press point");
            assert!(rig.device() > device, "{label}: dragging right scrubs the zoom in, got {}", rig.device() / device);

            // A rectangle changes nothing until the release, which centres it and fits it; Alt steps out once.
            for out in [false, true] {
                let mut rig = Rig::scaled(ZoomTool::new(options(|o| (o.animated_zoom, o.scrubby_zoom) = (false, false))), ppp, free, start);
                let (before, centre, device) = (rig.view(), rig.centre(), rig.device());
                let (a, b) = (centre + egui::vec2(-60.0, -40.0), centre + egui::vec2(60.0, 40.0));
                if out {
                    rig.fixture.hold(Modifiers::ALT);
                }
                rig.press(a);
                rig.drag_to(a, b, 6, FRAME);
                assert_eq!(rig.view(), before, "{label}: the rectangle changes no view before the release");
                rig.release(b, FRAME);
                let after = rig.view();
                if out {
                    assert!(rig.device() < device, "{label}: Alt steps the zoom out");
                    assert!(pinned(&before, &after, a), "{label}: stepping out keeps the press point");
                } else {
                    assert!(rig.device() > device, "{label}: the rectangle zooms in");
                    assert!(
                        (after.to_screen(before.to_doc(centre)) - after.rect.center()).length() < 0.5,
                        "{label}: the rectangle's centre is the view centre"
                    );
                }
            }
        }
    }
}

#[trial]
fn a_zoom_rectangle_shows_its_size_in_document_pixels() {
    // The plain view shows 2 points per document pixel, the turned one half a point, a quarter turn round.
    type Start = fn(egui::Rect) -> CanvasView;
    let views: [(Start, [&str; 2]); 2] = [(plain, ["150 px", "60 px"]), (|room| turned(room, 90.0, false), ["600 px", "240 px"])];
    for (start, size) in views {
        let mut rig = Rig::new(ZoomTool::new(options(|o| (o.animated_zoom, o.scrubby_zoom) = (false, false))), start);
        let a = rig.centre() + egui::vec2(-150.0, -60.0);
        let b = a + egui::vec2(300.0, 120.0);
        rig.press(a);
        rig.drag_to(a, b, 6, FRAME);
        assert_eq!(rig.readout(), Some(size.map(str::to_owned).to_vec()), "the rectangle shows its width and height while drawn");
        rig.release(b, FRAME);
        assert_eq!(rig.readout(), None, "the readout ends with the drag");
    }
    // A scrub draws no rectangle, so it has no size to show.
    let mut rig = Rig::new(ZoomTool::new(options(|o| (o.animated_zoom, o.scrubby_zoom) = (false, true))), plain);
    let at = rig.centre();
    rig.press(at);
    rig.drag_to(at, at + egui::vec2(100.0, 0.0), 5, FRAME);
    assert_eq!(rig.readout(), None, "a scrub shows no size");
}

#[trial]
fn a_hand_pan_reports_its_document_distance_and_its_scroll_all_choice() {
    // (Shift at the press, the Scroll All Windows option) and the choice the pans carry.
    let rows = [(false, false, false), (true, false, true), (false, true, true)];
    for (shift, option, expected) in rows {
        let mut rig = Rig::new(HandTool::new(options(|o| (o.scroll_all_windows, o.flick_panning) = (option, true))), plain);
        let (before, c) = (rig.view().center, rig.centre());
        if shift {
            rig.fixture.hold(Modifiers::SHIFT);
        }
        rig.press(c);
        // Shift comes up during the drag; the choice made at the press holds through the drag and its release.
        rig.fixture.hold(Modifiers::NONE);
        let to = c + egui::vec2(120.0, 0.0);
        rig.drag_to(c, to, 8, FRAME);
        let held = rig.view().center;
        rig.release(to, FRAME);
        if expected {
            // The release frame itself does not glide on either: the view stays where the drag left it.
            let moved = rig.view().center - held;
            assert!(moved.hypot() < 1e-9, "a scroll-all release moves nothing (shift {shift}, option {option}): {moved:?}");
        }
        let dragged = rig.pans.borrow().len();
        assert!(dragged > 0, "a drag reports its pans (shift {shift}, option {option})");
        for _ in 0..10 {
            rig.tick(FRAME, Vec::new());
        }
        let pans = rig.pans.borrow().clone();
        if expected {
            // A flick that scrolls all windows does not glide, as in the reference application (photocraft#16007).
            assert_eq!(pans.len(), dragged, "a scroll-all flick does not glide (shift {shift}, option {option})");
        } else {
            assert!(pans.len() > dragged, "the flick glide reports pans too (shift {shift}, option {option})");
        }
        assert!(pans.iter().all(|(_, all)| *all == expected), "scroll all is {expected}: {pans:?}");
        // The pans are document distances: together they are how far the view centre moved, against the pointer.
        let sum = pans.iter().fold(DocVec::ZERO, |sum, (delta, _)| sum + *delta);
        let moved = rig.view().center - before;
        assert!((sum - moved).hypot() < 1e-6, "the pans sum to the centre's move: {sum:?} against {moved:?}");
        assert!(sum.x < 0.0 && sum.y.abs() < 1e-6, "dragging right moves the centre left in document units: {sum:?}");
    }

    // A view at its Overscroll limit (Overscroll is off) cannot move: dragging on outward reports a pan of 0.
    // The view starts 20 units inside the document's left edge, so the drag reaches the limit part way.
    let at_edge = |room: egui::Rect| CanvasView::new(room, Point::new(f64::from(room.width()) / 4.0 + 20.0, 450.0), 2.0);
    let mut rig = Rig::new(HandTool::new(options(|o| o.flick_panning = false)), at_edge);
    let c = rig.centre();
    rig.press(c);
    rig.drag_to(c, c + egui::vec2(240.0, 0.0), 12, FRAME);
    let pans = rig.pans.borrow().clone();
    assert!(pans.iter().any(|(delta, _)| *delta != DocVec::ZERO), "the drag moves the view before it reaches the limit");
    assert_eq!(pans.last().map(|(delta, _)| *delta), Some(DocVec::ZERO), "a drag on past the limit reports no distance: {pans:?}");
    rig.release(c + egui::vec2(240.0, 0.0), FRAME);
}

/// Rotate View Clockwise turns the image clockwise on screen (screen y points down, so the angle grows), and
/// Counterclockwise the other way, in a mirrored view as in a plain one (#4931).
#[trial]
fn the_rotate_commands_step_fifteen_degrees_on_screen_in_a_flipped_view_too() {
    let room = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0));
    let probe = Point::new(700.0, 480.0);
    let angle = |view: &CanvasView| {
        let v = view.to_screen(probe) - view.rect.center();
        f64::from(v.y).atan2(f64::from(v.x)).to_degrees()
    };
    let target = ViewTarget::from(DOCUMENT);
    for flip_x in [false, true] {
        for (command, screen_turn) in [(ViewCommands::RotateClockwise, 15.0), (ViewCommands::RotateCounterclockwise, -15.0)] {
            let before = turned(room, 20.0, flip_x);
            let mut view = before;
            assert!(command.apply(&mut view, &target, None, 1.0, &craft_behavior::ZoomScheme::PHOTOSHOP), "{command:?} turns the view");
            let turned_by = (angle(&view) - angle(&before) + 540.0).rem_euclid(360.0) - 180.0;
            assert!(
                (turned_by - screen_turn).abs() < 0.01,
                "flip {flip_x}: {command:?} turns the image {screen_turn} degrees on screen, got {turned_by}"
            );
        }
    }
}

#[trial]
fn a_rotate_view_drag_follows_the_pointer_in_a_flipped_view_and_shift_steps_fifteen_degrees() {
    let probe = Point::new(700.0, 480.0);
    // The screen angle of the probe about the view's centre, in degrees.
    let angle = |view: &CanvasView| {
        let v = view.to_screen(probe) - view.rect.center();
        f64::from(v.y).atan2(f64::from(v.x)).to_degrees()
    };
    for flip_x in [false, true] {
        let start = move |room: egui::Rect| {
            let mut view = CanvasView::new(room, Point::new(600.0, 450.0), 0.5);
            view.rotation = 20.0;
            view.flip_x = flip_x;
            view
        };
        let mut rig = Rig::new(RotateViewTool::default(), start);
        let (before, c) = (rig.view(), rig.centre());
        let (from, to) = (c + egui::vec2(100.0, 0.0), c + egui::vec2(100.0 * 30f32.to_radians().cos(), 100.0 * 30f32.to_radians().sin()));
        rig.press(from);
        rig.drag_to(from, to, 6, FRAME);
        rig.release(to, FRAME);
        let turned_by = (angle(&rig.view()) - angle(&before) + 540.0).rem_euclid(360.0) - 180.0;
        assert!((turned_by - 30.0).abs() < 0.01, "flip {flip_x}: a 30 degree drag turns the image 30 degrees the pointer's way, got {turned_by}");
    }

    let mut rig = Rig::new(RotateViewTool::default(), |room| CanvasView::new(room, Point::new(600.0, 450.0), 0.5));
    let c = rig.centre();
    let (from, to) = (c + egui::vec2(100.0, 0.0), c + egui::vec2(100.0 * 37f32.to_radians().cos(), 100.0 * 37f32.to_radians().sin()));
    rig.fixture.hold(Modifiers::SHIFT);
    rig.press(from);
    rig.drag_to(from, to, 6, FRAME);
    rig.release(to, FRAME);
    let rotation = rig.view().rotation;
    assert!(rotation != 0.0, "the drag turned the view");
    assert!((rotation - (rotation / 15.0).round() * 15.0).abs() < 1e-6, "Shift lands the angle on 15 degree steps, got {rotation}");
}

/// The button and the key often change between two frames: the release is judged by the modifiers its own event carried,
/// not by the ones held when the pass runs.
#[trial]
fn a_rotate_view_release_steps_by_the_shift_its_button_event_carried() {
    let steps = |rotation: f64| (rotation - (rotation / 15.0).round() * 15.0).abs() < 1e-6;
    let up = |at: Pos2, modifiers: Modifiers| Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers };
    let start = || {
        let rig = Rig::new(RotateViewTool::default(), |room| CanvasView::new(room, Point::new(600.0, 450.0), 0.5));
        let c = rig.centre();
        let turn = 37f32.to_radians();
        (rig, c + egui::vec2(100.0, 0.0), c + egui::vec2(100.0 * turn.cos(), 100.0 * turn.sin()))
    };

    // Shift goes up after the button, in the same frame.
    let (mut rig, from, to) = start();
    rig.fixture.hold(Modifiers::SHIFT);
    rig.press(from);
    rig.drag_to(from, to, 6, FRAME);
    rig.fixture.hold(Modifiers::NONE).frame(vec![up(to, Modifiers::SHIFT), Event::ModifiersChanged(Modifiers::NONE)]).idle(2);
    let rotation = rig.view().rotation;
    assert!(rotation != 0.0 && steps(rotation), "the release keeps the step of the Shift it carried, got {rotation}");

    // The whole drag, the release and Shift going up arrive in one frame: the drag starts in that pass, and the press
    // reports its release in the next one.
    let (mut rig, from, to) = start();
    rig.fixture.hold(Modifiers::SHIFT);
    rig.press(from);
    rig.fixture.hold(Modifiers::NONE).frame(vec![pointer::moved(to), up(to, Modifiers::SHIFT), Event::ModifiersChanged(Modifiers::NONE)]);
    let rotation = rig.view().rotation;
    assert!(rotation != 0.0 && steps(rotation), "the drag's start is stepped, got {rotation}");
    rig.fixture.idle(2);
    let rotation = rig.view().rotation;
    assert!(rotation != 0.0 && steps(rotation), "the late release is stepped, got {rotation}");

    // Shift goes down after the button came up: it is not the release's. The release names Alt, which does nothing to
    // the drag, since the fixture gives a button event without modifiers the held ones.
    let (mut rig, from, to) = start();
    rig.press(from);
    rig.drag_to(from, to, 6, FRAME);
    rig.fixture.hold(Modifiers::SHIFT).frame(vec![up(to, Modifiers::ALT)]).idle(2);
    let rotation = rig.view().rotation;
    assert!(!steps(rotation), "a later Shift does not step the release, got {rotation}");
}

#[trial]
fn a_flicked_hand_release_glides_and_stops_only_when_fast() {
    // Drags 8 passes of `step` points, waits `pause` seconds, releases; returns whether the view kept moving after the
    // release and whether it came to rest.
    let run = |flick: bool, step: f32, pause: f64| {
        let mut rig = Rig::new(HandTool::new(options(|o| o.flick_panning = flick)), plain);
        let c = rig.centre();
        let to = c + egui::vec2(step * 8.0, 0.0);
        rig.press(c);
        rig.drag_to(c, to, 8, FRAME);
        if pause > 0.0 {
            rig.tick(pause, Vec::new());
        }
        rig.release(to, 0.0);
        let at = rig.view().center;
        for _ in 0..5 {
            rig.tick(FRAME, Vec::new());
        }
        let moved = rig.view().center != at;
        for _ in 0..40 {
            rig.tick(0.1, Vec::new());
        }
        let rest = rig.view().center;
        rig.tick(0.1, Vec::new());
        (moved, rig.view().center == rest)
    };
    assert_eq!(run(true, 12.0, 0.0), (true, true), "a fast release glides and decays to a stop");
    assert!(!run(true, 1.6, 0.0).0, "a slow release does not glide");
    assert!(!run(false, 12.0, 0.0).0, "with Flick Panning off a fast release does not glide");
    assert!(!run(true, 12.0, 0.3).0, "the velocity is that of the last moments: a pause before the release gives no glide");
}

#[trial]
fn a_held_zoom_press_zooms_about_its_point_at_a_frame_rate_independent_rate() {
    let held = |dt: f64, animated: bool| {
        let mut rig = Rig::new(ZoomTool::new(options(|o| o.animated_zoom = animated)), |room| turned(room, 0.0, false));
        let (before, at, device) = (rig.view(), rig.centre() + egui::vec2(80.0, 50.0), rig.device());
        rig.press(at);
        for _ in 0..(2.0 / dt).round() as usize {
            rig.tick(dt, Vec::new());
        }
        // The release comes in the pass of the last frame, so both rates end at the same time.
        rig.release(at, 0.0);
        (rig.device() / device, pinned(&before, &rig.view(), at))
    };
    let (slow, slow_pinned) = held(1.0 / 30.0, true);
    let (fast, fast_pinned) = held(1.0 / 120.0, true);
    assert!(slow_pinned && fast_pinned, "the hold zooms about the press point");
    assert!(slow > 1.0, "a hold zooms in: {slow}");
    assert!((slow / fast - 1.0).abs() < 0.03, "the same hold zooms the same at 30 and 120 passes a second: {slow} against {fast}");

    // Animated Zoom off: a hold is one step, as a click.
    let step = |animated: bool| {
        let mut rig = Rig::new(ZoomTool::new(options(|o| o.animated_zoom = animated)), |room| turned(room, 0.0, false));
        let device = rig.device();
        rig.click(rig.centre() + egui::vec2(80.0, 50.0));
        rig.device() / device
    };
    let (still, _) = held(1.0 / 30.0, false);
    assert!((still - step(false)).abs() < 1e-9, "with Animated Zoom off a hold gives one step: {still}");
    assert!(still < slow, "one step is less than a hold's zoom");
    assert!((step(true) - step(false)).abs() < 1e-9, "a quick click steps one rung with or without easing");

    // A drag within the delay scrubs.
    let mut rig = Rig::new(ZoomTool::new(NavigationOptions::default()), |room| turned(room, 0.0, false));
    let (at, device) = (rig.centre(), rig.device());
    rig.press(at);
    rig.drag_to(at, at + egui::vec2(100.0, 0.0), 4, FRAME);
    rig.release(at + egui::vec2(100.0, 0.0), FRAME);
    // The first move, 25 points out, starts the scrub; the other 75 zoom.
    let scrub = ZoomDrag::scrub_zoom(device, 75.0, DOCUMENT, &ZoomScheme::PHOTOSHOP) / device;
    assert!((rig.device() / device - scrub).abs() < 1e-3, "a drag within the delay scrubs: {} against {scrub}", rig.device() / device);
}

#[trial]
fn space_then_shift_turns_the_view_only_where_the_app_asks_for_it() {
    let shift = Mods { shift: true, ..Mods::NONE };
    let cmd_shift = Mods { cmd: true, shift: true, ..Mods::NONE };
    let hand = |momentary: Momentary| {
        let mut momentary = momentary;
        momentary.fired(MomentaryCommands::Hand, FirePhase::Press);
        momentary
    };

    let mut plain = hand(Momentary::new(NavigationOptions::default()));
    assert_eq!(plain.tool(shift, false), Some(MomentaryTool::Hand), "by default Space+Shift pans");

    let mut turning = hand(Momentary::new(NavigationOptions::default()).shift(MomentaryShift::RotateView));
    assert_eq!(turning.tool(Mods::NONE, false), Some(MomentaryTool::Hand), "Space alone pans");
    assert_eq!(turning.tool(shift, false), Some(MomentaryTool::RotateView), "Space then Shift turns the view");
    assert_eq!(turning.tool(Mods::NONE, true), Some(MomentaryTool::RotateView), "a drag keeps its tool when Shift is let go");
    assert_eq!(turning.tool(cmd_shift, false), Some(MomentaryTool::ZoomIn), "Cmd is checked before Shift");
    assert_eq!(turning.tool(Mods { alt: true, shift: true, ..Mods::NONE }, false), Some(MomentaryTool::ZoomOut), "Alt is checked before Shift");

    let mut bound = Momentary::new(NavigationOptions::default());
    bound.fired(MomentaryCommands::RotateView, FirePhase::Press);
    assert_eq!(bound.tool(Mods::NONE, false), Some(MomentaryTool::RotateView), "a bound Rotate View command turns the view");
    assert_eq!(bound.tool(Mods::ALT, false), Some(MomentaryTool::RotateView), "the held command comes first");
}

/// A canvas asks the app for the layers' bounds only in the pass that runs Fit Layers: passes that only show the
/// command enabled never walk the layers.
#[trial]
fn a_canvas_asks_for_the_layer_bounds_only_when_fit_layers_runs() {
    let size = Size::new(4000.0, 3000.0);
    let layers = Rect::new(100.0, 2000.0, 300.0, 2900.0);
    let unshown = CanvasView::new(egui::Rect::NOTHING, Point::new(2000.0, 1500.0), 1.0);
    let (asked, view) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(unshown)));
    let (shown_asked, shown_view) = (Rc::clone(&asked), Rc::clone(&view));
    let mut fixture = Fixture::new(move |ui| {
        let bounds = || {
            shown_asked.set(shown_asked.get() + 1);
            Some(layers)
        };
        let mut held = shown_view.get();
        Canvas::new("Document").document(size).layer_bounds(&bounds).view(Bind::bound(&mut held)).show(ui, |_, _| {});
        shown_view.set(held);
    });
    fixture.settle();
    let canvas = fixture.by_role(Role::CANVAS)[0];
    fixture.click(&canvas).settle();
    assert_eq!(asked.get(), 0, "showing the canvas and its enabled commands asks for no bounds");
    let before = view.get();
    assert!(commands::fire(fixture.ctx(), ViewCommands::FitLayers, FireSource::Menu), "a menu row fires Fit Layers");
    fixture.frame(vec![]);
    assert!(asked.get() > 0, "the pass that runs Fit Layers asks for the bounds");
    assert_ne!(view.get(), before, "and fits them");
    let once = asked.get();
    fixture.idle(3);
    assert_eq!(asked.get(), once, "later passes ask no more");
}
