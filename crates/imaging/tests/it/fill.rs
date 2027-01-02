//! Content-Aware Fill: what its own logic adds to the full-window parts, the tools and the controls.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use egui::{Color32, ColorImage, Key, Modifiers, Pos2, vec2};

use craft_behavior::geometry::selection_op::SelectionOperation;
use craft_behavior::kurbo::Rect;
use craft_behavior::{CancelReason, PixelSize};
use craft_imaging::ui::fill::{
    ColorAdaptation, ContentAwareFillWorkspace, FillAreaEdit, FillCommands, FillEvent, FillLimit, FillLimits, FillOpen, FillOutputTo, FillOverlay,
    FillPreviewPane, FillPreviewRequest, FillSession, FillSettings, FillSource, FillStrokeEvent, PreviewFraming, RotationAdaptation, SamplingMode,
    SamplingPlane, SamplingStroke,
};
use craft_imaging::ui::select_mask::EditMode;
use craft_imaging::ui::wide_angle::PreviewDone;
use craft_ui::canvas::{PixelRect, RasterSource};
use craft_ui::dialog::{Alert, DialogHost, DialogResult, FullWindowView, FullWindowWorkspace as _, HostedAlert, HostedWorkspace, StackDialog as _};
use craft_ui::primitives::Revision;
use craft_ui::runtime::access::Role;
use craft_ui::runtime::commands::{self, FireSource};
use craft_ui::runtime::env::Env;
use craft_ui::runtime::memory::{SaveKey, saved_value};
use craft_ui::runtime::pending::{Job, Pending};
use craft_ui::testing::{Fixture, pointer, trial};

const NONE: Modifiers = Modifiers::NONE;
/// The layer the workspace opens on, in document pixels.
const LAYER: PixelSize = PixelSize::new(400, 300);
/// The room the workspace is shown in.
const ROOM: egui::Vec2 = vec2(1400.0, 900.0);

/// The level of the flat grey picture.
const GREY: u8 = 128;

/// A flat grey picture.
struct Grey;

impl RasterSource for Grey {
    fn size(&self) -> PixelSize {
        LAYER
    }

    fn revision(&self) -> Revision {
        Revision::new(1)
    }

    fn damage(&self, _: Revision) -> Option<PixelRect> {
        None
    }

    fn read(&self, _: PixelRect, _: u32, out: &mut ColorImage) {
        out.pixels.fill(Color32::from_gray(GREY));
    }
}

/// The app's side: a picture and no planes; its preview job fails.
struct Source(Arc<AtomicUsize>);

impl FillSource for Source {
    fn image(&self) -> &dyn RasterSource {
        &Grey
    }

    fn sampling(&self) -> Option<&SamplingPlane> {
        None
    }

    fn fill_area(&self) -> Option<&SamplingPlane> {
        None
    }

    fn sampling_window(&self) -> Option<Rect> {
        None
    }

    fn preview(&self) -> Option<&dyn RasterSource> {
        None
    }

    fn preview_job(&self, _: &FillPreviewRequest) -> Job<PreviewDone, String> {
        self.0.fetch_add(1, Ordering::Relaxed);
        Job::new(|_, _| Err("no engine in this test".to_owned()))
    }
}

/// The hosted workspace.
type Hosted = HostedWorkspace<ContentAwareFillWorkspace>;

/// The workspace on a dialog host shown in a fixture, with every pass's events kept.
// A pass's `WorkspaceCx` is built by the host only, so this runs the workspace on a `DialogHost`.
struct Rig {
    fixture: Fixture,
    host: Rc<RefCell<DialogHost>>,
    events: Rc<RefCell<Vec<FillEvent>>>,
    preview_jobs: Arc<AtomicUsize>,
}

impl Rig {
    fn new(settings: FillSettings, limits: FillLimits) -> Rig {
        let open = FillOpen::new([LAYER.width, LAYER.height], "Layer 1", limits).settings(settings);
        Rig::over(ContentAwareFillWorkspace::new(open))
    }

    /// `workspace` on the host, settled.
    fn over(workspace: ContentAwareFillWorkspace) -> Rig {
        let preview_jobs = Arc::new(AtomicUsize::new(0));
        let source: Arc<dyn FillSource> = Arc::new(Source(Arc::clone(&preview_jobs)));
        let mut host = DialogHost::new();
        host.open(HostedWorkspace::new(workspace, source));
        let host = Rc::new(RefCell::new(host));
        let events = Rc::new(RefCell::new(Vec::new()));
        let (shown, kept) = (Rc::clone(&host), Rc::clone(&events));
        let mut fixture = Fixture::new(move |ui| {
            let mut host = shown.borrow_mut();
            host.run(ui);
            let taken = host.get_mut::<Hosted>().map(Hosted::take_events).unwrap_or_default();
            kept.borrow_mut().extend(taken);
        });
        fixture.room(ROOM).settle();
        let rig = Rig { fixture, host, events, preview_jobs };
        rig.events();
        rig
    }

    /// The middle of the main canvas.
    fn canvas(&self) -> Pos2 {
        self.fixture.by_role(Role::CANVAS).into_iter().next().expect("the workspace shows a canvas").center()
    }

    /// The events since the last call.
    fn events(&self) -> Vec<FillEvent> {
        std::mem::take(&mut *self.events.borrow_mut())
    }

    /// Runs `answer` on the workspace, as the app does between passes.
    fn with<R>(&self, answer: impl FnOnce(&mut ContentAwareFillWorkspace) -> R) -> R {
        let mut host = self.host.borrow_mut();
        answer(host.get_mut::<Hosted>().expect("the workspace is open").workspace_mut())
    }

    /// Presses at `from`, moves through `through` and releases at the last point, with `modifiers` held.
    fn stroke(&mut self, from: Pos2, through: &[Pos2], modifiers: Modifiers) {
        self.fixture.hold(modifiers);
        self.fixture.frame(vec![pointer::moved(from)]);
        self.fixture.frame(vec![pointer::press(from)]);
        for at in through {
            self.fixture.frame(vec![pointer::moved(*at)]);
        }
        self.fixture.frame(vec![pointer::release(through.last().copied().unwrap_or(from))]);
        self.fixture.hold(NONE);
        self.fixture.idle(1);
    }

    /// A stroke along a line to the right of the canvas centre in `steps` moves.
    fn line(&mut self, steps: usize) {
        let through: Vec<Pos2> = (1..=steps).map(|i| self.canvas() + vec2(12.0 * i as f32, 0.0)).collect();
        self.stroke(self.canvas(), &through, NONE);
    }

    fn set(&self, field: &str, value: serde_json::Value) {
        let ctx = self.fixture.ctx().clone();
        let source = Source(Arc::clone(&self.preview_jobs));
        self.with(|workspace| workspace.set_json_field(&ctx, &source, field, value)).expect("the workspace accepts the control field");
    }

    fn tool(&self) -> String {
        let source = Source(Arc::clone(&self.preview_jobs));
        self.with(|workspace| workspace.json_fields(&source).unwrap()["tool"].as_str().unwrap().to_owned())
    }

    fn preview_jobs(&self) -> usize {
        self.preview_jobs.load(Ordering::Relaxed)
    }
}

/// The stroke a pass committed, if one did.
fn committed(events: &[FillEvent]) -> Option<&SamplingStroke> {
    events.iter().find_map(|event| match event {
        FillEvent::Stroke(FillStrokeEvent::Commit(stroke)) => Some(stroke),
        _ => None,
    })
}

fn stroke_of(points: &[[f64; 2]]) -> SamplingStroke {
    SamplingStroke::new(EditMode::Add, 20.0, points.to_vec())
}

