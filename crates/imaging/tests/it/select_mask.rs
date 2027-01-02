//! Tests of the Select and Mask workspace: its tools, session, panel and keys.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use craft_behavior::{CancelReason, PixelSize};
use craft_host::{AppInfo, Host, InlineJobs};
use craft_imaging::trace::MaskSource;
use craft_imaging::ui::mask_view::{MaskViewChange, MaskViewControls, MaskViewMode, MaskViewState};
use craft_imaging::ui::select_mask::{
    EditMode, EditPhase, LimitRefused, OutputTo, RefineSettings, RefineStroke, SelectMaskBar, SelectMaskEdit, SelectMaskEvent, SelectMaskLimits,
    SelectMaskOp, SelectMaskOpen, SelectMaskPanel, SelectMaskPreviewRequest, SelectMaskSession, SelectMaskSettings, SelectMaskSource, SelectMaskTool,
    SelectMaskToolOptions, SelectMaskWorkspace,
};
use craft_imaging::ui::wide_angle::PreviewDone;
use craft_ui::canvas::{PixelRect, RasterSource};
use craft_ui::dialog::{DialogHost, HostedWorkspace, StackDialog as _};
use craft_ui::primitives::Revision;
use craft_ui::runtime::access::Role;
use craft_ui::runtime::env::Env;
use craft_ui::runtime::pending::Job;
use craft_ui::testing::focus::{AccessActionKind, access_request_on, key_release};
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Color32, ColorImage, Key, Modifiers, Pos2, Vec2};

use super::momentary_zoom::{self, has_marquee};

/// The check box that limits the targets and the list of the targets, both used in one pass: the list goes on from the
/// target that the check box left, to one that the check box allows.
#[trial]
fn a_target_picked_as_decontaminate_turns_on_is_one_that_it_allows() {
    let held = Rc::new(RefCell::new(RefineSettings::default()));
    let shown = Rc::clone(&held);
    let (mut settings, mut view) = (SelectMaskSettings::default(), MaskViewState::default());
    let mut fixture = Fixture::new(move |ui| {
        let _ = SelectMaskPanel::new(&mut settings, &mut shown.borrow_mut(), &mut view).show(ui);
    });
    fixture.room(Vec2::new(400.0, 1600.0)).settle();
    let list = fixture
        .by_role(Role::COMBO_BOX)
        .into_iter()
        .find(|list| fixture.tree().name_of(list.node).is_some_and(|name| name.starts_with("Output To")))
        .expect("the Output To list");
    fixture.click(&list).key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(*held.borrow(), RefineSettings::default(), "opening and closing the list changes nothing");
    let check = fixture.by_label("Decontaminate Colors").expect("the check box");
    fixture.frame(vec![access_request_on(AccessActionKind::Click, &check), key_press(Key::ArrowDown, Modifiers::NONE)]).settle();
    let allowed = |case: &str| {
        let left = held.borrow();
        assert!(left.decontaminate, "{case}: the check box is on");
        assert!(left.output.allowed(true), "{case}: {:?} is a target for it", left.output);
    };
    allowed("an arrow key in the closed list");
    // The check box moves the output to New Layer, and the arrow key goes on from there.
    assert_eq!(held.borrow().output, OutputTo::NewDocument, "the arrow key applies the next allowed target");

    // Escape in the open list as the check box turns on: the target from before, Selection, is none of its targets.
    *held.borrow_mut() = RefineSettings::default();
    fixture.settle();
    fixture.click(&list).settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_ne!(held.borrow().output, RefineSettings::default().output, "the arrow key applies another target");
    fixture.frame(vec![access_request_on(AccessActionKind::Click, &check), key_press(Key::Escape, Modifiers::NONE)]).settle();
    allowed("Escape in the open list");
}

/// The document's size in pixels.
const DOCUMENT: [u32; 2] = [800, 600];

/// The edit limits the workspace opens with.
const LIMITS: SelectMaskLimits = SelectMaskLimits::new(3, 10, 2, 4);

// ---- The workspace, on a fixture ----

/// A solid picture.
struct Solid {
    size: PixelSize,
}

impl RasterSource for Solid {
    fn size(&self) -> PixelSize {
        self.size
    }

    fn revision(&self) -> Revision {
        Revision::new(1)
    }

    fn damage(&self, _: Revision) -> Option<PixelRect> {
        None
    }

