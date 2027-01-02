//! Tests of the Vanishing Point workspace: the plane editor's tools and parts, the history and the dialog, over a fake
//! scene and a solid layer.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use craft_behavior::geometry::quad::Homography;
use craft_behavior::kurbo::Point;
use craft_behavior::{EditEvent, PixelSize};
use craft_imaging::ui::vanishing_point::{
    PlaneCheck, PlaneEdge, StampLimits, TornPlane, VanishingPlane, VanishingPointCommand, VanishingPointEvent, VanishingPointOpen,
    VanishingPointSession, VanishingPointSource, VanishingPointWorkspace, VanishingPreviewRequest, VanishingScene, VanishingTool, slide_edge,
};
use craft_imaging::ui::wide_angle::PreviewDone;
use craft_ui::canvas::{PixelRect, RasterSource};
use craft_ui::contract::Job;
use craft_ui::dialog::{DialogHost, DialogResult, FullWindowWorkspace, HostedWorkspace, StackDialog as _};
use craft_ui::primitives::Revision;
use craft_ui::runtime::access::Role;
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Color32, ColorImage, Key, Modifiers, Pos2, Vec2};

use super::momentary_zoom::{self, has_marquee};

/// The layer's size in document pixels.
const LAYER: [u32; 2] = [800, 600];

/// The engine's clone limits, as the app gives them.
const LIMITS: StampLimits = StampLimits::new(4096, 200_000);

/// Half the width and height of the plane the tests draw on screen, in points.
const HALF: Vec2 = Vec2::new(100.0, 50.0);

/// How close two document points count as the same.
const NEAR: f64 = 1e-6;

/// How far an angle may be off, in degrees.
const DEGREES: f64 = 1.5;

/// A scene whose perspective is flat: torn planes are rectangles on the parent's edge, turned by the angle. It has the
/// contract of the app's scene, not its maths. `verdicts` gives each plane's check; planes past them are valid.
struct Flat {
    verdicts: Vec<PlaneCheck>,
}

fn turns(q: &[[f64; 2]; 4]) -> f64 {
    let e = |i: usize| [q[(i + 1) % 4][0] - q[i][0], q[(i + 1) % 4][1] - q[i][1]];
    (0..4).map(|i| e(i)[0] * e((i + 1) % 4)[1] - e(i)[1] * e((i + 1) % 4)[0]).sum()
}

impl VanishingScene for Flat {
    fn normalized(&self, plane: VanishingPlane) -> VanishingPlane {
        let mut q = plane.corners;
        if turns(&q) < 0.0 {
            q = [q[0], q[3], q[2], q[1]];
        }
        let first = (0..4).min_by(|&a, &b| (q[a][0] + q[a][1]).total_cmp(&(q[b][0] + q[b][1]))).unwrap_or(0);
        VanishingPlane::new([q[first], q[(first + 1) % 4], q[(first + 2) % 4], q[(first + 3) % 4]])
    }

    fn resolve(&self, planes: &[VanishingPlane], torn: &[Option<TornPlane>]) -> Vec<VanishingPlane> {
        let mut out: Vec<VanishingPlane> = Vec::new();
        for (i, plane) in planes.iter().enumerate() {
            let Some(t) = torn.get(i).copied().flatten().filter(|t| t.from < i) else {
                out.push(*plane);
                continue;
            };
            let c = out[t.from].corners;
            let e = PlaneEdge::ALL.iter().position(|x| *x == t.edge).unwrap_or(0);
            let (a, b, inward) = (c[e], c[(e + 1) % 4], c[[3, 0, 1, 2][e]]);
            let v = [inward[0] - a[0], inward[1] - a[1]];
            let len = v[0].hypot(v[1]);
            let turn = (t.angle - 90.0).to_radians();
            let o = [-v[0] / len, -v[1] / len];
            let o = [o[0] * turn.cos() - o[1] * turn.sin(), o[0] * turn.sin() + o[1] * turn.cos()];
            let far = |p: [f64; 2]| [p[0] + o[0] * len * t.depth, p[1] + o[1] * len * t.depth];
            let mut corners = [[0.0; 2]; 4];
            corners[e] = far(a);
            corners[(e + 1) % 4] = far(b);
            corners[(e + 2) % 4] = b;
            corners[(e + 3) % 4] = a;
            out.push(VanishingPlane::new(corners));
        }
        out
    }

