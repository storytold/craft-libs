//! H held before the mouse enters the temporary overview without editing the document.
use craft_behavior::CanvasView;
use craft_behavior::kurbo::{Point, Size};
use craft_ui::canvas::{Canvas, HandTool, NavigationOptions, ToolHost, ViewCommands, ViewRequest, tool_pass};
use craft_ui::contract::ShowContainer as _;
use craft_ui::runtime::commands::{self, FireSource};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Event, Modifiers};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

fn key(key: egui::Key, pressed: bool) -> Event {
    Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }
}

struct Rig {
    fixture: Fixture,
    view: Rc<Cell<Option<CanvasView>>>,
    hand: Rc<RefCell<HandTool>>,
    request: Rc<Cell<Option<ViewRequest>>>,
}
impl Rig {
    fn new(zoom: f64, rotation: f64) -> Self {
        Self::with_navigation(zoom, rotation, NavigationOptions::default())
    }

    fn with_navigation(zoom: f64, rotation: f64, navigation: NavigationOptions) -> Self {
        let view = Rc::new(Cell::new(None::<CanvasView>));
        let hand = Rc::new(RefCell::new(HandTool::new(navigation)));
        let request = Rc::new(Cell::new(None::<ViewRequest>));
        let (shown_view, shown_hand, asked) = (view.clone(), hand.clone(), request.clone());
        let mut fixture = Fixture::new(move |ui| {
            let room = ui.available_rect_before_wrap();
            let current = shown_view.get().unwrap_or_else(|| CanvasView::new(room, Point::new(1500.0, 1000.0), zoom).rotation(rotation));
            let mut response = None;
            let request = asked.get();
            let shown = Canvas::new("Overview document")
                .document(Size::new(3000.0, 2000.0))
                .view(current)
                .navigation(navigation)
                .queued(request.as_slice())
                .show(ui, |ui, body| {
                    if let Some(pass) = tool_pass(&body.env) {
                        response = Some(ToolHost::new().run(ui, &pass, &mut *shown_hand.borrow_mut()));
                    }
                });
            shown_view.set(Some(response.and_then(|r| r.view).or(shown.output.view).unwrap_or(current)));
        });
        fixture.record_paint().settle();
        Self { fixture, view, hand, request }
    }
    fn view(&self) -> CanvasView {
        self.view.get().expect("canvas shown")
    }
    fn press(&mut self, at: egui::Pos2, h: bool) {
        self.fixture.frame(vec![pointer::moved(at)]);
        if h {
            self.fixture.frame(vec![key(egui::Key::H, true)]);
        }
        self.fixture.frame_held(vec![pointer::press(at)]);
    }
}

#[trial]
fn h_before_mouse_fits_then_release_restores_zoom_and_center() {
    for angle in [0.0, 30.0, 90.0] {
        let mut rig = Rig::new(1.0, angle);
        let before = rig.view();
        rig.press(before.rect.center(), true);
        assert!(rig.view().zoom < before.zoom, "H then mouse must enter overview");
        assert_eq!(rig.view().rotation, angle);
        rig.fixture.frame(vec![pointer::release(before.rect.center())]);
        assert_eq!(rig.view().zoom, before.zoom);
        assert!((rig.view().center - before.center).hypot() < 1.0);
    }
}

#[trial]
fn wheel_during_overview_keeps_the_captured_view_and_release_target() {
    let mut rig = Rig::new(1.0, 0.0);
    let original = rig.view();
    let at = original.rect.center();
    rig.press(at, true);
    let fitted = rig.hand.borrow().birds_eye_view().expect("overview captured").fitted();
    let notch = || Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, 60.0),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::COMMAND,
        source: egui::MouseWheelSource::Wheel,
    };
    rig.fixture.frame_held(vec![notch()]);
    assert_eq!(rig.view().zoom, fitted.zoom, "the first wheel share must not zoom the fitted view");
    assert!((rig.view().center - fitted.center).hypot() < 0.01);
    rig.fixture.frame(vec![key(egui::Key::H, false)]);
    let target = at + egui::vec2(100.0, 0.0);
    rig.fixture.frame_held(vec![pointer::moved(target), notch()]);
    assert_eq!(rig.view().zoom, fitted.zoom, "releasing H does not end the mouse gesture");
    rig.fixture.frame(vec![pointer::release(target)]);
    assert_eq!(rig.view().zoom, original.zoom);
    assert!((rig.view().center.x - original.center.x - 100.0 / fitted.zoom).abs() < 1.0);
    rig.fixture.frame(vec![notch()]);
    assert!(rig.view().zoom > original.zoom, "wheel navigation returns after release");
}