#[trial]
fn fill_limits_refuse_at_the_brush() {
    let limits = FillLimits::new(2, 5);
    let mut session = FillSession::default();
    session.add_stroke(stroke_of(&[[0.0, 0.0]]));
    assert_eq!(session.may_begin_stroke(&limits), Ok(()));
    session.add_stroke(stroke_of(&[[0.0, 0.0], [1.0, 1.0]]));
    assert_eq!(session.may_begin_stroke(&limits), Err(FillLimit::Strokes(2)), "two strokes are the limit");

    // Points are counted over strokes and lasso edits; a total equal to the limit passes an edit.
    let limits = FillLimits::new(10, 5);
    let mut session = FillSession::default();
    session.add_stroke(stroke_of(&[[0.0, 0.0], [1.0, 1.0]]));
    let triangle = || {
        let Some(edit) = FillAreaEdit::lasso(SelectionOperation::Add, vec![[0.0, 0.0], [4.0, 0.0], [4.0, 4.0]]) else {
            panic!("three points are a lasso")
        };
        edit
    };
    assert_eq!(session.add_fill_edit(triangle(), &limits), Ok(()));
    assert_eq!(session.points_used(None), 5);
    assert_eq!(session.may_begin_stroke(&limits), Err(FillLimit::Vertices(5)));
    assert_eq!(session.add_fill_edit(triangle(), &limits), Err(FillLimit::Vertices(5)));
    assert_eq!(session.fill_edits.len(), 1, "a refused edit records nothing");

    // The brush: no stroke begins at the stroke limit.
    let mut rig = Rig::new(FillSettings::default(), FillLimits::new(1, 100));
    rig.line(2);
    assert!(committed(&rig.events()).is_some(), "the first stroke fits");
    rig.line(2);
    let events = rig.events();
    assert!(events.contains(&FillEvent::Refused(FillLimit::Strokes(1))), "{events:?}");
    assert!(committed(&events).is_none());

    // A stroke at the points limit stops taking points; the message comes once.
    let mut rig = Rig::new(FillSettings::default(), FillLimits::new(10, 3));
    rig.line(6);
    let events = rig.events();
    let refusals = events.iter().filter(|event| matches!(event, FillEvent::Refused(FillLimit::Vertices(3)))).count();
    assert_eq!(refusals, 1, "{events:?}");
    assert_eq!(committed(&events).map(|stroke| stroke.points.len()), Some(3));
}

// The Apply button reports one `Apply` and the workspace stays open; the app's answer shows its message or clears the
// history; OK is not held by it. A change made between passes is reported once, however many passes the frames run.
#[trial]
fn answer_apply_answers_the_apply_button() {
    let mut rig = Rig::new(FillSettings::default(), FillLimits::new(10, 1000));
    rig.line(2);
    rig.events();

    let apply = rig.fixture.by_label("Apply").expect("the footer has Apply");
    rig.fixture.click(&apply);
    let events = rig.events();
    let applied: Vec<_> = events.iter().filter_map(|event| if let FillEvent::Apply(command) = event { Some(command) } else { None }).collect();
    assert_eq!(applied.len(), 1, "{events:?}");
    assert_eq!(applied[0].strokes.len(), 1, "the command carries the stroke");
    assert!(rig.host.borrow().is_open::<Hosted>(), "Apply keeps the workspace open");

    rig.with(|work| work.answer_apply(Err("the fill failed".to_owned())));
    rig.fixture.idle(2);
    assert!(rig.fixture.by_label("the fill failed").is_some(), "the message shows under the panel");

    rig.with(|work| {
        work.answer_apply(Ok(()));
        work.undo();
        assert_eq!(work.session().strokes.len(), 1, "an applied fill is one document step: undo cannot take the stroke back");
    });
    rig.fixture.idle(2);
    assert!(rig.fixture.by_label("the fill failed").is_none(), "the answer clears the message");

    rig.with(|work| work.settings_mut().opacity = 10.0);
    rig.fixture.idle(3);
    let changed = rig.events().into_iter().filter(|event| matches!(event, FillEvent::SettingsChanged(settings) if settings.opacity == 10.0)).count();
    assert_eq!(changed, 1, "a change between passes is reported once");

    let ok = rig.fixture.by_label("OK").expect("the footer has OK");
    rig.fixture.click(&ok);
    let result = rig.host.borrow_mut().take::<Hosted>();
    assert!(matches!(result, Some(DialogResult::Ok(command)) if command.strokes.len() == 1), "OK answers the command");
}

#[trial]
fn fill_overlay_tints_the_sampling_area_or_the_excluded_area() {
    // A 4 by 1 plane of one-pixel cells: sampled, sampled, not sampled, sampled.
    let sampling = SamplingPlane::new([0, 0], [4, 1], 1, vec![true, true, false, true]);
    // The fill area covers the second cell.
    let fill_area = SamplingPlane::new([0, 0], [4, 1], 1, vec![false, true, false, false]);
    let document = PixelSize::new(6, 1);
    let tinted = |excluded: bool| -> Vec<bool> {
        let overlay = FillOverlay::new(&sampling, Some(&fill_area), document).excluded(excluded);
        let mut out = ColorImage::filled([6, 1], Color32::from_white_alpha(0));
        overlay.read(PixelRect::of_size(document), 1, &mut out);
        out.pixels.iter().map(|pixel| pixel.a() > 0).collect()
    };
    // Sampling Area: the sampled cells the fill area does not cover; nothing outside the plane.
    assert_eq!(tinted(false), [true, false, false, true, false, false]);
    // Excluded Area: both the fill cell and the unsampled cell, with the same plane boundary.
    assert_eq!(tinted(true), [false, true, true, false, false, false]);
}

#[trial]
fn fill_overlay_controls_are_disabled_until_the_overlay_is_shown() {
    let mut settings = FillSettings::default();
    assert_eq!(settings.color, [133, 208, 68]);
    settings.color = [12, 34, 56];
    let mut rig = Rig::new(settings, FillLimits::new(10, 100));
    let section = rig.fixture.by_label("Sampling Area Overlay").expect("the overlay section");
    rig.fixture.click(&section).settle();

    for visible in [true, false, true] {
        let toggle = rig.fixture.by_label("Show Sampling Area").expect("the visibility checkbox");
        assert!(!rig.fixture.tree().is_disabled_key(toggle.node));
        assert_eq!(rig.with(|workspace| workspace.settings().show_overlay), visible);
        for name in ["Opacity", "Color", "Indicates"] {
            let target = rig.fixture.by_label(name).expect(name);
            assert_eq!(rig.fixture.tree().is_disabled_key(target.node), !visible, "{name}, visibility {visible}");
        }
        assert_eq!(rig.with(|workspace| workspace.settings().color), [12, 34, 56], "a supplied colour survives visibility changes");
        rig.fixture.click(&toggle).settle();
    }
}

const REMEMBERED: SaveKey = SaveKey::new("trial.fill");