    fn check(&self, _: &[VanishingPlane], index: usize) -> PlaneCheck {
        self.verdicts.get(index).copied().unwrap_or(PlaneCheck::Valid)
    }

    fn plane_at(&self, planes: &[VanishingPlane], at: [f64; 2]) -> Option<usize> {
        let inside = |q: &[[f64; 2]; 4]| {
            let side = |i: usize| {
                let (a, b) = (q[i], q[(i + 1) % 4]);
                (b[0] - a[0]) * (at[1] - a[1]) - (b[1] - a[1]) * (at[0] - a[0])
            };
            (0..4).all(|i| side(i) >= 0.0) || (0..4).all(|i| side(i) <= 0.0)
        };
        planes.iter().rposition(|p| inside(&p.corners))
    }

    fn frame(&self, planes: &[VanishingPlane], index: usize) -> Option<(Homography, f64, f64)> {
        let p = planes.get(index)?;
        let len = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
        Some((p.homography()?, len(p.corners[0], p.corners[1]), len(p.corners[0], p.corners[3])))
    }

    fn stamp_ring(&self, _: &[VanishingPlane], _: [f64; 2], _: f64) -> Option<Vec<Point>> {
        None
    }

    fn clone_source(&self, planes: &[VanishingPlane], source: [f64; 2], anchor: [f64; 2], at: [f64; 2]) -> Option<[f64; 2]> {
        self.plane_at(planes, source)?;
        Some([source[0] + at[0] - anchor[0], source[1] + at[1] - anchor[1]])
    }
}

/// A solid layer with the scene its planes live in.
struct Layer {
    scene: Flat,
    renders: Arc<AtomicUsize>,
    /// The clipboard holds an image, a copy of the layer.
    clip: bool,
}

impl RasterSource for Layer {
    fn size(&self) -> PixelSize {
        PixelSize::new(LAYER[0], LAYER[1])
    }

    fn revision(&self) -> Revision {
        Revision::new(1)
    }

    fn damage(&self, _: Revision) -> Option<PixelRect> {
        None
    }

    fn read(&self, _: PixelRect, _: u32, out: &mut ColorImage) {
        out.pixels.fill(Color32::from_gray(0x80));
    }
}

impl VanishingPointSource for Layer {
    fn scene(&self) -> &dyn VanishingScene {
        &self.scene
    }

    fn image(&self) -> &dyn RasterSource {
        self
    }

    fn stamp_preview(&self) -> Option<&dyn RasterSource> {
        None
    }

    fn paste(&self) -> Option<&dyn RasterSource> {
        self.clip.then_some(self as &dyn RasterSource)
    }

    fn preview_job(&self, _: &VanishingPreviewRequest) -> Job<PreviewDone, String> {
        self.renders.fetch_add(1, Ordering::Relaxed);
        Job::new(|_, _| Ok(PreviewDone::new(Duration::ZERO)))
    }
}

type Hosted = HostedWorkspace<VanishingPointWorkspace>;

/// What the app keeps of the workspace and what it saw.
struct App {
    host: DialogHost,
    events: Vec<VanishingPointEvent>,
    closed: Option<DialogResult<VanishingPointCommand>>,
    renders: Arc<AtomicUsize>,
    /// Every frame runs its pass twice.
    rerun: bool,
}

/// Runs `f` on the workspace the host holds.
fn with_workspace<T>(app: &Rc<RefCell<App>>, f: impl FnOnce(&VanishingPointWorkspace) -> T) -> T {
    let app = app.borrow();
    f(app.host.get::<Hosted>().expect("the workspace is open").workspace())
}

/// The workspace over `session` with `tool` picked and `verdicts` for the planes, settled.
fn open_with(tool: VanishingTool, session: VanishingPointSession, verdicts: Vec<PlaneCheck>, limits: StampLimits) -> (Fixture, Rc<RefCell<App>>) {
    open_hosted(tool, session, Layer { scene: Flat { verdicts }, renders: Arc::default(), clip: false }, limits, false)
}