#[trial]
fn view_commands_during_overview_keep_the_captured_rotation() {
    let mut rig = Rig::new(1.0, 0.4);
    let original = rig.view();
    let at = original.rect.center();
    rig.press(at, true);

    let reset = ViewCommands::ResetRotation;
    rig.request.set(Some(ViewRequest::Place(reset)));
    rig.fixture.frame_held(vec![]);
    rig.request.set(None);
    assert_eq!(rig.view().rotation, original.rotation);
    assert!(!commands::fire(rig.fixture.ctx(), reset, FireSource::Menu));

    rig.fixture.frame(vec![pointer::release(at)]);
    assert_eq!(rig.view().rotation, original.rotation);
    assert_eq!(rig.view().zoom, original.zoom);
    rig.fixture.frame(vec![]);
    assert!(commands::fire(rig.fixture.ctx(), reset, FireSource::Menu));
    rig.fixture.frame(vec![]);
    assert_eq!(rig.view().rotation, 0.0);
}

#[trial]
fn cancelling_overview_releases_wheel_navigation() {
    let mut rig = Rig::new(1.0, 0.0);
    let at = rig.view().rect.center();
    rig.press(at, true);
    rig.fixture.frame(vec![key(egui::Key::Escape, true)]);
    let fitted = rig.view();
    rig.fixture.frame(vec![Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, 60.0),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::COMMAND,
        source: egui::MouseWheelSource::Wheel,
    }]);
    assert!(rig.view().zoom > fitted.zoom, "cancel ends the wheel claim");
}

#[trial]
fn mouse_before_h_and_below_fit_are_plain_pan() {
    for (zoom, h) in [(1.0, false), (0.05, true)] {
        let mut rig = Rig::new(zoom, 0.0);
        let before = rig.view();
        let at = before.rect.center();
        rig.press(at, h);
        if !h {
            rig.fixture.frame(vec![key(egui::Key::H, true)]);
        }
        rig.fixture.frame(vec![pointer::moved(at + egui::vec2(30.0, 0.0))]);
        assert_eq!(rig.view().zoom, before.zoom);
        rig.fixture.frame(vec![pointer::release(at + egui::vec2(30.0, 0.0))]);
    }
}

#[trial]
fn below_fit_can_show_a_frameless_overview_then_restore_at_the_fitted_displacement() {
    let mut navigation = NavigationOptions::default();
    navigation.birds_eye_below_fit = true;
    for overscroll in [false, true] {
        navigation.overscroll = overscroll;
        for rotation in [0.0, 30.0] {
            for delta in [egui::Vec2::ZERO, egui::vec2(100.0, 25.0)] {
                let mut rig = Rig::with_navigation(0.05, rotation, navigation);
                let before = rig.view();
                let at = before.rect.center() + egui::vec2(33.0, -17.0);
                rig.press(at, true);
                let overview = rig.hand.borrow().birds_eye_view().expect("below-Fit overview captured");
                let fit = overview.fitted();
                assert!(fit.zoom > before.zoom);
                assert_eq!(rig.view().zoom, fit.zoom);
                assert!(!overview.shows_frame());
                let target = at + delta;
                rig.fixture.frame_held(vec![pointer::moved(target)]);
                assert_eq!(rig.view().zoom, fit.zoom);
                rig.fixture.frame(vec![pointer::release(target)]);
                assert!(rig.hand.borrow().birds_eye_view().is_none());
                assert_eq!(rig.view().zoom, before.zoom);
                assert_eq!(rig.view().rotation, before.rotation);
                // Canvas centers an entirely visible document with Overscroll off.
                let expected = if overscroll { fit.to_doc(fit.to_screen(before.center) + delta) } else { before.center };
                assert!(
                    (rig.view().center - expected).hypot() < 0.01,
                    "Overscroll {overscroll}, rotation {rotation}, drag {delta:?} restored {:?} instead of {expected:?}",
                    rig.view().center
                );
            }
        }
    }
}

#[trial]
fn at_fit_still_pans_normally_with_below_fit_overview_enabled() {
    let mut above = Rig::new(1.0, 0.0);
    let at = above.view().rect.center();
    above.press(at, true);
    let fit = above.hand.borrow().birds_eye_view().expect("Fit captured from above").fitted();
    let mut navigation = NavigationOptions::default();
    navigation.birds_eye_below_fit = true;
    navigation.overscroll = true;
    for zoom in [fit.zoom, f64::from(fit.zoom as f32)] {
        let mut rig = Rig::with_navigation(zoom, 0.0, navigation);
        let before = rig.view();
        let at = before.rect.center();
        rig.press(at, true);
        assert!(rig.hand.borrow().birds_eye_view().is_none(), "no overview at Fit zoom {zoom}");
        let target = at + egui::vec2(30.0, 0.0);
        rig.fixture.frame_held(vec![pointer::moved(target)]);
        assert_eq!(rig.view().zoom, before.zoom);
        assert!((rig.view().center.x - (before.center.x - 30.0 / before.zoom)).abs() < 1.0);
        rig.fixture.frame(vec![pointer::release(target)]);
    }
}