    fn read(&self, _: PixelRect, _: u32, out: &mut ColorImage) {
        out.pixels.fill(Color32::from_rgb(40, 120, 200));
    }
}

/// The app's side: a picture and a count of the preview jobs asked for.
struct Source {
    image: Solid,
    jobs: Arc<AtomicUsize>,
}

impl SelectMaskSource for Source {
    fn view(&self) -> &dyn RasterSource {
        &self.image
    }

    fn image(&self) -> &dyn RasterSource {
        &self.image
    }

    fn ants(&self) -> Option<(&dyn MaskSource, u32)> {
        None
    }

    fn preview_job(&self, _: &SelectMaskPreviewRequest) -> Job<PreviewDone, String> {
        self.jobs.fetch_add(1, Ordering::SeqCst);
        Job::new(|_, _| Ok(PreviewDone::new(Duration::ZERO)))
    }
}

/// What the app keeps: the dialog host that owns the workspace, and the events it took from it.
struct App {
    host: DialogHost,
    events: Vec<SelectMaskEvent>,
}

impl App {
    /// The hosted workspace.
    fn hosted(&self) -> &HostedWorkspace<SelectMaskWorkspace> {
        self.host.get::<HostedWorkspace<SelectMaskWorkspace>>().expect("the workspace is open")
    }
}

/// The workspace over a solid picture, settled.
// A pass's `WorkspaceCx` is built by the host only, so this runs the workspace on a `DialogHost`.
fn open() -> (Fixture, Rc<RefCell<App>>, Arc<AtomicUsize>) {
    let jobs = Arc::new(AtomicUsize::new(0));
    let size = PixelSize::new(DOCUMENT[0], DOCUMENT[1]);
    let source: Arc<dyn SelectMaskSource> = Arc::new(Source { image: Solid { size }, jobs: Arc::clone(&jobs) });
    let mut host = DialogHost::new();
    host.open(HostedWorkspace::new(SelectMaskWorkspace::new(SelectMaskOpen::new(DOCUMENT, "Photo", LIMITS)), source));
    let app = Rc::new(RefCell::new(App { host, events: Vec::new() }));
    let shown = Rc::clone(&app);
    let mut fixture = Fixture::new(move |ui| {
        let mut app = shown.borrow_mut();
        app.host.run(ui);
        let taken = app.host.get_mut::<HostedWorkspace<SelectMaskWorkspace>>().map(HostedWorkspace::take_events).unwrap_or_default();
        app.events.extend(taken);
    });
    fixture.host(Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).jobs(Arc::new(InlineJobs)).build()));
    fixture.room(Vec2::new(1200.0, 900.0));
    fixture.settle();
    (fixture, app, jobs)
}

fn canvas_point(fixture: &Fixture, offset: Vec2) -> Pos2 {
    let canvas = fixture.by_role(Role::CANVAS).into_iter().next().expect("the workspace shows a canvas");
    canvas.center() + offset
}

fn press_label(fixture: &mut Fixture, label: &str) {
    let target = fixture.by_label(label).unwrap_or_else(|| panic!("a control named {label}"));
    fixture.click(&target);
    fixture.settle();
}

/// Sets `list` on the hosted workspace, as `ui.dialog.set` does.
fn set_list(fixture: &Fixture, app: &Rc<RefCell<App>>, list: &[(&str, serde_json::Value)]) -> Result<(), String> {
    let list: Vec<_> = list.iter().map(|(field, value)| ((*field).to_owned(), value.clone())).collect();
    let mut app = app.borrow_mut();
    app.host.get_mut::<HostedWorkspace<SelectMaskWorkspace>>().expect("the workspace is open").set_json_fields(fixture.ctx(), &list)
}