/// [`open_with`] over `layer`, with the host holding OK for the app's answer when `held`.
fn open_hosted(tool: VanishingTool, session: VanishingPointSession, layer: Layer, limits: StampLimits, held: bool) -> (Fixture, Rc<RefCell<App>>) {
    let open = VanishingPointOpen::new(LAYER, "Photo", limits).session(session).navigation(momentary_zoom::navigation());
    let mut workspace = VanishingPointWorkspace::new(open);
    workspace.tool(tool);
    let mut host = DialogHost::new();
    let renders = Arc::clone(&layer.renders);
    let hosted = HostedWorkspace::new(workspace, Arc::new(layer));
    host.open(if held { hosted.held_ok() } else { hosted });
    let app = Rc::new(RefCell::new(App { host, events: Vec::new(), closed: None, renders, rerun: false }));
    let shown = Rc::clone(&app);
    let mut fixture = Fixture::new(move |ui| {
        let mut app = shown.borrow_mut();
        if app.rerun && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the trial runs a second pass");
        }
        app.host.run(ui);
        let taken = app.host.get_mut::<Hosted>().map(HostedWorkspace::take_events).unwrap_or_default();
        app.events.extend(taken);
        if let Some(result) = app.host.take::<Hosted>() {
            app.closed = Some(result);
        }
    });
    fixture.room(Vec2::new(1000.0, 900.0));
    fixture.settle();
    (fixture, app)
}

fn open(tool: VanishingTool) -> (Fixture, Rc<RefCell<App>>) {
    open_with(tool, VanishingPointSession::default(), Vec::new(), LIMITS)
}

/// The middle of the canvas, moved by `offset`: the tests lay their planes out in screen points, whatever the zoom.
fn at(fixture: &Fixture, offset: Vec2) -> Pos2 {
    let canvas = fixture.by_role(Role::CANVAS).into_iter().next().expect("the workspace shows a canvas");
    canvas.center() + offset
}

fn click(fixture: &mut Fixture, to: Pos2) {
    fixture.frame(vec![pointer::moved(to)]);
    fixture.frame(vec![pointer::press(to)]);
    fixture.frame(vec![pointer::release(to)]);
    fixture.frame(Vec::new());
}

/// Press at `from`, move to `to` in two steps, release.
fn drag(fixture: &mut Fixture, from: Pos2, to: Pos2) {
    fixture.frame(vec![pointer::moved(from)]);
    fixture.frame(vec![pointer::press(from)]);
    fixture.frame(vec![pointer::moved(from + (to - from) * 0.5)]);
    fixture.frame(vec![pointer::moved(to)]);
    fixture.frame(vec![pointer::release(to)]);
    fixture.frame(Vec::new());
}

/// The plane's corners as screen offsets from the middle of the canvas, clockwise from the top left.
fn corners() -> [Vec2; 4] {
    [Vec2::new(-HALF.x, -HALF.y), Vec2::new(HALF.x, -HALF.y), Vec2::new(HALF.x, HALF.y), Vec2::new(-HALF.x, HALF.y)]
}

/// Click the four corners of the tests' plane.
fn draw_plane(fixture: &mut Fixture) {
    for offset in corners() {
        let to = at(fixture, offset);
        click(fixture, to);
    }
}

fn session(app: &Rc<RefCell<App>>) -> VanishingPointSession {
    with_workspace(app, |workspace| workspace.session().clone())
}

fn near(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).hypot(a[1] - b[1]) < NEAR
}

/// Which kind of change an event reports.
fn phase(event: &VanishingPointEvent) -> &'static str {
    fn of<T>(kind: &'static str, event: &EditEvent<T>) -> &'static str {
        match (kind, event) {
            ("planes", EditEvent::Begin { .. }) => "planes begin",
            ("planes", EditEvent::Update { .. }) => "planes update",
            ("planes", EditEvent::Commit { .. }) => "planes commit",
            ("planes", EditEvent::Cancel { .. }) => "planes cancel",
            ("planes", EditEvent::Set { .. }) => "planes set",
            ("stamp", EditEvent::Begin { .. }) => "stamp begin",
            ("stamp", EditEvent::Commit { .. }) => "stamp commit",
            _ => "other",
        }
    }
    match event {
        VanishingPointEvent::Planes(e) => of("planes", e),
        VanishingPointEvent::Paste(e) => of("paste", e),
        VanishingPointEvent::Stamp(e) => of("stamp", e),
        VanishingPointEvent::Settings(_) | VanishingPointEvent::Refused(_) => "other",
    }
}

fn phases(app: &Rc<RefCell<App>>) -> Vec<&'static str> {
    app.borrow().events.iter().map(phase).collect()
}