/// With `remember`, every close stores the settings and the next Content-Aware Fill opens with them: the footer's
/// Cancel, and a cancel from the host (the app's control route) with no pass after the change.
#[trial]
fn fill_remembers_its_settings_at_every_close() {
    let remembered =
        || ContentAwareFillWorkspace::new(FillOpen::new([LAYER.width, LAYER.height], "Layer 1", FillLimits::new(10, 1000))).remember(REMEMBERED);
    let mut rig = Rig::over(remembered());
    rig.with(|work| work.settings_mut().opacity = 10.0);
    rig.fixture.idle(2);
    assert_eq!(saved_value::<Option<FillSettings>>(rig.fixture.ctx(), &REMEMBERED), None, "a change alone stores nothing");

    let cancel = rig.fixture.by_label("Cancel").expect("the footer has Cancel");
    rig.fixture.click(&cancel);
    let stored = saved_value::<Option<FillSettings>>(rig.fixture.ctx(), &REMEMBERED);
    assert!(stored.is_some_and(|settings| settings.opacity == 10.0), "Cancel stores the settings");

    let _ = rig.host.borrow_mut().take::<Hosted>();
    let source: Arc<dyn FillSource> = Arc::new(Source(Arc::new(AtomicUsize::new(0))));
    rig.host.borrow_mut().open(HostedWorkspace::new(remembered(), source));
    rig.fixture.idle(3);
    assert_eq!(rig.with(|work| work.settings().opacity), 10.0, "the next opening takes the stored settings");

    rig.with(|work| work.settings_mut().opacity = 40.0);
    let ctx = rig.fixture.ctx().clone();
    assert!(rig.host.borrow_mut().cancel::<Hosted>(&ctx), "the host cancels the workspace");
    let stored = saved_value::<Option<FillSettings>>(&ctx, &REMEMBERED);
    assert!(stored.is_some_and(|settings| settings.opacity == 40.0), "a cancel from the host stores the settings");
}

/// The four Fill Settings open as the opening has them each time, while Sampling, Output To and the overlay come back
/// (storytold/photocraft#14193): the stored entry holds them, as one from before they were left out does.
#[trial]
fn fill_settings_open_at_their_defaults_each_time() {
    let remembered =
        || ContentAwareFillWorkspace::new(FillOpen::new([LAYER.width, LAYER.height], "Layer 1", FillLimits::new(10, 1000))).remember(REMEMBERED);
    let mut rig = Rig::over(remembered());
    rig.with(|work| {
        let settings = work.settings_mut();
        (settings.color_adaptation, settings.rotation, settings.scale, settings.mirror) =
            (ColorAdaptation::High, RotationAdaptation::Medium, true, true);
        (settings.sampling, settings.output, settings.opacity) = (SamplingMode::Rectangular, FillOutputTo::CurrentLayer, 10.0);
    });
    let ctx = rig.fixture.ctx().clone();
    assert!(rig.host.borrow_mut().cancel::<Hosted>(&ctx), "the host cancels the workspace");
    let stored = saved_value::<Option<FillSettings>>(&ctx, &REMEMBERED).expect("the close stores the settings");
    assert_ne!(stored.color_adaptation, ColorAdaptation::default(), "the entry holds a changed Fill Setting");

    let _ = rig.host.borrow_mut().take::<Hosted>();
    let source: Arc<dyn FillSource> = Arc::new(Source(Arc::new(AtomicUsize::new(0))));
    rig.host.borrow_mut().open(HostedWorkspace::new(remembered(), source));
    rig.fixture.idle(3);
    let opened = rig.with(|work| work.settings().clone());
    let defaults = FillSettings::default();
    assert_eq!(
        (opened.color_adaptation, opened.rotation, opened.scale, opened.mirror),
        (defaults.color_adaptation, defaults.rotation, defaults.scale, defaults.mirror),
        "the Fill Settings open at their defaults"
    );
    assert_eq!(
        (opened.sampling, opened.output, opened.opacity),
        (SamplingMode::Rectangular, FillOutputTo::CurrentLayer, 10.0),
        "the rest comes back"
    );
}

/// The automation keys `expand` and `contract` edit the fill area by that many pixels, like the bar's buttons; a
/// value that is not a number is refused.
#[trial]
fn expand_and_contract_keys_edit_the_fill_area() {
    let rig = Rig::new(FillSettings::default(), FillLimits::new(10, 100));
    let ctx = rig.fixture.ctx().clone();
    let source: Arc<dyn FillSource> = Arc::new(Source(Arc::new(AtomicUsize::new(0))));
    let set = |field: &str, value: serde_json::Value| rig.with(|workspace| workspace.set_json_field(&ctx, &*source, field, value));
    assert_eq!(set("expand", serde_json::json!(3)), Ok(()));
    assert_eq!(set("contract", serde_json::json!(2)), Ok(()));
    assert!(set("expand", serde_json::json!("wide")).is_err(), "text is not an amount");
    let edits = rig.with(|workspace| workspace.session().fill_edits.clone());
    assert_eq!(edits, vec![FillAreaEdit::grow(true, 3.0), FillAreaEdit::grow(false, 2.0)]);
}

/// The automation keys `lassoFeather` and `lassoAntiAlias` read and set the bar's edge options, and the `lasso` action
/// commits with them like the on-screen lasso.
#[trial]
fn automation_lasso_uses_the_bars_edge_options() {
    let rig = Rig::new(FillSettings::default(), FillLimits::new(10, 100));
    let ctx = rig.fixture.ctx().clone();
    let source: Arc<dyn FillSource> = Arc::new(Source(Arc::new(AtomicUsize::new(0))));
    let set = |field: &str, value: serde_json::Value| rig.with(|workspace| workspace.set_json_field(&ctx, &*source, field, value));
    let fields = rig.with(|workspace| workspace.json_fields(&*source)).expect("fields");
    assert_eq!((fields["lassoFeather"].as_f64(), fields["lassoAntiAlias"].as_bool()), (Some(0.0), Some(true)));
    assert_eq!(set("lassoFeather", serde_json::json!(4)), Ok(()));
    assert_eq!(set("lassoAntiAlias", serde_json::json!(false)), Ok(()));
    assert!(set("lassoFeather", serde_json::json!("soft")).is_err());
    assert!(set("lassoAntiAlias", serde_json::json!(1)).is_err());
    let fields = rig.with(|workspace| workspace.json_fields(&*source)).expect("fields");
    assert_eq!((fields["lassoFeather"].as_f64(), fields["lassoAntiAlias"].as_bool()), (Some(4.0), Some(false)));
    assert_eq!(set("lasso", serde_json::json!({"points": [[1.0, 1.0], [10.0, 1.0], [10.0, 10.0]], "op": "add"})), Ok(()));
    assert_eq!(set("lassoAntiAlias", serde_json::json!(true)), Ok(()));
    assert_eq!(set("lasso", serde_json::json!({"points": [[1.0, 1.0], [10.0, 1.0], [10.0, 10.0]], "op": "add"})), Ok(()));
    let edits = rig.with(|workspace| workspace.session().fill_edits.clone());
    let edges: Vec<_> = edits.iter().map(|edit| serde_json::to_value(edit).unwrap()).collect();
    assert_eq!((edges[0]["feather"].as_f64(), edges[0].get("antiAlias")), (Some(4.0), None));
    assert_eq!((edges[1]["feather"].as_f64(), edges[1]["antiAlias"].as_bool()), (Some(4.0), Some(true)));
}

/// Sets `list` on the hosted workspace, as `ui.dialog.set` does.
fn set_list(rig: &Rig, list: &[(&str, serde_json::Value)]) -> Result<(), String> {
    let list: Vec<_> = list.iter().map(|(field, value)| ((*field).to_owned(), value.clone())).collect();
    rig.host.borrow_mut().get_mut::<Hosted>().expect("the workspace is open").set_json_fields(rig.fixture.ctx(), &list)
}