/// The refused list's last edit goes past the limit of three. The edits, the step Redo goes to, the settings and the bar
/// stay as they were, the panel shows no limit, and the app hears of none of it.
#[trial]
fn a_refused_list_leaves_select_and_mask_and_its_history() {
    let (mut fixture, app, _) = open();
    let yes = serde_json::json!(true);
    assert_eq!(set_list(&fixture, &app, &[("invert", yes.clone()), ("clearSelection", yes.clone()), ("undo", yes.clone())]), Ok(()));
    let brush = [("tool", serde_json::json!("brush"))];
    let brush_size = || app.borrow().hosted().json_fields().expect("the workspace has fields")["size"].clone();
    assert_eq!(set_list(&fixture, &app, &brush), Ok(()));
    let size_before = brush_size();
    assert_eq!(set_list(&fixture, &app, &[("tool", serde_json::json!("quick"))]), Ok(()));
    fixture.settle();
    app.borrow_mut().events.clear();
    let shown = |fixture: &Fixture| fixture.texts().iter().map(|run| run.text.clone()).collect::<Vec<_>>();
    let texts = shown(&fixture);

    let state = || {
        let app = app.borrow();
        (app.hosted().json_fields(), app.hosted().workspace().session().clone())
    };
    let before = state();
    let list = [
        ("tool", serde_json::json!("brush")),
        ("size", serde_json::json!(80.0)),
        ("mode", serde_json::json!("subtract")),
        ("hideView", yes.clone()),
        ("invert", yes.clone()),
        ("selectSubject", yes.clone()),
        ("invert", yes.clone()),
    ];
    let limit = LimitRefused::Edits(3).message(&Env::of_root(fixture.ctx()));
    assert_eq!(set_list(&fixture, &app, &list), Err(limit), "a fourth edit is past the limit");
    assert_eq!(state(), before);
    fixture.settle();
    assert_eq!(app.borrow().events, Vec::new(), "the app hears of no edit");
    assert_eq!(shown(&fixture), texts, "the panel shows no limit");
    assert_eq!(set_list(&fixture, &app, &brush), Ok(()));
    assert_eq!(brush_size(), size_before, "the brush keeps its size from before the list");
    assert_eq!(set_list(&fixture, &app, &[("redo", yes)]), Ok(()));
    assert_eq!(state().1.edits, [SelectMaskEdit::Invert, SelectMaskEdit::Clear], "Redo still brings back the undone edit");
}

/// A stroke under way goes on through a refused list whose undo abandoned it. A refused list whose tool ended it in the
/// tool host leaves it canceled, and the app hears of the cancel once. A polygon between clicks stays open.
#[trial]
fn a_refused_list_during_a_gesture_keeps_it_or_reports_its_cancel() {
    let (mut fixture, app, _) = open();
    let unknown = ("noSuchField", serde_json::json!(1));
    let edits = || app.borrow().hosted().workspace().session().edits.len();
    let at = canvas_point(&fixture, Vec2::ZERO);
    let to = at + Vec2::X * 30.0;
    let press = |fixture: &mut Fixture| {
        fixture.frame(vec![pointer::moved(at)]);
        fixture.frame(vec![pointer::press(at)]);
        fixture.frame(vec![pointer::moved(to)]);
        app.borrow_mut().events.clear();
    };
    let ended = |events: &[SelectMaskEvent]| {
        events.iter().filter(|event| !matches!(event, SelectMaskEvent::Edit(EditPhase::Update { .. }))).cloned().collect::<Vec<_>>()
    };
    press(&mut fixture);
    assert!(set_list(&fixture, &app, &[("undo", serde_json::json!(true)), unknown.clone()]).is_err());
    fixture.frame(vec![pointer::release(to)]);
    fixture.idle(1);
    let events = ended(&app.borrow().events);
    assert!(matches!(events.as_slice(), [SelectMaskEvent::Edit(EditPhase::Commit { .. })]), "the release commits the stroke: {events:?}");
    assert_eq!(edits(), 1);

    press(&mut fixture);
    fixture.settle();
    assert!(!fixture.ctx().has_requested_repaint(), "a resting stroke asks for no pass");
    assert!(set_list(&fixture, &app, &[("tool", serde_json::json!("hand")), unknown.clone()]).is_err());
    assert!(fixture.ctx().has_requested_repaint(), "the cancel waits for a pass");
    fixture.frame(vec![pointer::release(to)]);
    fixture.idle(1);
    let events = ended(&app.borrow().events);
    assert!(matches!(events.as_slice(), [SelectMaskEvent::Edit(EditPhase::Cancel { reason: CancelReason::Removed, .. })]), "{events:?}");
    assert_eq!(edits(), 1, "the canceled stroke is not recorded");

    assert_eq!(set_list(&fixture, &app, &[("tool", serde_json::json!("polygonalLasso"))]), Ok(()));
    fixture.settle();
    fixture.click_at(at).click_at(to);
    assert!(set_list(&fixture, &app, &[("tool", serde_json::json!("brush")), unknown]).is_err());
    fixture.click_at(at + Vec2::Y * 40.0).key(Key::Enter, Modifiers::NONE).idle(1);
    assert_eq!(edits(), 2, "the polygon's first two corners were kept");
}