#[trial]
fn frame_follows_pointer_unclamped_and_early_h_release_waits_for_mouse() {
    for zoom in [1.0, 2.0] {
        let mut rig = Rig::new(zoom, 0.0);
        let before = rig.view();
        let at = before.rect.center();
        rig.press(at, true);
        let captured = rig.hand.borrow().birds_eye_view().expect("overview captured");
        let frame = captured.frame();
        assert!((f64::from((frame[1] - frame[0]).length()) - f64::from(before.rect.width()) * captured.fitted().zoom / zoom).abs() < 0.01);
        rig.fixture.frame(vec![key(egui::Key::H, false)]);
        assert!(rig.hand.borrow().birds_eye_view().is_some(), "H release alone keeps overview");
        let to = at + egui::vec2(100.0, 0.0);
        rig.fixture.frame_held(vec![pointer::moved(to)]);
        let moved = rig.hand.borrow().birds_eye_view().expect("mouse still owns overview");
        assert!((moved.center() - captured.center() - egui::vec2(100.0, 0.0)).length() < 0.01);
        assert_eq!(rig.view().zoom, captured.fitted().zoom);
        rig.fixture.frame(vec![pointer::release(to)]);
        assert!(rig.hand.borrow().birds_eye_view().is_none());
        assert_eq!(rig.view().zoom, zoom);
        assert!((rig.view().center.x - before.center.x - 100.0 / captured.fitted().zoom).abs() < 1.0);
    }
    let mut rig = Rig::new(1.0, 0.0);
    let at = rig.view().rect.center();
    rig.press(at, true);
    let to = at + egui::vec2(2000.0, 1200.0);
    rig.fixture.frame_held(vec![pointer::moved(to)]);
    let overview = rig.hand.borrow().birds_eye_view().expect("outside drag keeps overview");
    assert!((overview.center() - to).length() < 0.01, "frame is not clamped to image or canvas");
}

#[trial]
fn escape_keeps_fit_and_frame_keeps_rotation_and_pointer_fraction() {
    for rotation in [0.0, 30.0, 90.0] {
        let mut rig = Rig::new(2.0, rotation);
        let before = rig.view();
        let at = before.rect.min + before.rect.size() * 0.2;
        rig.press(at, true);
        let overview = rig.hand.borrow().birds_eye_view().expect("overview active");
        let frame = overview.frame();
        let expected = overview.fitted().map_vec(craft_behavior::kurbo::Vec2::new(f64::from(before.rect.width()) / (2.0 * before.zoom), 0.0));
        assert!((frame[1] - frame[0] - expected * 2.0).length() < 0.01, "frame turns with view");
        if rotation == 0.0 {
            assert!((at - frame[0] - (frame[2] - frame[0]) * 0.2).length() < 0.01, "pointer retains its relative position");
        }
        rig.fixture.frame(vec![key(egui::Key::Escape, true)]);
        assert!(rig.hand.borrow().birds_eye_view().is_none());
        assert_eq!(rig.view().zoom, overview.fitted().zoom);
        assert_eq!(rig.view().rotation, rotation);
        rig.fixture.frame(vec![pointer::release(at)]);
        assert_eq!(rig.view().zoom, overview.fitted().zoom);
    }
}

#[trial]
fn invalid_overview_geometry_is_rejected() {
    use craft_ui::canvas::BirdsEyeView;
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0));
    let original = CanvasView::new(rect, Point::new(1500.0, 1000.0), 1.0);
    let mut fitted = original;
    fitted.zoom = 0.3;
    for zoom in [0.0, -1.0, f64::NAN, f64::INFINITY, 0.3] {
        let mut invalid = original;
        invalid.zoom = zoom;
        assert!(BirdsEyeView::new(invalid, fitted, rect.center()).is_none());
    }
}

#[trial]
#[ignore]
fn render_birds_eye_overview_offscreen() {
    use craft_ui::testing::snapshot::Renderer;
    let directory = std::env::var_os("CRAFT_OVERVIEW_SNAPSHOT_DIR").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
    std::fs::create_dir_all(&directory).expect("snapshot directory");
    let mut renderer = Renderer::new();
    for angle in [0.0, 30.0] {
        let mut rig = Rig::new(1.0, angle);
        let at = rig.view().rect.center();
        rig.press(at, true);
        let paint = rig.fixture.take_paint().expect("recorded paint");
        let image = renderer.render(rig.fixture.ctx(), paint).expect("render overview");
        image.save(directory.join(format!("overview-{angle}.png"))).expect("save overview");
        renderer.finish();
    }
}