/// The refused list's last stroke goes past the limit of two. The strokes, the step Redo goes to, the settings and the
/// bar stay as they were, the panel shows no limit, and the app hears of none of it.
#[trial]
fn a_refused_list_leaves_the_fill_and_its_history() {
    let mut rig = Rig::new(FillSettings::default(), FillLimits::new(2, 100));
    rig.set("tool", serde_json::json!("lasso"));
    rig.set("tool", serde_json::json!("samplingBrush"));
    let stroke = |x: f64| ("stroke", serde_json::json!({ "points": [[x, 10.0], [x, 20.0]] }));
    let yes = serde_json::json!(true);
    assert_eq!(set_list(&rig, &[stroke(10.0), stroke(20.0)]), Ok(()));
    let strokes = rig.with(|work| work.session().clone());
    assert_eq!(set_list(&rig, &[("undo", yes.clone())]), Ok(()));
    rig.fixture.settle();
    rig.events();
    let shown = |rig: &Rig| rig.fixture.texts().iter().map(|run| run.text.clone()).collect::<Vec<_>>();
    let texts = shown(&rig);

    let state = |rig: &Rig| {
        let host = rig.host.borrow();
        let hosted = host.get::<Hosted>().expect("the workspace is open");
        (hosted.json_fields(), hosted.workspace().session().clone())
    };
    let before = state(&rig);
    let list = [
        ("tool", serde_json::json!("polygonalLasso")),
        ("lassoFeather", serde_json::json!(4.0)),
        ("brushMode", serde_json::json!("add")),
        ("opacity", serde_json::json!(20.0)),
        ("expand", serde_json::json!(3.0)),
        ("apply", yes.clone()),
        stroke(30.0),
        stroke(40.0),
    ];
    let limit = FillLimit::Strokes(2).message(&Env::of_root(rig.fixture.ctx()));
    assert_eq!(set_list(&rig, &list), Err(limit), "a third stroke is past the limit");
    assert_eq!(state(&rig), before);
    rig.fixture.settle();
    assert_eq!(rig.events(), Vec::new(), "the app hears of no edit, no Apply and no refusal");
    assert_eq!(shown(&rig), texts, "the panel shows no limit");
    assert_eq!(set_list(&rig, &[("redo", yes)]), Ok(()));
    assert_eq!(rig.with(|work| work.session().clone()), strokes, "Redo still brings back the undone stroke");
    let hand = rig.fixture.by_label("Hand Tool").expect("the Hand tool remains available");
    rig.fixture.access(craft_ui::testing::focus::AccessActionKind::Focus, &hand).idle(2);
    rig.fixture.key(egui::Key::L, NONE).idle(2);
    assert_eq!(rig.tool(), "lasso", "L recalls the member selected before the refused list");
}

/// A stroke under way goes on through a refused list whose undo abandoned it. A refused list whose tool ended it in the
/// tool host leaves it canceled, and the app hears of the cancel once.
#[trial]
fn a_refused_list_during_a_stroke_keeps_it_or_reports_its_cancel() {
    let mut rig = Rig::new(FillSettings::default(), FillLimits::new(10, 100));
    let info = craft_host::AppInfo { id: "trial", name: "Trial", version: "0" };
    // Previews finish in the pass that asks for them, so a resting stroke waits for nothing.
    rig.fixture.host(Arc::new(craft_host::Host::builder(info).jobs(Arc::new(craft_host::InlineJobs)).build())).settle();
    let unknown = ("noSuchField", serde_json::json!(1));
    let at = rig.canvas();
    let to = at + vec2(30.0, 0.0);
    let ended = |rig: &Rig| {
        let events = rig.events().into_iter();
        events.filter(|event| !matches!(event, FillEvent::Stroke(FillStrokeEvent::Begin(_) | FillStrokeEvent::Update(_)))).collect::<Vec<_>>()
    };
    for (list, canceled) in [(("undo", serde_json::json!(true)), false), (("tool", serde_json::json!("hand")), true)] {
        rig.fixture.frame(vec![pointer::moved(at)]);
        rig.fixture.frame(vec![pointer::press(at)]);
        rig.fixture.frame(vec![pointer::moved(to)]).settle();
        assert!(!rig.fixture.ctx().has_requested_repaint(), "a resting stroke asks for no pass");
        assert!(set_list(&rig, &[list, unknown.clone()]).is_err());
        assert_eq!(rig.fixture.ctx().has_requested_repaint(), canceled, "only a cancel waits for a pass");
        assert_eq!(rig.tool(), "samplingBrush");
        rig.fixture.frame(vec![pointer::release(to)]);
        rig.fixture.idle(1);
        let events = ended(&rig);
        if canceled {
            assert_eq!(events, [FillEvent::Stroke(FillStrokeEvent::Cancel(CancelReason::Removed))]);
        } else {
            assert!(matches!(events.as_slice(), [FillEvent::Stroke(FillStrokeEvent::Commit(_))]), "the release commits the stroke: {events:?}");
        }
        assert_eq!(rig.with(|work| work.session().strokes.len()), 1, "only the first stroke is recorded");
    }
}

/// The Sampling Brush's two mode buttons are named like the reference application's options bar buttons (Add to
/// sampling area, Subtract from sampling area; storytold/photocraft#9514), and the second makes the next stroke
/// subtract.
#[trial]
fn sampling_brush_modes_name_the_sampling_area() {
    let mut rig = Rig::new(FillSettings::default(), FillLimits::new(10, 100));
    assert!(rig.fixture.by_label("Add to sampling area").is_some(), "the bar names the add button");
    let subtract = rig.fixture.by_label("Subtract from sampling area").expect("the bar names the subtract button");
    rig.fixture.click(&subtract);
    rig.line(2);
    assert_eq!(committed(&rig.events()).map(|stroke| stroke.mode), Some(EditMode::Subtract), "the stroke subtracts");
}

#[trial]
fn fill_lasso_adds_by_default_and_carries_its_current_edge_options() {
    let mut rig = Rig::new(FillSettings::default(), FillLimits::new(10, 100));
    let ctx = rig.fixture.ctx().clone();
    let source: Arc<dyn FillSource> = Arc::new(Source(Arc::new(AtomicUsize::new(0))));
    rig.with(|work| work.set_json_field(&ctx, &*source, "tool", serde_json::json!("lasso"))).unwrap();
    rig.fixture.settle();
    let draw = |rig: &mut Rig| {
        let start = rig.canvas();
        rig.stroke(start, &[start + vec2(32.0, 0.0), start + vec2(32.0, 30.0), start + vec2(0.0, 30.0)], NONE);
        let edits = rig.with(|work| work.session().fill_edits.clone());
        serde_json::to_value(edits.last().expect("a lasso committed")).unwrap()
    };
    let first = draw(&mut rig);
    assert_eq!(first["op"], "add");
    assert_eq!(first["antiAlias"], true);
    assert!(first.get("feather").is_none(), "zero feather is omitted");

    assert!(rig.fixture.by_label("Anti-alias").is_some(), "the lasso bar shows an anti-alias checkbox before editing");
    let radius = rig.fixture.by_label("Feather").expect("the feather field");
    rig.fixture.click(&radius).key(Key::A, Modifiers::COMMAND).type_text("3").key(Key::Tab, NONE).settle();
    let anti_alias = rig.fixture.by_label("Anti-alias").expect("the anti-alias checkbox");
    rig.fixture.click(&anti_alias).settle();
    let second = draw(&mut rig);
    assert_eq!(second["op"], "add");
    assert_eq!(second["feather"], 3.0);
    assert!(second.get("antiAlias").is_none(), "an unchecked box preserves the hard-edge flag");

    let legacy = serde_json::json!({"op":"add","points":[[1.0,1.0],[10.0,1.0],[10.0,10.0]]});
    let decoded: FillAreaEdit = serde_json::from_value(legacy.clone()).unwrap();
    assert_eq!(serde_json::to_value(decoded).unwrap(), legacy);
}