/// A tool set while Cmd+Space drags a zoom rectangle ends that drag, though the canvas keeps the momentary Zoom.
#[trial]
fn a_tool_set_during_a_momentary_zoom_drag_removes_its_marquee() {
    let (mut fixture, app, _) = open();
    app.borrow_mut()
        .host
        .get_mut::<HostedWorkspace<SelectMaskWorkspace>>()
        .expect("the workspace is open")
        .workspace_mut()
        .navigation(momentary_zoom::navigation());
    assert_eq!(set_list(&fixture, &app, &[("tool", serde_json::json!("hand"))]), Ok(()));
    fixture.settle();
    // A click focuses the canvas, and the Hand records nothing for it.
    let at = canvas_point(&fixture, Vec2::new(-40.0, -25.0));
    fixture.click_at(at).settle();

    let rect = momentary_zoom::drag(&mut fixture, at);
    assert_eq!(set_list(&fixture, &app, &[("tool", serde_json::json!("brush"))]), Ok(()));
    assert!(!has_marquee(&fixture.frame_shapes(), rect), "the ended drag draws no marquee while its key is held");
}

#[trial]
fn select_mask_preview_is_asked_for_only_when_it_changes() {
    let (mut fixture, app, jobs) = open();
    let first = jobs.load(Ordering::SeqCst);
    assert_eq!(first, 1, "one preview for the opening state");
    fixture.frame(vec![pointer::moved(canvas_point(&fixture, Vec2::ZERO))]);
    fixture.settle();
    assert_eq!(jobs.load(Ordering::SeqCst), first, "hovering changes nothing");
    press_label(&mut fixture, "Invert");
    assert_eq!(jobs.load(Ordering::SeqCst), first + 1, "an edit asks for a new preview");
    let size = PixelSize::new(DOCUMENT[0], DOCUMENT[1]);
    let edited: Arc<dyn SelectMaskSource> = Arc::new(Source { image: Solid { size }, jobs: Arc::clone(&jobs) });
    app.borrow_mut().host.get_mut::<HostedWorkspace<SelectMaskWorkspace>>().expect("the workspace is open").set_source(edited);
    fixture.settle();
    assert_eq!(jobs.load(Ordering::SeqCst), first + 2, "a document edit asks for a new preview of the same request");
}

/// Escape in the Opacity field puts the view's opacity back with its fraction, in the state and in the change that the app
/// gets. After the app showed another view with the typed opacity, it leaves that view alone.
#[trial]
fn escape_in_the_opacity_field_changes_only_the_view_that_was_edited() {
    let (edited, other) = (MaskViewMode::Overlay, MaskViewMode::OnBlack);
    for (app_switches, expected) in [(false, [Some(50.25), Some(70.0)]), (true, [Some(70.0), Some(70.0)])] {
        let mut start = MaskViewState::default();
        start.apply(MaskViewChange::Mode(edited));
        start.apply(MaskViewChange::Opacity(edited, 50.25));
        start.set_opacity(other, 70.0);
        let state = Rc::new(RefCell::new(start));
        let last = Rc::new(RefCell::new(None));
        let (shown, reported) = (Rc::clone(&state), Rc::clone(&last));
        let mut fixture = Fixture::new(move |ui| {
            if let Some(change) = MaskViewControls::new(&mut shown.borrow_mut()).show(ui).changed {
                *reported.borrow_mut() = Some(change);
            }
        });
        fixture.settle();
        let field = fixture.by_role(Role::SPIN_BUTTON)[0];
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("70").settle();
        assert_eq!(state.borrow().opacity(edited), Some(70.0), "the typed opacity shows at once");
        if app_switches {
            state.borrow_mut().apply(MaskViewChange::Mode(other));
            fixture.settle();
        }
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        let opacities = [edited, other].map(|mode| state.borrow().opacity(mode));
        assert_eq!(opacities, expected, "the app shows another view: {app_switches}");
        let change = expected[0].map(|percent| MaskViewChange::Opacity(edited, percent));
        assert_eq!(*last.borrow(), change, "the last change that the app gets");
    }
}

