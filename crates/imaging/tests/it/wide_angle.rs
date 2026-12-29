//! Behaviour of the Adaptive Wide Angle workspace: the Constraint tool, the constraint lines, the context menu, the
//! Add Constraint form and the preview job.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use craft_behavior::PixelSize;
use craft_behavior::kurbo::Point;
use craft_host::{AppInfo, Host, ManualJobs};
use craft_imaging::ui::wide_angle::{
    ConstraintOrientation, PreviewDone, WideAngleConstraint, WideAngleConstraintEdit, WideAngleEvent, WideAngleGeometry, WideAngleOpen,
    WideAngleSession, WideAngleSource, WideAngleWorkspace,
};
use craft_ui::canvas::{PixelRect, RasterSource};
use craft_ui::dialog::{DialogHost, HostedWorkspace, StackDialog as _};
use craft_ui::primitives::Revision;
use craft_ui::runtime::pending::Job;
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, ColorImage, Event, Modifiers, PointerButton, Pos2, Vec2};

const IMAGE: [u32; 2] = [400, 200];

/// The test picture's colour: data, not a theme colour.
const PICTURE: Color32 = Color32::from_gray(0x80);

/// A distance along one axis, in points.
fn along(x: f32, y: f32) -> Vec2 {
    Vec2::X * x + Vec2::Y * y
}

/// A grey picture.
struct Grey(u64);

impl RasterSource for Grey {
    fn size(&self) -> PixelSize {
        PixelSize::new(IMAGE[0], IMAGE[1])
    }

    fn revision(&self) -> Revision {
        Revision::new(self.0)
    }

    fn damage(&self, _: Revision) -> Option<PixelRect> {
        Some(PixelRect::default())
    }

    fn read(&self, _: PixelRect, _: u32, out: &mut ColorImage) {
        out.pixels.fill(PICTURE);
    }
}

/// Straight lines; the corrected preview moves every point down by `SHIFT`.
struct Lines;

const SHIFT: f64 = 10.0;

impl WideAngleGeometry for Lines {
    fn arc(&self, _: &WideAngleSession, a: [f64; 2], b: [f64; 2], segments: usize) -> Vec<Point> {
        (0..=segments)
            .map(|i| {
                let t = i as f64 / segments as f64;
                Point::new(a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t)
            })
            .collect()
    }

    fn corrected(&self, _: &WideAngleSession, at: Point) -> Option<Point> {
        Some(Point::new(at.x, at.y + SHIFT))
    }
}

struct Sources {
    source: Grey,
    corrected: Grey,
    lens: Lines,
}

impl WideAngleSource for Sources {
    fn geometry(&self) -> &dyn WideAngleGeometry {
        &self.lens
    }

    fn source(&self) -> &dyn RasterSource {
        &self.source
    }

    fn corrected(&self) -> Option<&dyn RasterSource> {
        Some(&self.corrected)
    }

    fn preview_job(&self, _: &WideAngleSession) -> Job<PreviewDone, String> {
        Job::new(|_, _| Ok(PreviewDone::new(Duration::from_millis(42))))
    }
}

/// The app's side: the dialog host that owns the workspace.
type App = Rc<RefCell<DialogHost>>;

/// Runs `f` on the workspace the host holds.
fn with_workspace<T>(app: &App, f: impl FnOnce(&WideAngleWorkspace) -> T) -> T {
    let host = app.borrow();
    f(host.get::<HostedWorkspace<WideAngleWorkspace>>().expect("the workspace is open").workspace())
}

fn fixture(constraints: Vec<WideAngleConstraint>) -> (Fixture, App) {
    let session = WideAngleSession::default().with_constraints(constraints);
    let sources = Sources { source: Grey(1), corrected: Grey(2), lens: Lines };
    let workspace = WideAngleWorkspace::new(WideAngleOpen::new(IMAGE, "Layer 1").session(session));
    let app: App = Rc::new(RefCell::new(DialogHost::new()));
    app.borrow_mut().open(HostedWorkspace::new(workspace, Arc::new(sources)));
    let shared = app.clone();
    let mut fixture = Fixture::new(move |ui| shared.borrow_mut().run(ui));
    // The preview job waits here until a trial runs it.
    fixture.host(Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).jobs(Arc::new(ManualJobs::new())).build()));
    fixture.room(along(900.0, 600.0));
    fixture.settle();
    (fixture, app)
}

/// Where the image pixel `at` is on screen: the fitted image is centred in the canvas.
fn screen(fixture: &Fixture, app: &App, at: [f64; 2]) -> Pos2 {
    let canvas = fixture.by_label("Image").map(|target| target.center()).expect("the Image canvas");
    let zoom = (with_workspace(app, WideAngleWorkspace::zoom_percent) / 100.0) as f32;
    canvas + Vec2::new((at[0] - f64::from(IMAGE[0]) / 2.0) as f32 * zoom, (at[1] - f64::from(IMAGE[1]) / 2.0) as f32 * zoom)
}

fn drag(fixture: &mut Fixture, from: Pos2, by: Vec2, modifiers: Modifiers) {
    fixture.hold(modifiers);
    fixture.frame(vec![Event::PointerMoved(from)]);
    fixture.frame(vec![Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers }]);
    fixture.frame(vec![Event::PointerMoved(from + by * 0.5)]);
    fixture.frame(vec![Event::PointerMoved(from + by)]);
    fixture.frame(vec![Event::PointerButton { pos: from + by, button: PointerButton::Primary, pressed: false, modifiers }]);
    fixture.hold(Modifiers::NONE);
    fixture.idle(2);
}