/// Typed opacity clamping reports one alert through the hosted workspace, with the framework's range words.
#[trial]
fn fill_opacity_reports_a_clamped_value_once_and_leaves_in_range_values_quiet() {
    for (typed, kept, reported) in [("150", 100.0, true), ("-5", 0.0, true), ("25", 25.0, false)] {
        let mut rig = Rig::new(FillSettings::default(), FillLimits::new(10, 100));
        let overlay = rig.fixture.by_label("Sampling Area Overlay").expect("the collapsed overlay section");
        rig.fixture.click(&overlay).settle();
        let field = rig.fixture.by_label("Opacity").expect("the opacity field");
        rig.fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(typed).key(Key::Tab, NONE).settle();
        assert_eq!(rig.with(|workspace| workspace.settings().opacity), kept);
        let alerts: Vec<_> = rig
            .events()
            .into_iter()
            .filter_map(|event| match event {
                FillEvent::OutOfRange(alert) => Some(alert),
                _ => None,
            })
            .collect();
        assert_eq!(alerts.len(), usize::from(reported), "one report per rejected commit: {typed}");
        if let Some(range) = alerts.first() {
            assert_eq!(range.typed, typed.parse::<f64>().unwrap());
            assert_eq!(range.kept, kept);
            let alert = HostedAlert::new(Alert::range("Fill", range, &Env::of_root(rig.fixture.ctx())));
            assert_eq!(alert.json_fields().unwrap()["message"], "An integer between 0% and 100% is required. Closest value inserted.");
        }
        rig.fixture.idle(3);
        assert!(!rig.events().iter().any(|event| matches!(event, FillEvent::OutOfRange(_))), "idle frames do not repeat it");
    }
}

/// The pane's field and popup slider clamp only explicit edits; an existing canvas zoom is not coerced on show.
#[trial]
fn fill_preview_explicit_zoom_stays_between_ten_and_thirty_two_hundred_percent() {
    let view = Rc::new(RefCell::new(FullWindowView::new()));
    let shown = Rc::clone(&view);
    let mut framing = PreviewFraming::default();
    let mut fixture = Fixture::new(move |ui| {
        FillPreviewPane::new(&mut shown.borrow_mut(), &mut framing, &Pending::Loading { progress: None }, &Grey).show(ui);
    });
    fixture.room(vec2(420.0, 500.0)).settle();
    for (typed, expected) in [("5000", 3200.0), ("1", 10.0), ("100", 100.0)] {
        let field = fixture.by_label("Zoom").expect("the preview zoom field");
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(typed).key(Key::Tab, NONE).settle();
        assert!((view.borrow().zoom_percent() - expected).abs() < 1e-6, "{typed} clamps to {expected}");
        assert!(fixture.by_role(Role::ALERT_DIALOG).is_empty(), "zoom clamping has no alert");
    }
    for (by, expected) in [(vec2(-10_000.0, 0.0), 10.0), (vec2(10_000.0, 0.0), 3200.0)] {
        let slider = fixture.by_label("Slider").expect("the popup slider chevron");
        fixture.drag_hold_at(slider.center(), by).settle();
        fixture.release_at(slider.center() + by).settle();
        assert!((view.borrow().zoom_percent() - expected).abs() < 1e-6, "the slider clamps to {expected}");
    }
    view.borrow_mut().set_device_zoom(0.05);
    fixture.idle(3);
    assert!((view.borrow().zoom_percent() - 5.0).abs() < 1e-6, "showing the pane preserves a canvas zoom below the field's bound");
    view.borrow_mut().set_device_zoom(64.0);
    fixture.idle(3);
    assert!((view.borrow().zoom_percent() - 6400.0).abs() < 1e-6, "showing the pane preserves a canvas zoom above the field's bound");
    let fit = fixture.by_label("Fit in View").expect("Fit remains available");
    fixture.click(&fit).settle();
    assert!(view.borrow().is_fit(), "Fit still uses the canvas's fitting policy");
}

/// Escape during a drag on the zoom field puts back the zoom from before the drag, also one outside the field's bounds,
/// and a view that fitted the window fits it again. A typed zoom waits for Enter, so Escape, and Enter after the text is
/// deleted, leave the view as it is.
#[trial]
fn a_canceled_zoom_edit_puts_the_view_back() {
    for start in [None, Some(0.05), Some(64.0)] {
        for edit in ["a drag", "typing", "deleted text"] {
            let view = Rc::new(RefCell::new(FullWindowView::new()));
            let shown = Rc::clone(&view);
            let mut framing = PreviewFraming::default();
            let mut fixture = Fixture::new(move |ui| {
                FillPreviewPane::new(&mut shown.borrow_mut(), &mut framing, &Pending::Loading { progress: None }, &Grey).show(ui);
            });
            fixture.room(vec2(420.0, 500.0)).settle();
            if let Some(zoom) = start {
                view.borrow_mut().set_device_zoom(zoom);
                fixture.settle();
            }
            let before = (view.borrow().zoom_percent(), view.borrow().is_fit());
            let field = fixture.by_label("Zoom").expect("the preview zoom field");
            if edit == "a drag" {
                let (from, by) = (field.center(), vec2(40.0, 0.0));
                fixture.drag_hold_at(from, by);
                let dragged = view.borrow().zoom_percent();
                assert!((dragged - before.0).abs() > 1.0 && !view.borrow().is_fit(), "{start:?}: the drag zooms from {before:?} to {dragged}");
                fixture.key(Key::Escape, NONE).release_at(from + by).settle();
            } else {
                fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("50").settle();
                assert_eq!((view.borrow().zoom_percent(), view.borrow().is_fit()), before, "{start:?}: the typed zoom waits for Enter");
                if edit == "typing" {
                    fixture.key(Key::Escape, NONE).settle();
                } else {
                    fixture.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, NONE).key(Key::Enter, NONE).settle();
                }
            }
            let after = (view.borrow().zoom_percent(), view.borrow().is_fit());
            assert!((after.0 - before.0).abs() < 1e-6 * before.0, "{start:?}, {edit}: {after:?} is {before:?}");
            assert_eq!(after.1, before.1, "{start:?}, {edit}");
        }
    }
}

/// A zoom that a command sets while a zoom is typed stays after Escape.
#[trial]
fn a_zoom_set_by_a_command_during_a_zoom_edit_stays() {
    use craft_ui::canvas::ViewCommands;

    let view = Rc::new(RefCell::new(FullWindowView::new()));
    let shown = Rc::clone(&view);
    let mut framing = PreviewFraming::default();
    let mut fixture = Fixture::new(move |ui| {
        FillPreviewPane::new(&mut shown.borrow_mut(), &mut framing, &Pending::Loading { progress: None }, &Grey).show(ui);
    });
    fixture.room(vec2(420.0, 500.0)).settle();
    let field = fixture.by_label("Zoom").expect("the preview zoom field");
    fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("50").settle();
    let typed = view.borrow().zoom_percent();
    assert!(commands::fire(fixture.ctx(), ViewCommands::ZoomIn, FireSource::Menu), "Zoom In is enabled");
    fixture.settle();
    let stepped = view.borrow().zoom_percent();
    assert!(stepped > typed, "Zoom In raises {typed} to {stepped}");
    fixture.key(Key::Escape, NONE).settle();
    assert!((view.borrow().zoom_percent() - stepped).abs() < 1e-6, "{:?} keeps {stepped}", view.borrow());
}

/// A picture of 8 × 8 pixels, which a fitted view shows at the greatest zoom of a fit, 400 %.
struct Small;

impl RasterSource for Small {
    fn size(&self) -> PixelSize {
        PixelSize::new(8, 8)
    }

    fn revision(&self) -> Revision {
        Revision::new(1)
    }

    fn damage(&self, _: Revision) -> Option<PixelRect> {
        None
    }

    fn read(&self, _: PixelRect, _: u32, out: &mut ColorImage) {
        out.pixels.fill(Color32::from_gray(GREY));
    }
}