#[trial]
fn an_edge_node_slides_along_the_planes_perspective() {
    let (mut fixture, app) = open(VanishingTool::CreatePlane);
    draw_plane(&mut fixture);
    let before = session(&app).planes[0];
    let node = at(&fixture, Vec2::new(0.0, -HALF.y));
    drag(&mut fixture, node, node - Vec2::new(0.0, HALF.y * 0.8));
    let c = session(&app).planes[0].corners;
    assert!(near(c[2], before.corners[2]) && near(c[3], before.corners[3]), "the bottom edge stays: {c:?}");
    let off = |p: [f64; 2], a: [f64; 2], b: [f64; 2]| ((b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])).abs();
    assert!(off(c[0], before.corners[0], before.corners[3]) < 1e-6 && off(c[1], before.corners[1], before.corners[2]) < 1e-6, "{c:?}");
    assert!(c[0][1] < before.corners[0][1], "the edge moved up: {c:?}");
    let seen = phases(&app);
    assert_eq!((seen.get(1).copied(), seen.last().copied()), (Some("planes begin"), Some("planes commit")), "{seen:?}");
    let at_press = before.homography().expect("a valid plane");
    let node = before.edge_nodes()[0];
    let same = slide_edge(&Flat { verdicts: Vec::new() }, &at_press, 0, node).expect("the node's own place");
    assert!(same.corners.iter().zip(before.corners).all(|(a, b)| near(*a, b)), "{same:?}");
}

#[trial]
fn a_command_drag_tears_off_a_plane_and_the_far_edge_sets_depth_or_angle() {
    let (mut fixture, app) = open(VanishingTool::CreatePlane);
    draw_plane(&mut fixture);
    let bottom = at(&fixture, Vec2::new(0.0, HALF.y));
    fixture.hold(Modifiers::COMMAND);
    drag(&mut fixture, bottom, bottom + Vec2::new(0.0, HALF.y * 2.0));
    fixture.hold(Modifiers::NONE);
    let kept = session(&app);
    let Some(t) = kept.torn.get(1).copied().flatten() else { panic!("plane 1 was torn off: {:?}", kept.torn) };
    assert_eq!((t.from, t.edge, t.angle), (0, PlaneEdge::Bottom, 90.0));
    assert!((t.depth - 1.0).abs() < 0.05, "depth {}", t.depth);
    let (selected, tool) = with_workspace(&app, |workspace| (workspace.editor().selected(), workspace.editor().tool()));
    assert_eq!((selected, tool), (Some(1), VanishingTool::EditPlane));
    let seen = phases(&app);
    assert_eq!((seen.get(1).copied(), seen.last().copied()), (Some("planes begin"), Some("planes commit")), "{seen:?}");

    // Alt on the far edge node turns the plane about the edge instead.
    let far = bottom + Vec2::new(0.0, HALF.y * 2.0);
    let turned = bottom + Vec2::new(-HALF.y * 2.0 * std::f32::consts::FRAC_1_SQRT_2, HALF.y * 2.0 * std::f32::consts::FRAC_1_SQRT_2);
    fixture.hold(Modifiers::ALT);
    drag(&mut fixture, far, turned);
    fixture.hold(Modifiers::NONE);
    let Some(t) = session(&app).torn[1] else { panic!("still torn") };
    assert!((t.angle - 135.0).abs() <= DEGREES, "angle {}", t.angle);
}

#[trial]
fn delete_removes_the_plane_and_escape_drops_a_half_plane_first() {
    let drawn_planes = [
        VanishingPlane::new([[300.0, 250.0], [500.0, 250.0], [500.0, 350.0], [300.0, 350.0]]),
        VanishingPlane::new([[0.0; 2]; 4]),
        VanishingPlane::new([[0.0; 2]; 4]),
    ];
    let torn = vec![None, Some(TornPlane::new(0, PlaneEdge::Bottom, 90.0, 1.0)), Some(TornPlane::new(1, PlaneEdge::Bottom, 90.0, 1.0))];
    let planes = Flat { verdicts: Vec::new() }.resolve(&drawn_planes, &torn);
    let mut kept = VanishingPointSession::default();
    kept.planes.clone_from(&planes);
    kept.torn.clone_from(&torn);
    let (mut fixture, app) = open_with(VanishingTool::EditPlane, kept, Vec::new(), LIMITS);
    // Select the first plane by clicking inside it: it holds the layer's middle, which the fitted view shows at the
    // canvas's middle whatever zoom fits the canvas.
    let inside_first_plane = at(&fixture, Vec2::ZERO);
    click(&mut fixture, inside_first_plane);
    assert_eq!(with_workspace(&app, |workspace| workspace.editor().selected()), Some(0));
    fixture.key(Key::Delete, Modifiers::NONE).settle();
    let after = session(&app);
    assert_eq!(after.planes, planes[1..], "the children keep their place");
    assert_eq!(
        after.torn,
        [None, torn[2].map(|child| TornPlane::new(0, child.edge, child.angle, child.depth))],
        "the child is drawn, its child follows it"
    );
    assert_eq!(with_workspace(&app, |workspace| workspace.editor().selected()), None);

    // Escape: the half plane first, then the dialog's Cancel.
    let (mut fixture, app) = open(VanishingTool::CreatePlane);
    for offset in &corners()[..2] {
        let to = at(&fixture, *offset);
        click(&mut fixture, to);
    }
    assert_eq!(with_workspace(&app, |workspace| workspace.editor().pending().len()), 2);
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(
        with_workspace(&app, |workspace| workspace.editor().pending().is_empty()) && app.borrow().closed.is_none(),
        "Escape drops the corners and keeps the dialog"
    );
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(app.borrow().closed, Some(DialogResult::Cancel), "with nothing pending Escape cancels");
}