fn constraints(app: &App) -> Vec<WideAngleConstraint> {
    with_workspace(app, |workspace| workspace.session().constraints.clone())
}

/// A refused list leaves the constraints, the Preview check, the step Redo goes to and the queued event.
#[trial]
fn a_refused_list_leaves_the_constraints_and_the_history() {
    let constraint = |y: f64| WideAngleConstraint::from_drag(Point::new(10.0, y), Point::new(90.0, y), true);
    let (mut fixture, app) = fixture(vec![constraint(20.0)]);
    let ctx = fixture.ctx().clone();
    let set = |list: &[(&str, serde_json::Value)]| {
        let list: Vec<_> = list.iter().map(|(field, value)| ((*field).to_owned(), value.clone())).collect();
        app.borrow_mut().get_mut::<HostedWorkspace<WideAngleWorkspace>>().expect("the workspace is open").set_json_fields(&ctx, &list)
    };
    let fields = || app.borrow().get::<HostedWorkspace<WideAngleWorkspace>>().expect("the workspace is open").json_fields();
    let events = || app.borrow_mut().get_mut::<HostedWorkspace<WideAngleWorkspace>>().expect("the workspace is open").take_events();
    let add = |y: f64| ("add", serde_json::to_value(constraint(y)).expect("a constraint is JSON"));
    let yes = serde_json::json!(true);
    assert_eq!(set(&[add(40.0), ("undo", yes.clone())]), Ok(()));
    let before = fields();
    let refused = set(&[("preview", serde_json::json!(false)), add(60.0), ("remove", serde_json::json!(0)), ("noSuchField", yes.clone())]);
    assert!(refused.as_ref().is_err_and(|message| message.contains("noSuchField")), "the unknown field refuses the list: {refused:?}");
    assert_eq!(fields(), before);
    fixture.settle();
    assert_eq!(events(), [WideAngleEvent::Constraints(WideAngleConstraintEdit::Add(constraint(40.0)))]);
    assert_eq!(set(&[("redo", yes)]), Ok(()));
    assert_eq!(constraints(&app), [constraint(20.0), constraint(40.0)], "Redo still brings back the undone constraint");

    // A constraint's index can be written with a zero fraction.
    let turned = serde_json::json!({"index": 1.0, "orientation": ConstraintOrientation::Vertical});
    assert_eq!(set(&[("orient", turned), ("remove", serde_json::json!(0.0))]), Ok(()));
    assert_eq!(constraints(&app).iter().map(|constraint| constraint.orientation).collect::<Vec<_>>(), [ConstraintOrientation::Vertical]);
    assert!(set(&[("remove", serde_json::json!(0.5))]).is_err());
}

#[trial]
fn a_drag_over_six_points_adds_a_constraint_and_shift_aligns_it() {
    let tie = WideAngleConstraint::from_drag(Point::new(0.0, 0.0), Point::new(5.0, 5.0), true);
    assert_eq!(tie.orientation, ConstraintOrientation::Horizontal, "a tie is Horizontal");
    assert_eq!(WideAngleConstraint::from_drag(Point::new(0.0, 0.0), Point::new(-3.0, 9.0), true).orientation, ConstraintOrientation::Vertical);

    let (mut fixture, app) = fixture(Vec::new());
    let from = screen(&fixture, &app, [200.0, 100.0]);
    drag(&mut fixture, from, along(3.0, 0.0), Modifiers::NONE);
    assert!(constraints(&app).is_empty(), "3 points is a click");

    drag(&mut fixture, from, along(60.0, 4.0), Modifiers::NONE);
    drag(&mut fixture, from, along(40.0, 10.0), Modifiers::SHIFT);
    drag(&mut fixture, from, along(10.0, 40.0), Modifiers::SHIFT);
    let orientations: Vec<_> = constraints(&app).iter().map(|c| c.orientation).collect();
    assert_eq!(orientations, [ConstraintOrientation::Free, ConstraintOrientation::Horizontal, ConstraintOrientation::Vertical]);
}

/// The line of a constraint being dragged stands out from the halo under it. Only the house themes are held to it: Pro
/// pins an accent that reads at 2.93 there, on finished lines too.
#[trial]
fn the_constraint_being_drawn_stands_out_from_its_halo_in_the_house_themes() {
    for id in ["craft.artcraft", "craft.legacy", "craft.pro-classic"] {
        let theme = craft_theme::builtins().iter().find(|theme| theme.id.as_str() == id).expect("a built-in theme");
        let (mut fixture, app) = fixture(Vec::new());
        fixture.theme_id(theme.id.clone());
        fixture.settle();
        let from = screen(&fixture, &app, [200.0, 100.0]);
        fixture.frame(vec![Event::PointerMoved(from)]);
        fixture.frame(vec![Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]);
        fixture.frame(vec![Event::PointerMoved(from + along(60.0, 4.0))]);
        let strokes: Vec<Color32> = fixture
            .frame_shapes()
            .into_iter()
            .filter_map(|shape| match shape {
                egui::Shape::Path(path) if !path.closed && path.points.len() > 16 => match path.stroke.color {
                    egui::epaint::ColorMode::Solid(color) => Some(color),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        let [halo, line] = strokes[..] else { panic!("{}: a halo and a line, got {strokes:?}", theme.name) };
        let ratio = craft_theme::contrast_ratio(line.into(), halo.into());
        assert!(ratio >= 3.0, "{}: the line is {ratio:.2} on its halo", theme.name);
    }
}