/// The app fits the view while a drag on the zoom field holds the zoom of the fit. The field shows the same number before
/// and after the fit, and Escape leaves the view fitted.
#[trial]
fn a_fit_by_the_app_during_a_zoom_edit_stays() {
    use craft_ui::canvas::ViewCommands;

    let view = Rc::new(RefCell::new(FullWindowView::new()));
    let shown = Rc::clone(&view);
    let mut framing = PreviewFraming::default();
    let mut fixture = Fixture::new(move |ui| {
        FillPreviewPane::new(&mut shown.borrow_mut(), &mut framing, &Pending::Loading { progress: None }, &Small).show(ui);
    });
    fixture.room(vec2(420.0, 500.0)).settle();
    view.borrow_mut().set_device_zoom(3.8);
    fixture.settle();
    let held = || (view.borrow().zoom_percent().round(), view.borrow().is_fit());
    assert_eq!(held(), (380.0, false), "the view starts at a zoom of its own");
    let field = fixture.by_label("Zoom").expect("the preview zoom field");
    // Each point of the drag is one percent.
    let (from, by) = (field.center(), vec2(20.0, 0.0));
    fixture.drag_hold_at(from, by);
    assert_eq!(held(), (400.0, false), "the dragged zoom applies");
    view.borrow_mut().apply(ViewCommands::FitOnScreen);
    fixture.settle();
    assert_eq!(held(), (400.0, true), "the fit gives the same number");
    fixture.key(Key::Escape, NONE).release_at(from + by).settle();
    assert_eq!(held(), (400.0, true), "Escape leaves the view fitted");
}

/// Queued explicit zoom commands retain their direction after the canvas moves outside their bounds.
#[trial]
fn fill_preview_queued_zoom_never_reverses_an_out_of_range_view() {
    use craft_ui::canvas::ViewCommands;
    use craft_ui::runtime::commands::{self, FireSource};

    for (command, percent, expected) in [
        (ViewCommands::ZoomIn, 6400.0, 6400.0),
        (ViewCommands::ZoomIn, 3200.0, 3200.0),
        (ViewCommands::ZoomIn, 1600.0, 3200.0),
        (ViewCommands::ZoomOut, 12800.0, 3200.0),
        (ViewCommands::ZoomOut, 6400.0, 3200.0),
        (ViewCommands::ZoomOut, 12.5, 10.0),
        (ViewCommands::ZoomOut, 10.0, 10.0),
        (ViewCommands::ZoomOut, 5.0, 5.0),
    ] {
        let view = Rc::new(RefCell::new(FullWindowView::new()));
        let frame = Rc::new(RefCell::new(None));
        let (shown, sampling) = (Rc::clone(&view), Rc::clone(&frame));
        let mut framing = PreviewFraming::default();
        let mut fixture = Fixture::new(move |ui| {
            FillPreviewPane::new(&mut shown.borrow_mut(), &mut framing, &Pending::Loading { progress: None }, &Grey)
                .frame(*sampling.borrow())
                .show(ui);
        });
        fixture.room(vec2(420.0, 500.0)).settle();
        view.borrow_mut().set_device_zoom(1.0);
        fixture.settle();
        assert!(commands::fire(fixture.ctx(), command, FireSource::Menu), "queue while the explicit control is enabled");
        if percent >= 100.0 {
            let room = view.borrow().view().rect;
            let scale = percent / 100.0;
            let ppp = f64::from(fixture.ctx().pixels_per_point());
            *frame.borrow_mut() = Some(Rect::new(0.0, 0.0, f64::from(room.width()) * ppp / scale, f64::from(room.height()) * ppp / scale));
        } else {
            // A canvas wheel zoom at or below the explicit minimum must not be raised by queued Zoom Out.
            view.borrow_mut().set_device_zoom(percent / 100.0);
        }
        fixture.idle(1);
        assert!(
            (view.borrow().zoom_percent() - expected).abs() < 1e-6,
            "{command:?} queued before {percent}% reframing ends at {expected}%: {:?}",
            view.borrow()
        );
    }
}

/// A real rail flyout, not a separate fifth slot: both opening gestures share the order and remember the choice.
#[trial]
fn the_fill_lasso_flyout_remembers_its_polygonal_tool() {
    let mut rig = Rig::new(FillSettings::default(), FillLimits::new(10, 1000));
    let lasso = rig.fixture.by_label("Lasso Tool").expect("the Lasso slot shows");
    let at = lasso.center();
    rig.fixture.frame(vec![pointer::moved(at)]);
    rig.fixture.frame(vec![pointer::secondary(at, true)]);
    rig.fixture.frame(vec![pointer::secondary(at, false)]);
    rig.fixture.idle(3);
    let rows = rig.fixture.by_role(Role::MENU_ITEM_CHECK_BOX);
    let names: Vec<_> = rows.iter().map(|row| rig.fixture.tree().name_of(row.node)).collect();
    assert_eq!(names, [Some("Lasso Tool"), Some("Polygonal Lasso Tool")]);
    rig.fixture.click(&rows[1]).idle(2);
    assert_eq!(rig.tool(), "polygonalLasso");

    let hand = rig.fixture.by_label("Hand Tool").expect("the Hand slot shows");
    rig.fixture.click(&hand).idle(2);
    assert_eq!(rig.tool(), "hand");
    // Rail clicks select tools without taking keyboard focus. Establish the real keyboard target
    // after the flyout before testing the workspace's letter shortcut.
    rig.fixture.access(craft_ui::testing::focus::AccessActionKind::Focus, &hand).idle(2);
    assert_eq!(craft_ui::testing::access::focused_key(rig.fixture.tree()), hand.node, "the Hand button owns keyboard focus");
    rig.fixture.key(egui::Key::L, NONE).idle(2);
    assert_eq!(rig.tool(), "polygonalLasso", "L recalls the selected member of the Lasso slot");

    let polygon = rig.fixture.by_label("Polygonal Lasso Tool").expect("the slot shows its last choice");
    rig.fixture.press(&polygon).advance(0.7).idle(3);
    let rows = rig.fixture.by_role(Role::MENU_ITEM_CHECK_BOX);
    let names: Vec<_> = rows.iter().map(|row| rig.fixture.tree().name_of(row.node)).collect();
    assert_eq!(names, [Some("Lasso Tool"), Some("Polygonal Lasso Tool")], "holding opens the same ordered flyout");
    rig.fixture.frame(vec![pointer::moved(rows[0].center())]);
    rig.fixture.release_at(rows[0].center()).idle(2);
    assert_eq!(rig.tool(), "lasso");
    rig.set("tool", serde_json::json!("hand"));
    rig.fixture.idle(2);
    let lasso = rig.fixture.by_label("Lasso Tool").expect("the slot keeps the last freehand choice");
    rig.fixture.click(&lasso).idle(2);
    assert_eq!(rig.tool(), "lasso");

    // A named command selects that member; only the plain letter recalls the slot's last choice.
    for source in [FireSource::Automation, FireSource::Menu] {
        for (command, expected) in [(FillCommands::PolygonalLasso, "polygonalLasso"), (FillCommands::Lasso, "lasso")] {
            assert!(commands::fire(rig.fixture.ctx(), command, source), "the explicit member command is queued");
            rig.fixture.frame(Vec::new()).idle(2);
            assert_eq!(rig.tool(), expected, "an explicit {source:?} command selects its named member");
            assert!(commands::fire(rig.fixture.ctx(), FillCommands::Hand, source));
            rig.fixture.frame(Vec::new()).idle(2);
            assert_eq!(rig.tool(), "hand");
            let hand = rig.fixture.by_label("Hand Tool").expect("the Hand tool remains available");
            rig.fixture.access(craft_ui::testing::focus::AccessActionKind::Focus, &hand).idle(2);
            rig.fixture.key(egui::Key::L, NONE).idle(2);
            assert_eq!(rig.tool(), expected, "L recalls the last explicitly selected member");
        }
    }
}