// The app holds OK to run the command itself (a background job it may give back): a click on OK files the command
// and keeps the workspace open until the app answers, and the accepted answer closes it with that command.
#[trial]
fn a_held_ok_click_files_the_command_for_the_app() {
    let layer = Layer { scene: Flat { verdicts: Vec::new() }, renders: Arc::default(), clip: false };
    let (mut fixture, app) = open_hosted(VanishingTool::CreatePlane, VanishingPointSession::default(), layer, LIMITS, true);
    draw_plane(&mut fixture);
    let ok = fixture.by_label("OK").expect("the OK button");
    fixture.click(&ok).idle(4);
    let filed = app.borrow_mut().host.get_mut::<Hosted>().and_then(HostedWorkspace::take_ok);
    assert_eq!(filed.map(|command| command.planes.len()), Some(1), "OK files the command with the drawn plane");
    assert!(app.borrow().closed.is_none(), "the workspace waits for the app's answer");
    let ok = fixture.by_label("OK").expect("the OK button");
    assert!(fixture.tree().is_disabled_key(ok.node), "OK waits disabled for the app's answer");

    if let Some(hosted) = app.borrow_mut().host.get_mut::<Hosted>() {
        hosted.answer_ok(Ok(()));
    }
    fixture.idle(4);
    let closed = app.borrow_mut().closed.take();
    assert!(matches!(closed, Some(DialogResult::Ok(command)) if command.planes.len() == 1), "the accepted OK closes it with the command");
}

/// The first four corners of the planes the command trial writes: a drawn plane, and a plane torn off its bottom edge.
fn drawn_and_torn() -> serde_json::Value {
    serde_json::json!([
        {"corners": [[100.0, 50.0], [300.0, 50.0], [300.0, 100.0], [100.0, 100.0]]},
        {"from": 0, "edge": "bottom", "angle": 90.0, "depth": 1.0},
    ])
}

/// Sets `list` on the hosted workspace, as `ui.dialog.set` does.
fn set_list(fixture: &Fixture, app: &Rc<RefCell<App>>, list: &[(&str, serde_json::Value)]) -> Result<(), String> {
    let list: Vec<_> = list.iter().map(|(field, value)| ((*field).to_owned(), value.clone())).collect();
    app.borrow_mut().host.get_mut::<Hosted>().expect("the workspace is open").set_json_fields(fixture.ctx(), &list)
}