/// Escape in the Size field puts back the size of the tool. After the app showed another tool whose size is the typed one, it
/// leaves the size of that tool alone.
#[trial]
fn escape_in_the_size_field_changes_only_the_tool_that_was_edited() {
    for (app_switches, expected) in [(false, [30.0, 45.0]), (true, [45.0, 45.0])] {
        let mut start = SelectMaskToolOptions::default();
        (start.sizes.brush, start.sizes.quick) = (30.0, 45.0);
        let state = Rc::new(RefCell::new((SelectMaskTool::Brush, start)));
        let shown = Rc::clone(&state);
        let mut fixture = Fixture::new(move |ui| {
            let (tool, options) = &mut *shown.borrow_mut();
            let _ = SelectMaskBar::new(*tool, options).show(ui);
        });
        fixture.room(Vec2::new(1200.0, 200.0)).settle();
        let fields = fixture.by_role(Role::SPIN_BUTTON);
        let field = fields.into_iter().find(|field| fixture.tree().name_of(field.node).is_some_and(|name| name.starts_with("Size")));
        fixture.click(&field.expect("the Size field")).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("45").settle();
        let sizes = || [state.borrow().1.sizes.brush, state.borrow().1.sizes.quick];
        assert_eq!(sizes(), [45.0, 45.0], "the typed size shows at once");
        if app_switches {
            state.borrow_mut().0 = SelectMaskTool::Quick;
            fixture.settle();
        }
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(sizes(), expected, "the app shows another tool: {app_switches}");
    }
}

// The view keys work from inside the workspace with no help from the app: K picks Black & White, X held hides the
// view until it is released.
#[trial]
fn select_mask_view_keys_pick_the_view_and_x_held_hides_it() {
    let (mut fixture, app, _) = open();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    fixture.key(Key::K, Modifiers::NONE).settle();
    assert_eq!(app.borrow().hosted().workspace().recipe().mode, MaskViewMode::BlackAndWhite);

    fixture.frame(vec![key_press(Key::X, Modifiers::NONE)]);
    fixture.settle();
    assert!(app.borrow().hosted().workspace().recipe().hidden, "X held hides the view");
    fixture.frame(vec![key_release(Key::X, Modifiers::NONE)]);
    fixture.settle();
    assert!(!app.borrow().hosted().workspace().recipe().hidden, "the release shows it again");
}

// The limits count edits and points over the whole session: a total equal to a limit passes, an edit past it is
// refused with the limit's number and records nothing, and `perform` gives the same refusal.
#[trial]
fn select_mask_limits_refuse_at_the_brush() {
    let lasso = |points: usize| SelectMaskEdit::lasso(vec![[1.0, 2.0]; points], EditMode::Add);
    let refine = |points: usize| RefineStroke::new(vec![[1.0, 2.0]; points], 20.0, EditMode::Add);

    let mut session = SelectMaskSession::default();
    for _ in 0..3 {
        assert_eq!(session.add_edit(lasso(1), &LIMITS), Ok(()));
    }
    assert_eq!(session.add_edit(lasso(1), &LIMITS), Err(LimitRefused::Edits(3)), "three edits are the limit");
    assert_eq!(session.edits.len(), 3, "a refused edit records nothing");

    let mut session = SelectMaskSession::default();
    assert_eq!(session.add_edit(lasso(6), &LIMITS), Ok(()));
    assert_eq!(session.add_edit(lasso(5), &LIMITS), Err(LimitRefused::EditPoints(10)), "6 and 5 points pass the 10-point limit");
    assert_eq!(session.edits.len(), 1);
    assert_eq!(session.add_edit(lasso(4), &LIMITS), Ok(()), "a total equal to the limit passes");

    let mut session = SelectMaskSession::default();
    assert_eq!(session.add_stroke(refine(3), &LIMITS), Ok(()));
    assert_eq!(session.add_stroke(refine(2), &LIMITS), Err(LimitRefused::StrokePoints(4)));
    assert_eq!(session.strokes.len(), 1, "a refused stroke records nothing");
    assert_eq!(session.add_stroke(refine(1), &LIMITS), Ok(()));
    assert_eq!(session.add_stroke(refine(0), &LIMITS), Err(LimitRefused::Strokes(2)), "two strokes are the limit");

    let mut workspace = SelectMaskWorkspace::new(SelectMaskOpen::new(DOCUMENT, "Photo", LIMITS));
    for _ in 0..3 {
        assert_eq!(workspace.perform(SelectMaskOp::Edit(lasso(1))), Ok(()));
    }
    assert_eq!(workspace.perform(SelectMaskOp::Edit(lasso(1))), Err(LimitRefused::Edits(3)));
    assert_eq!(workspace.session().edits.len(), 3, "a refused request records nothing");
}