/// Clicks survive their releases, close once, and reach the same operation/history path as a freehand lasso.
#[trial]
fn polygonal_fill_commits_each_bar_mode_as_one_edit() {
    for (mode, label, closing) in [
        (SelectionOperation::New, "New selection", 0),
        (SelectionOperation::Add, "Add to selection", 1),
        (SelectionOperation::Subtract, "Subtract from selection", 2),
        (SelectionOperation::Intersect, "Intersect with selection", 3),
    ] {
        let mut rig = Rig::new(FillSettings::default(), FillLimits::new(10, 1000));
        rig.set("tool", serde_json::json!("polygonalLasso"));
        rig.fixture.idle(2);
        assert_eq!(rig.tool(), "polygonalLasso", "the control route reports its selected tool");
        let choice = rig.fixture.by_label(label).expect("the polygon uses the Lasso's mode buttons");
        rig.fixture.click(&choice).idle(2);
        let a = rig.canvas() + vec2(-40.0, -30.0);
        let b = rig.canvas() + vec2(35.0, -30.0);
        let c = rig.canvas() + vec2(0.0, 40.0);
        for at in [a, b, c] {
            rig.fixture.click_at(at);
            assert!(rig.with(|workspace| workspace.session().fill_edits.is_empty()), "a release does not close the polygon");
        }
        assert!(!rig.events().iter().any(|event| matches!(event, FillEvent::FillArea(_))));
        match closing {
            0 => {
                rig.fixture.click_at(a);
            }
            1 => {
                rig.fixture.click_at(c);
            }
            2 => {
                rig.fixture.key(egui::Key::Enter, NONE);
            }
            _ => {
                let d = rig.canvas() + vec2(60.0, 30.0);
                rig.fixture.click_at(d);
                rig.fixture.click_at(d);
            }
        }
        rig.fixture.idle(2);
        assert!(rig.host.borrow().is_open::<Hosted>(), "Enter closes the polygon, not the workspace");
        let edits: Vec<_> = rig
            .events()
            .into_iter()
            .filter_map(|event| match event {
                FillEvent::FillArea(edit) => Some(edit),
                _ => None,
            })
            .collect();
        assert_eq!(edits.len(), 1, "one completed polygon is one fill-area event");
        let correct_mode = matches!(
            (&edits[0], mode),
            (FillAreaEdit::New { .. }, SelectionOperation::New)
                | (FillAreaEdit::Add { .. }, SelectionOperation::Add)
                | (FillAreaEdit::Subtract { .. }, SelectionOperation::Subtract)
                | (FillAreaEdit::Intersect { .. }, SelectionOperation::Intersect)
        );
        assert!(correct_mode, "the bar's operation survives every click: {edits:?}");
        let points = match &edits[0] {
            FillAreaEdit::New { points, .. }
            | FillAreaEdit::Add { points, .. }
            | FillAreaEdit::Subtract { points, .. }
            | FillAreaEdit::Intersect { points, .. } => points,
            _ => panic!("the pointer committed a polygon"),
        };
        assert_eq!(points.len(), if closing == 3 { 4 } else { 3 }, "only clicked vertices enter the edit");
        assert!((points[0][1] - points[1][1]).abs() < 1e-6, "the horizontal edge stays horizontal");
        assert!(points[0][0] < points[2][0] && points[2][0] < points[1][0] && points[2][1] > points[0][1], "the third corner stays below that edge");
        assert_eq!(rig.with(|workspace| workspace.session().fill_edits.clone()), edits);
        rig.with(ContentAwareFillWorkspace::undo);
        assert!(rig.with(|workspace| workspace.session().fill_edits.is_empty()), "one undo removes the whole polygon");
        rig.with(ContentAwareFillWorkspace::redo);
        assert_eq!(rig.with(|workspace| workspace.session().fill_edits.clone()), edits, "redo restores the same edit");
    }

    // A double-click on the last vertex closes on its first press. Its continuation must not
    // leave a new one-point draft that steals the next independent polygon's starting point.
    let mut rig = Rig::new(FillSettings::default(), FillLimits::new(10, 1000));
    rig.set("tool", serde_json::json!("polygonalLasso"));
    rig.fixture.idle(2);
    let new_selection = rig.fixture.by_label("New selection").expect("the polygon's operation is explicit");
    rig.fixture.click(&new_selection).idle(2);
    let a = rig.canvas() + vec2(-40.0, -30.0);
    let b = rig.canvas() + vec2(35.0, -30.0);
    let c = rig.canvas() + vec2(0.0, 40.0);
    for at in [a, b, c] {
        rig.fixture.click_at(at);
    }
    let click_delay = rig.fixture.ctx().options(|options| options.input_options.max_double_click_delay);
    rig.fixture.advance(click_delay + 1.0);
    for _ in 0..2 {
        rig.fixture.frame(vec![pointer::moved(c)]);
        rig.fixture.frame(vec![pointer::press(c)]);
        rig.fixture.frame(vec![pointer::release(c)]);
    }
    rig.fixture.idle(2);
    let first = rig.with(|workspace| workspace.session().fill_edits.clone());
    assert_eq!(first.len(), 1, "the proximity double-click commits only one polygon");
    let FillAreaEdit::New { points: first_points, .. } = &first[0] else {
        panic!("the first polygon uses New selection");
    };
    assert_eq!(first_points.len(), 3);

    // Start a separate three-corner polygon, at a point one quarter along the old top edge.
    rig.fixture.advance(click_delay + 1.0);
    for at in [a + (b - a) * 0.25, a + (b - a) * 0.75, rig.canvas() + vec2(0.0, 10.0)] {
        rig.fixture.click_at(at);
    }
    rig.fixture.key(egui::Key::Enter, NONE).idle(2);
    let edits = rig.with(|workspace| workspace.session().fill_edits.clone());
    assert_eq!(edits.len(), 2, "the next independent polygon commits separately");
    let FillAreaEdit::New { points, .. } = &edits[1] else {
        panic!("the next polygon keeps New selection");
    };
    assert_eq!(points.len(), 3, "no continuation vertex leaks into the next polygon");
    let expected_start = [first_points[0][0] * 0.75 + first_points[1][0] * 0.25, first_points[0][1]];
    assert!(
        (points[0][0] - expected_start[0]).abs() < 1e-3 && (points[0][1] - expected_start[1]).abs() < 1e-3,
        "the next polygon starts at the new click, not at the old closing vertex"
    );
}

#[trial]
fn polygonal_fill_cmd_click_closes_at_the_point_with_the_first_vertex_operation() {
    let mut rig = Rig::new(FillSettings::default(), FillLimits::new(10, 1000));
    rig.set("tool", serde_json::json!("polygonalLasso"));
    rig.fixture.idle(2);
    let subtract = rig.fixture.by_label("Subtract from selection").expect("the lasso bar exposes Subtract");
    rig.fixture.click(&subtract).idle(2);

    let a = rig.canvas() + vec2(-40.0, -30.0);
    let b = rig.canvas() + vec2(35.0, -30.0);
    let c = rig.canvas() + vec2(0.0, 40.0);
    rig.fixture.click_at(a);
    rig.fixture.click_at(b);
    assert!(rig.with(|workspace| workspace.session().fill_edits.is_empty()), "ordinary releases leave the polygon open");

    let add = rig.fixture.by_label("Add to selection").expect("the lasso bar exposes Add");
    rig.fixture.click(&add).idle(2);
    rig.fixture.hold(Modifiers::COMMAND);
    rig.fixture.click_at(c).idle(2);
    rig.fixture.hold(NONE);

    let edits = rig.with(|workspace| workspace.session().fill_edits.clone());
    assert_eq!(edits.len(), 1, "Cmd-click commits one polygon");
    let FillAreaEdit::Subtract { points, .. } = &edits[0] else {
        panic!("the operation remains the one captured at the first vertex");
    };
    assert_eq!(points.len(), 3, "Cmd-click contributes its closing point");
}