/// A refused list leaves the planes, the selected plane, the tool, the settings, the step Redo goes to and the queued
/// event.
#[trial]
fn a_refused_list_leaves_the_planes_and_the_history() {
    let (mut fixture, app) = open(VanishingTool::EditPlane);
    let info = craft_host::AppInfo { id: "trial", name: "Trial", version: "0" };
    fixture.host(Arc::new(craft_host::Host::builder(info).jobs(Arc::new(craft_host::InlineJobs)).build()));
    let stroke =
        serde_json::json!([{"source": [110.0, 60.0], "points": [[120.0, 70.0], [130.0, 80.0]], "size": 50.0, "hardness": 25.0, "opacity": 75.0}]);
    assert_eq!(set_list(&fixture, &app, &[("clone", stroke)]), Ok(()));
    let plane = |right: f64| serde_json::json!([{"corners": [[100.0, 50.0], [right, 50.0], [right, 100.0], [100.0, 100.0]]}]);
    assert_eq!(set_list(&fixture, &app, &[("planes", plane(300.0)), ("planes", plane(400.0))]), Ok(()));
    fixture.settle();
    let undone = session(&app);
    fixture.key(Key::Z, Modifiers::COMMAND).settle();
    assert_ne!(session(&app), undone);
    app.borrow_mut().events.clear();
    assert_eq!(set_list(&fixture, &app, &[("newLayer", serde_json::json!(true))]), Ok(()));
    let settings = with_workspace(&app, |workspace| *workspace.settings());

    let state = || (app.borrow().host.get::<Hosted>().expect("the workspace is open").json_fields(), session(&app));
    let before = state();
    let renders = app.borrow().renders.load(Ordering::Relaxed);
    assert!(renders > 0, "the clone stroke requested a preview");
    let list = [
        ("tool", serde_json::json!("stamp")),
        ("newLayer", serde_json::json!(false)),
        ("planes", drawn_and_torn()),
        ("select", serde_json::json!(null)),
        ("noSuchField", serde_json::json!(1)),
    ];
    let refused = set_list(&fixture, &app, &list);
    assert!(refused.as_ref().is_err_and(|message| message.contains("noSuchField")), "the unknown field refuses the list: {refused:?}");
    assert_eq!(state(), before);
    fixture.settle();
    assert_eq!(app.borrow().events, [VanishingPointEvent::Settings(settings)]);
    assert_eq!(app.borrow().renders.load(Ordering::Relaxed), renders, "the refused list requests no preview render");
    fixture.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT).settle();
    assert_eq!(session(&app), undone, "Redo still brings back the undone planes");
}

/// Corners clicked with Create Plane and a node's drag go on through a refused list that dropped them.
#[trial]
fn a_refused_list_leaves_the_pending_corners_and_a_drag() {
    let (mut fixture, app) = open(VanishingTool::CreatePlane);
    let unknown = ("noSuchField", serde_json::json!(1));
    for (i, offset) in corners().into_iter().enumerate() {
        if i == 2 {
            app.borrow_mut().events.clear();
            assert_eq!(set_list(&fixture, &app, &[("newLayer", serde_json::json!(true))]), Ok(()));
            let settings = with_workspace(&app, |workspace| *workspace.settings());
            assert!(set_list(&fixture, &app, &[("tool", serde_json::json!("edit")), unknown.clone()]).is_err());
            fixture.idle(1);
            assert_eq!(app.borrow().events, [VanishingPointEvent::Settings(settings)]);
        }
        let to = at(&fixture, offset);
        click(&mut fixture, to);
    }
    let drawn = session(&app);
    assert_eq!(drawn.planes.len(), 1, "the fourth corner closes the plane");
    app.borrow_mut().events.clear();

    let node = at(&fixture, Vec2::new(0.0, -HALF.y));
    let to = node - Vec2::new(0.0, HALF.y * 0.8);
    fixture.frame(vec![pointer::moved(node)]);
    fixture.frame(vec![pointer::press(node)]);
    fixture.frame(vec![pointer::moved(node + (to - node) * 0.5)]);
    assert!(set_list(&fixture, &app, &[("planes", serde_json::json!([])), unknown]).is_err());
    fixture.frame(vec![pointer::moved(to)]);
    fixture.frame(vec![pointer::release(to)]);
    fixture.idle(1);
    let seen = phases(&app);
    assert_eq!((seen.first().copied(), seen.last().copied()), (Some("planes begin"), Some("planes commit")), "{seen:?}");
    assert!(seen.iter().all(|phase| !["planes cancel", "planes set"].contains(phase)), "{seen:?}");
    assert!(session(&app).planes[0].corners[0][1] < drawn.planes[0].corners[0][1], "the edge moved up");
}