#[trial]
fn polygonal_fill_two_point_closure_releases_pending_preview() {
    let mut rig = Rig::new(FillSettings::default(), FillLimits::new(10, 1000));
    rig.fixture.host(Arc::new(craft_host::Host::builder(craft_host::AppInfo { id: "trial", name: "Trial", version: "0" }).build()));
    rig.set("tool", serde_json::json!("polygonalLasso"));
    rig.fixture.idle(2);
    assert!(rig.preview_jobs() > 0, "the fixture host starts the initial preview job");
    let a = rig.canvas() + vec2(-40.0, -30.0);
    let b = rig.canvas() + vec2(35.0, -30.0);
    let c = rig.canvas() + vec2(0.0, 40.0);

    rig.fixture.click_at(a).click_at(b);
    assert!(rig.with(|workspace| workspace.session().fill_edits.is_empty()), "the open two-point line has not made a fill edit");
    assert_ne!(
        rig.with(|workspace| workspace.settings().color_adaptation),
        ColorAdaptation::High,
        "the preview change uses a distinct fill parameter"
    );
    let preview_jobs_before = rig.preview_jobs();
    rig.set("colorAdaptation", serde_json::json!("high"));
    rig.fixture.idle(2);
    assert_eq!(
        rig.with(|workspace| workspace.settings().color_adaptation),
        ColorAdaptation::High,
        "the fill parameter changed while the polygon stayed open"
    );
    assert_eq!(rig.preview_jobs(), preview_jobs_before, "an open polygon suppresses its changed preview request");

    let canvas = rig.fixture.by_role(Role::CANVAS).into_iter().next().expect("the workspace shows a canvas");
    rig.fixture.access(craft_ui::testing::focus::AccessActionKind::Focus, &canvas).idle(2);
    assert_eq!(craft_ui::testing::access::focused_key(rig.fixture.tree()), canvas.node, "the canvas receives Enter");
    rig.fixture.key(egui::Key::Enter, NONE).idle(2);
    assert!(rig.with(|workspace| workspace.session().fill_edits.is_empty()), "a two-point line does not make a fill edit");
    assert!(rig.preview_jobs() > preview_jobs_before, "two-point closure starts the changed preview job");

    // The pointer's double-click path also produces ClosedLine and must release the pending preview.
    let click_delay = rig.fixture.ctx().options(|options| options.input_options.max_double_click_delay);
    rig.fixture.advance(click_delay + 1.0);
    rig.fixture.click_at(a).click_at(b);
    let pointer_preview_jobs_before = rig.preview_jobs();
    rig.set("colorAdaptation", serde_json::json!("none"));
    rig.fixture.idle(2);
    assert_eq!(
        rig.with(|workspace| workspace.settings().color_adaptation),
        ColorAdaptation::None,
        "the second fill parameter changed while the polygon stayed open"
    );
    assert_eq!(rig.preview_jobs(), pointer_preview_jobs_before, "an open two-point line suppresses its changed preview request");
    // Keep the first b click below separate from this pair so these releases produce the double-click.
    rig.fixture.advance(click_delay + 1.0);
    for _ in 0..2 {
        rig.fixture.frame(vec![pointer::moved(b)]);
        rig.fixture.frame(vec![pointer::press(b)]);
        rig.fixture.frame(vec![pointer::release(b)]);
    }
    rig.fixture.idle(2);
    assert!(rig.with(|workspace| workspace.session().fill_edits.is_empty()), "a two-point double-click does not make a fill edit");
    assert!(rig.preview_jobs() > pointer_preview_jobs_before, "pointer closure starts the changed preview job");

    rig.fixture.advance(click_delay + 1.0);
    for at in [a, b, c] {
        rig.fixture.click_at(at);
    }
    rig.fixture.key(egui::Key::Enter, NONE).idle(2);
    let edits = rig.with(|workspace| workspace.session().fill_edits.clone());
    assert_eq!(edits.len(), 1, "the next polygon remains an independent fill edit");
}

#[trial]
fn polygonal_fill_retracts_and_cancels_without_committing_a_partial_edit() {
    let mut rig = Rig::new(FillSettings::default(), FillLimits::new(10, 1000));
    rig.set("tool", serde_json::json!("polygonalLasso"));
    rig.fixture.idle(2);
    let a = rig.canvas() + vec2(-40.0, -30.0);
    let b = rig.canvas() + vec2(35.0, -30.0);
    let c = rig.canvas() + vec2(0.0, 40.0);
    for retract in 0..3 {
        for at in [a, b, c] {
            rig.fixture.click_at(at);
        }
        match retract {
            0 => {
                rig.fixture.key(egui::Key::Backspace, NONE);
            }
            1 => {
                rig.fixture.key(egui::Key::Delete, NONE);
            }
            _ => {
                rig.fixture.frame(vec![pointer::secondary(c, true)]);
                rig.fixture.frame(vec![pointer::secondary(c, false)]);
                assert!(rig.fixture.by_role(Role::MENU).is_empty(), "the secondary click retracts, rather than opening a menu");
            }
        }
        rig.fixture.key(egui::Key::Enter, NONE);
        assert!(rig.host.borrow().is_open::<Hosted>());
        assert!(rig.with(|workspace| workspace.session().fill_edits.is_empty()), "each retract leaves only two vertices, which cannot commit");
    }

    for at in [a, b, c] {
        rig.fixture.click_at(at);
    }
    rig.fixture.key(egui::Key::Escape, NONE);
    assert!(rig.host.borrow().is_open::<Hosted>(), "Escape drops the outline before it can close the workspace");
    assert!(rig.with(|workspace| workspace.session().fill_edits.is_empty()));
    for at in [a, b, c] {
        rig.fixture.click_at(at);
    }
    rig.fixture.key(egui::Key::H, NONE).idle(2);
    assert_eq!(rig.tool(), "hand", "tool letters still work between polygon clicks");
    assert!(rig.with(|workspace| workspace.session().fill_edits.is_empty()));
    rig.set("tool", serde_json::json!("polygonalLasso"));
    rig.fixture.idle(2);
    for at in [a, b, c] {
        rig.fixture.click_at(at);
    }
    rig.set("tool", serde_json::json!("lasso"));
    rig.fixture.idle(2);
    assert!(rig.with(|workspace| workspace.session().fill_edits.is_empty()), "a tool switch drops the unfinished polygon");
    let through = [b, c, a];
    rig.stroke(a, &through, NONE);
    assert_eq!(rig.with(|workspace| workspace.session().fill_edits.len()), 1, "freehand still closes on release");
}

#[trial]
fn polygonal_fill_uses_the_existing_edit_limits() {
    let mut rig = Rig::new(FillSettings::default(), FillLimits::new(10, 2));
    rig.set("tool", serde_json::json!("polygonalLasso"));
    rig.fixture.idle(2);
    for delta in [vec2(-40.0, -30.0), vec2(35.0, -30.0), vec2(0.0, 40.0)] {
        let at = rig.canvas() + delta;
        rig.fixture.click_at(at);
    }
    rig.fixture.key(egui::Key::Enter, NONE);
    assert!(rig.with(|workspace| workspace.session().fill_edits.is_empty()));
    assert!(rig.events().iter().any(|event| matches!(event, FillEvent::Refused(FillLimit::Vertices(2)))), "the existing refusal reaches the host");
}