/// A tool set during a stamp stroke cancels the stroke as the strip does, and a list refused after it leaves the stroke
/// canceled: the session is the one from before the press, and the app hears of one cancel.
#[trial]
fn a_tool_set_during_a_stroke_cancels_it() {
    for refused in [false, true] {
        let (mut fixture, app) = open(VanishingTool::CreatePlane);
        let info = craft_host::AppInfo { id: "trial", name: "Trial", version: "0" };
        fixture.host(Arc::new(craft_host::Host::builder(info).jobs(Arc::new(craft_host::InlineJobs)).build()));
        draw_plane(&mut fixture);
        let source = session(&app).planes[0].corners[0];
        assert_eq!(set_list(&fixture, &app, &[("tool", serde_json::json!("stamp")), ("source", serde_json::json!(source))]), Ok(()));
        fixture.settle();
        let before = session(&app);
        app.borrow_mut().events.clear();

        let from = at(&fixture, Vec2::ZERO);
        let to = from + Vec2::new(HALF.x * 0.5, 0.0);
        fixture.frame(vec![pointer::moved(from)]);
        fixture.frame(vec![pointer::press(from)]);
        fixture.frame(vec![pointer::moved(from + (to - from) * 0.5)]);
        assert_eq!(session(&app).strokes.len(), 1, "the press starts a stroke");
        let mut list = vec![("tool", serde_json::json!("edit"))];
        if refused {
            list.push(("noSuchField", serde_json::json!(1)));
        }
        assert_eq!(set_list(&fixture, &app, &list).is_err(), refused);
        fixture.frame(vec![pointer::moved(to)]);
        fixture.frame(vec![pointer::release(to)]);
        fixture.idle(1);

        assert_eq!(session(&app), before);
        let cancels = |event: &VanishingPointEvent| matches!(event, VanishingPointEvent::Stamp(EditEvent::Cancel { .. }));
        assert_eq!(app.borrow().events.iter().filter(|event| cancels(event)).count(), 1);
        assert!(!phases(&app).contains(&"stamp commit"));
        let tool = with_workspace(&app, |workspace| workspace.editor().tool());
        assert_eq!(tool, if refused { VanishingTool::Stamp } else { VanishingTool::EditPlane });
    }
}

/// A tool set while Cmd+Space drags a zoom rectangle ends that drag, though the canvas keeps the momentary Zoom.
#[trial]
fn a_tool_set_during_a_momentary_zoom_drag_removes_its_marquee() {
    let (mut fixture, app) = open(VanishingTool::EditPlane);
    // A click focuses the canvas; with no plane under it the editor records nothing.
    let point = at(&fixture, Vec2::new(-40.0, -25.0));
    click(&mut fixture, point);
    fixture.settle();

    let rect = momentary_zoom::drag(&mut fixture, point);
    assert_eq!(set_list(&fixture, &app, &[("tool", serde_json::json!("create"))]), Ok(()));
    assert!(!has_marquee(&fixture.frame_shapes(), rect), "the ended drag draws no marquee while its key is held");
}

/// Escape in a number field of the bar gives the workspace the number from before the edit. So does deleting the text as the
/// field loses the focus.
#[trial]
fn a_canceled_number_of_the_bar_comes_back_in_the_workspace() {
    for (tool, name, pointer, start, typed, kept) in [
        (VanishingTool::EditPlane, "Grid Size", "/gridSize", 64.0, "80", 80.0),
        (VanishingTool::EditPlane, "Width", "/pasteWidth", 0.5, "75", 0.75),
        (VanishingTool::Stamp, "Diameter", "/stamp/diameter", 64.0, "80", 80.0),
    ] {
        for ending in [vec![Key::Escape], vec![Key::Backspace, Key::Tab]] {
            let case = format!("{name}, ended with {ending:?}");
            let layer = Layer { scene: Flat { verdicts: Vec::new() }, renders: Arc::default(), clip: true };
            let (mut fixture, app) = open_hosted(tool, VanishingPointSession::default(), layer, LIMITS, false);
            let fields = [
                ("paste", serde_json::json!(true)),
                ("pasteWidth", serde_json::json!(0.5)),
                ("gridSize", serde_json::json!(64.0)),
                ("stamp", serde_json::json!({"diameter": 64.0})),
            ];
            assert_eq!(set_list(&fixture, &app, &fields), Ok(()), "{case}: the workspace takes the numbers");
            fixture.settle();
            let now = || {
                let app = app.borrow();
                let fields = app.host.get::<Hosted>().expect("the workspace is open").json_fields().expect("the fields of the workspace");
                fields.pointer(pointer).and_then(serde_json::Value::as_f64)
            };
            assert_eq!(now(), Some(start), "{case}: the start");
            let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|field| fixture.tree().name_of(field.node) == Some(name));
            fixture.click(&field.expect("the number field")).settle();
            fixture.key(Key::A, Modifiers::COMMAND).type_text(typed).settle();
            assert_eq!(now(), Some(kept), "{case}: the typed number applies");
            fixture.key(Key::A, Modifiers::COMMAND);
            fixture.frame(ending.iter().map(|&key| key_press(key, Modifiers::NONE)).collect()).settle();
            assert_eq!(now(), Some(start), "{case}");
        }
    }
}

#[trial]
fn the_command_writes_and_reads_the_engines_planes_and_strokes() {
    let (mut fixture, app) = open(VanishingTool::EditPlane);
    let layer = Layer { scene: Flat { verdicts: Vec::new() }, renders: Arc::default(), clip: false };
    let ctx = fixture.ctx().clone();
    let set = |field: &str, value: serde_json::Value| {
        let mut app = app.borrow_mut();
        let workspace = app.host.get_mut::<Hosted>().expect("the workspace is open").workspace_mut();
        workspace.set_json_field(&ctx, &layer, field, value)
    };

    assert_eq!(set("planes", drawn_and_torn()), Ok(()));
    let stroke =
        serde_json::json!([{"source": [10.0, 10.0], "points": [[20.0, 20.0], [30.0, 30.0]], "size": 50.0, "hardness": 25.0, "opacity": 75.0}]);
    assert_eq!(set("clone", stroke), Ok(()));
    assert_eq!(set("paste", serde_json::json!(true)), Ok(()));

    // Reading `planes` refuses a torn plane whose `from` is not below its own index, and a depth outside (0, 1000].
    let refused = [
        serde_json::json!([{"from": 0}]),
        serde_json::json!([{"corners": [[0, 0], [1, 0], [1, 1], [0, 1]]}, {"from": 1}]),
        serde_json::json!([{"corners": [[0, 0], [1, 0], [1, 1], [0, 1]]}, {"from": 0, "depth": 0.0}]),
        serde_json::json!([{"corners": [[0, 0], [1, 0], [1, 1], [0, 1]]}, {"from": 0, "depth": 1000.5}]),
    ];
    for planes in refused {
        assert!(set("planes", planes.clone()).is_err(), "{planes} is refused");
    }
    assert_eq!(with_workspace(&app, |workspace| workspace.session().planes.len()), 2, "a refused write changes nothing");
    // A plane's index can be written with a zero fraction.
    let mut planes = drawn_and_torn();
    planes[1]["from"] = serde_json::json!(0.0);
    assert_eq!(set("planes", planes), Ok(()));
    assert_eq!(set("select", serde_json::json!(0.0)), Ok(()));
    assert_eq!(set("select", serde_json::json!(1.0)), Ok(()));
    assert!(set("select", serde_json::json!(0.5)).is_err());
    assert!(set("select", serde_json::json!(2.0)).is_err());
    assert_eq!(with_workspace(&app, |workspace| workspace.editor().selected()), Some(1));

    let written = with_workspace(&app, |workspace| (workspace.command(false), workspace.command(true)));
    let without_clipboard = serde_json::to_value(&written.0).expect("the command serialises");
    assert_eq!(without_clipboard["planes"][0], serde_json::json!({"corners": [[100.0, 50.0], [300.0, 50.0], [300.0, 100.0], [100.0, 100.0]]}));
    assert_eq!(without_clipboard["planes"][1], serde_json::json!({"from": 0, "edge": "bottom", "angle": 90.0, "depth": 1.0}));
    assert_eq!(without_clipboard["clone"][0]["hardness"], 25.0, "hardness is in percent");
    assert_eq!(without_clipboard["clone"][0]["opacity"], 75.0, "opacity is in percent");
    assert!(without_clipboard.get("paste").is_none(), "Paste on without a clipboard image pastes nothing: {without_clipboard}");
    assert!(without_clipboard.get("newLayer").is_none(), "New Layer is written only when on");
    let with_clipboard = serde_json::to_value(&written.1).expect("the command serialises");
    assert_eq!(with_clipboard["paste"][0]["plane"], 1, "the paste lands on the selected plane, which `planes` left on the last one");

    // The setting reaches the app once, though the frame runs its pass twice.
    fixture.frame(Vec::new());
    assert_eq!(set("newLayer", serde_json::json!(true)), Ok(()));
    {
        let mut app = app.borrow_mut();
        app.events.clear();
        app.rerun = true;
    }
    fixture.frame(Vec::new());
    assert_eq!(fixture.passes(), 2, "the frame ran a second pass");
    let settings = app.borrow().events.iter().filter(|event| matches!(event, VanishingPointEvent::Settings(_))).count();
    assert_eq!(settings, 1, "the first pass reports the queued setting, the second pass has none");
    assert!(with_workspace(&app, |workspace| workspace.settings().new_layer));
}
