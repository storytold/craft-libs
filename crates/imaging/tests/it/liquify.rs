//! Tests of the Liquify workspace: its session, tools and keys, and the canvas gestures.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use craft_behavior::{CancelReason, PixelSize};
use craft_imaging::ui::liquify::{
    BackdropLayering, BackdropMode, LayeredImage, LiquifyBrush, LiquifyEvent, LiquifyMesh, LiquifyOpen, LiquifyPanel, LiquifySettings, LiquifySource,
    LiquifyStep, LiquifyTool, LiquifyWorkspace, MeshSize, StrokeEvent, StrokeRecorder,
};
use craft_ui::canvas::{PixelRect, RasterSource};
use craft_ui::contract::Bind;
use craft_ui::dialog::{DialogHost, FullWindowWorkspace as _, HostedWorkspace, StackDialog as _, dialog_id};
use craft_ui::primitives::Revision;
use craft_ui::runtime::access::Role;
use craft_ui::runtime::memory::{SaveKey, saved_value};
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Color32, ColorImage, Event, Key, Modifiers, Pos2, Vec2};

use super::momentary_zoom::{self, has_marquee};

/// The document's size in pixels.
const DOCUMENT: [u32; 2] = [800, 600];

/// A solid picture.
struct Solid {
    size: PixelSize,
    colour: Color32,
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
        out.pixels.fill(self.colour);
    }
}

/// The app's side: a picture and two layers.
struct Source {
    image: Solid,
}

impl LiquifySource for Source {
    fn picture(&self) -> &dyn RasterSource {
        &self.image
    }

    fn freeze_mask(&self) -> Option<(&dyn RasterSource, u32)> {
        None
    }

    fn mesh(&self, _: MeshSize) -> Option<LiquifyMesh> {
        None
    }

    fn backdrop(&self) -> Option<&dyn RasterSource> {
        None
    }

    fn layers(&self) -> Vec<(u64, String)> {
        vec![(7, "Sky".to_owned()), (9, "Lake".to_owned())]
    }
}

/// What the app keeps: the dialog host that owns the workspace, and the events it took from it.
struct App {
    host: DialogHost,
    events: Vec<LiquifyEvent>,
}

impl App {
    /// The hosted workspace.
    fn hosted(&self) -> &HostedWorkspace<LiquifyWorkspace> {
        self.host.get::<HostedWorkspace<LiquifyWorkspace>>().expect("the workspace is open")
    }
}

/// The workspace over a solid picture, settled.
// A pass's `WorkspaceCx` is built by the host only, so this runs the workspace on a `DialogHost`.
fn open() -> (Fixture, Rc<RefCell<App>>) {
    open_workspace(LiquifyWorkspace::new(LiquifyOpen::new(DOCUMENT, "Photo")))
}

/// The app's source: a solid picture of the document's size.
fn source() -> Arc<dyn LiquifySource> {
    let size = PixelSize::new(DOCUMENT[0], DOCUMENT[1]);
    Arc::new(Source { image: Solid { size, colour: Color32::from_rgb(40, 120, 200) } })
}

/// `workspace` over a solid picture, settled.
fn open_workspace(workspace: LiquifyWorkspace) -> (Fixture, Rc<RefCell<App>>) {
    host_workspace(HostedWorkspace::new(workspace, source()))
}

/// `hosted` on a dialog host, settled.
fn host_workspace(hosted: HostedWorkspace<LiquifyWorkspace>) -> (Fixture, Rc<RefCell<App>>) {
    let mut host = DialogHost::new();
    host.open(hosted);
    let app = Rc::new(RefCell::new(App { host, events: Vec::new() }));
    let shown = Rc::clone(&app);
    let mut fixture = Fixture::new(move |ui| {
        let mut app = shown.borrow_mut();
        app.host.run(ui);
        let taken = app.host.get_mut::<HostedWorkspace<LiquifyWorkspace>>().map(HostedWorkspace::take_events).unwrap_or_default();
        app.events.extend(taken);
    });
    fixture.room(by(1000.0, 900.0));
    fixture.settle();
    (fixture, app)
}

/// The offset `x` points right and `y` points down.
fn by(x: f32, y: f32) -> Vec2 {
    Vec2::X * x + Vec2::Y * y
}

/// The middle of the canvas, moved by `by`.
fn canvas_point(fixture: &Fixture, offset: Vec2) -> Pos2 {
    let canvas = fixture.by_role(Role::CANVAS).into_iter().next().expect("the workspace shows a canvas");
    canvas.center() + offset
}

fn primary(at: Pos2, down: bool) -> Event {
    if down { pointer::press(at) } else { pointer::release(at) }
}

/// Press at `from` with `button`, move to `to` in two steps, release.
fn drag(fixture: &mut Fixture, button: fn(Pos2, bool) -> Event, from: Pos2, to: Pos2) {
    fixture.frame(vec![pointer::moved(from)]);
    fixture.frame(vec![button(from, true)]);
    fixture.frame(vec![pointer::moved(from + (to - from) * 0.5)]);
    fixture.frame(vec![pointer::moved(to)]);
    fixture.frame(vec![button(to, false)]);
    fixture.frame(Vec::new());
}

/// Where the brush resize readout's Diameter label is painted, if it is.
fn diameter_label(fixture: &Fixture) -> Option<Pos2> {
    fixture.texts().iter().find(|run| run.text.starts_with("Diameter")).map(|run| run.rect.min)
}

// photocraft#11702: an Alt + right-drag resizes the brush, and its readout stays beside the circle's centre (the
// press point) while the pointer moves away from it to set the values, rather than following the pointer.
#[trial]
fn liquify_brush_resize_readout_stays_beside_the_circles_centre() {
    let (mut fixture, _app) = open();
    let press = canvas_point(&fixture, by(-100.0, -100.0));
    fixture.hold(Modifiers::ALT);
    fixture.frame(vec![pointer::moved(press)]);
    fixture.frame(vec![pointer::secondary(press, true)]);
    let mut places = Vec::new();
    for offset in [by(60.0, 0.0), by(140.0, 50.0), by(220.0, 120.0)] {
        fixture.frame(vec![pointer::moved(press + offset)]);
        places.push(diameter_label(&fixture));
    }
    fixture.frame(vec![pointer::secondary(press + by(220.0, 120.0), false)]);
    let first = places[0].expect("the resize shows its readout");
    assert!(places.iter().all(|at| *at == Some(first)), "the readout stays in one place: {places:?}");
    assert!(first.distance(press) < 60.0, "beside the press point {press:?}, at {first:?}");
}

/// Presses at `at` and moves 30 points away, leaving the stroke open.
fn open_stroke(fixture: &mut Fixture, at: Pos2) {
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::press(at)]);
    fixture.frame(vec![pointer::moved(at + by(30.0, 0.0))]);
}

#[trial]
fn liquify_undo_mid_stroke_cancels_the_stroke_then_steps() {
    let (mut fixture, app) = open();
    let left = canvas_point(&fixture, by(-40.0, 0.0));
    drag(&mut fixture, primary, left, left + by(80.0, 10.0));
    assert_eq!(app.borrow().hosted().workspace().session().len(), 1);
    let below = canvas_point(&fixture, by(0.0, 40.0));
    open_stroke(&mut fixture, below);
    app.borrow_mut().events.clear();

    fixture.frame(vec![key_press(Key::Z, Modifiers::COMMAND)]);
    let events = app.borrow().events.clone();
    assert!(
        matches!(
            events.as_slice(),
            [LiquifyEvent::Stroke(StrokeEvent::Cancel(CancelReason::UndoDuringGesture)), LiquifyEvent::Replay(steps)] if steps.is_empty()
        ),
        "{events:?}"
    );
    assert!(app.borrow().hosted().workspace().session().is_empty(), "the earlier stroke is undone");
}

/// Sets `list` on the hosted workspace, as `ui.dialog.set` does.
fn set_list(fixture: &Fixture, app: &Rc<RefCell<App>>, list: &[(&str, serde_json::Value)]) -> Result<(), String> {
    let list: Vec<_> = list.iter().map(|(field, value)| ((*field).to_owned(), value.clone())).collect();
    let mut app = app.borrow_mut();
    app.host.get_mut::<HostedWorkspace<LiquifyWorkspace>>().expect("the workspace is open").set_json_fields(fixture.ctx(), &list)
}

/// A refused list leaves the recorded steps, the step Redo goes to, the settings and the preview, and the app hears of
/// none of it.
#[trial]
fn a_refused_list_leaves_liquify_and_its_history() {
    let (mut fixture, app) = open();
    let yes = serde_json::json!(true);
    assert_eq!(set_list(&fixture, &app, &[("maskAll", yes.clone()), ("invertMask", yes.clone())]), Ok(()));
    let undone = app.borrow().hosted().workspace().session().clone();
    assert_eq!(set_list(&fixture, &app, &[("undo", yes.clone())]), Ok(()));
    fixture.settle();
    app.borrow_mut().events.clear();

    let state = || {
        let app = app.borrow();
        let hosted = app.hosted();
        (hosted.json_fields(), hosted.workspace().session().clone(), hosted.workspace().redo_len())
    };
    let before = state();
    assert_eq!((before.1.len(), before.2), (1, 1));
    let list = [
        ("size", serde_json::json!(40.0)),
        ("tool", serde_json::json!("hand")),
        ("preview", serde_json::json!(false)),
        ("maskNone", yes.clone()),
        ("noSuchField", yes.clone()),
    ];
    let refused = set_list(&fixture, &app, &list);
    assert!(refused.as_ref().is_err_and(|message| message.contains("noSuchField")), "the unknown field refuses the list: {refused:?}");
    assert_eq!(state(), before);
    fixture.settle();
    assert_eq!(app.borrow().events, Vec::new(), "the app hears of no step and no setting");
    assert_eq!(set_list(&fixture, &app, &[("redo", yes)]), Ok(()));
    assert_eq!(state().1, undone, "Redo still brings back the undone step");
}

/// A stroke under way goes on through a refused list whose undo abandoned it. A refused list whose tool ended it in the
/// tool host leaves it canceled, and the app hears of the cancel once.
#[trial]
fn a_refused_list_during_a_stroke_keeps_it_or_reports_its_cancel() {
    let (mut fixture, app) = open();
    let unknown = ("noSuchField", serde_json::json!(1));
    let at = canvas_point(&fixture, by(-40.0, 0.0));
    open_stroke(&mut fixture, at);
    app.borrow_mut().events.clear();
    assert!(set_list(&fixture, &app, &[("undo", serde_json::json!(true)), unknown.clone()]).is_err());
    fixture.frame(vec![pointer::release(at + by(30.0, 0.0))]);
    fixture.idle(1);
    let events = std::mem::take(&mut app.borrow_mut().events);
    assert!(matches!(events.as_slice(), [.., LiquifyEvent::Stroke(StrokeEvent::Commit(_))]), "the release commits the stroke: {events:?}");
    assert!(!events.iter().any(|event| matches!(event, LiquifyEvent::Stroke(StrokeEvent::Cancel(_)))), "{events:?}");
    assert_eq!(app.borrow().hosted().workspace().session().len(), 1);

    open_stroke(&mut fixture, at);
    fixture.settle();
    app.borrow_mut().events.clear();
    assert!(!fixture.ctx().has_requested_repaint(), "a resting stroke asks for no pass");
    assert!(set_list(&fixture, &app, &[("tool", serde_json::json!("hand")), unknown]).is_err());
    assert!(fixture.ctx().has_requested_repaint(), "the cancel waits for a pass");
    assert_eq!(app.borrow().hosted().workspace().settings().tool, LiquifyTool::ForwardWarp);
    fixture.frame(vec![pointer::release(at + by(30.0, 0.0))]);
    fixture.idle(1);
    let events = app.borrow().events.clone();
    assert!(
        matches!(events.as_slice(), [LiquifyEvent::Stroke(StrokeEvent::Cancel(CancelReason::Removed)), LiquifyEvent::Replay(steps)] if steps.len() == 1),
        "{events:?}"
    );
    assert_eq!(app.borrow().hosted().workspace().session().len(), 1, "the canceled stroke is not recorded");
}

/// A brush resize ended by the tool of a refused list is canceled as any tool switch cancels it: the brush has the size
/// from before the drag, and the rest of the drag does nothing.
#[trial]
fn a_refused_list_that_ends_a_resize_puts_back_the_brush_from_before_it() {
    let (mut fixture, app) = open();
    let settings = || app.borrow().hosted().workspace().settings().clone();
    let before = settings();
    let at = canvas_point(&fixture, by(0.0, 0.0));
    fixture.hold(Modifiers::ALT);
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::moved(at + by(60.0, 0.0))]);
    assert_ne!(settings().brush.size, before.brush.size, "the drag resizes the brush");
    let list = [("tool", serde_json::json!("hand")), ("noSuchField", serde_json::json!(1))];
    assert!(set_list(&fixture, &app, &list).is_err());
    assert_eq!(settings(), before);
    fixture.frame(vec![pointer::moved(at + by(120.0, 0.0))]);
    fixture.frame(vec![pointer::secondary(at + by(120.0, 0.0), false)]);
    fixture.hold(Modifiers::NONE);
    fixture.idle(1);
    assert_eq!(settings(), before);
}

#[trial]
fn a_refused_list_that_ends_a_zoom_drag_removes_its_marquee() {
    let open = LiquifyOpen::new(DOCUMENT, "Photo").navigation(momentary_zoom::navigation());
    let (mut fixture, app) = open_workspace(LiquifyWorkspace::new(open));
    assert_eq!(set_list(&fixture, &app, &[("tool", serde_json::json!("zoom"))]), Ok(()));
    fixture.settle();

    let at = canvas_point(&fixture, by(-40.0, -25.0));
    let to = at + by(80.0, 50.0);
    let rect = egui::Rect::from_two_pos(at, to);
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::press(at)]);
    assert!(has_marquee(&fixture.frame_shapes_with(vec![pointer::moved(to)]), rect), "the drag draws a zoom marquee");

    let list = [("tool", serde_json::json!("hand")), ("noSuchField", serde_json::json!(1))];
    assert!(set_list(&fixture, &app, &list).is_err());
    assert_eq!(app.borrow().hosted().workspace().settings().tool, LiquifyTool::Zoom);
    assert!(!has_marquee(&fixture.frame_shapes(), rect), "the ended drag no longer draws a marquee");
    fixture.frame(vec![pointer::release(to)]);
}

/// A tool set while Cmd+Space drags a zoom rectangle ends that drag too, though the canvas keeps the momentary Zoom.
#[trial]
fn a_tool_set_during_a_momentary_zoom_drag_removes_its_marquee() {
    let open = LiquifyOpen::new(DOCUMENT, "Photo").navigation(momentary_zoom::navigation());
    let (mut fixture, app) = open_workspace(LiquifyWorkspace::new(open));
    assert_eq!(set_list(&fixture, &app, &[("tool", serde_json::json!("hand"))]), Ok(()));
    fixture.settle();
    // A click focuses the canvas, and the Hand records nothing for it.
    let at = canvas_point(&fixture, by(-40.0, -25.0));
    fixture.click_at(at).settle();

    let rect = momentary_zoom::drag(&mut fixture, at);
    assert_eq!(set_list(&fixture, &app, &[("tool", serde_json::json!("zoom"))]), Ok(()));
    assert_eq!(app.borrow().hosted().workspace().settings().tool, LiquifyTool::Zoom);
    assert!(!has_marquee(&fixture.frame_shapes(), rect), "the ended drag draws no marquee while its key is held");
}

// A press, two drags and a release report Begin, Update, Update, Commit; each Update carries only its new point and
// the Commit the whole stroke; a press and release one pixel apart is recorded whole with both points.
#[trial]
fn liquify_stroke_events_begin_update_commit_and_short_strokes_are_recorded_whole() {
    let mut recorder = StrokeRecorder::default();
    let brush = LiquifyBrush::default();
    let StrokeEvent::Begin(first) = recorder.begin(LiquifyTool::Pucker, &brush, [10.0, 10.0, 1.0], true) else { panic!("Begin") };
    assert!(recorder.is_active());
    assert_eq!((first.tool, first.points.len()), (LiquifyTool::Bloat, 1), "Alt paints with the alternate tool");
    let Some(StrokeEvent::Update(two)) = recorder.extend([20.0, 10.0, 0.5]) else { panic!("Update") };
    assert_eq!(two.points, [[20.0, 10.0, 0.5]], "an Update carries the new point only");
    assert_eq!(two.tool, LiquifyTool::Bloat, "and the stroke's tool and brush");
    assert!(recorder.extend([20.0, 10.0, 0.9]).is_none(), "an equal point is skipped");
    let Some(StrokeEvent::Update(three)) = recorder.extend([30.0, 12.0, 0.5]) else { panic!("Update") };
    assert_eq!(three.points, [[30.0, 12.0, 0.5]]);
    for held in [4, 5] {
        let Some(StrokeEvent::Update(value)) = recorder.hold([30.0, 12.0, 0.5]) else { panic!("Update") };
        assert_eq!(value.points, [[30.0, 12.0, 0.5]], "a held dab {held} is its own point");
    }
    let Some(StrokeEvent::Commit(whole)) = recorder.end([40.0, 12.0]) else { panic!("Commit") };
    assert!(!recorder.is_active());
    assert_eq!(whole.points.last(), Some(&[40.0, 12.0, 0.5]), "the release point keeps the last pressure");
    assert_eq!(whole.points.len(), 6);

    recorder.begin(LiquifyTool::ForwardWarp, &brush, [5.0, 5.0, 1.0], false);
    let Some(StrokeEvent::Commit(short)) = recorder.end([6.0, 5.0]) else { panic!("Commit") };
    assert_eq!(short.points, [[5.0, 5.0, 1.0], [6.0, 5.0, 1.0]]);

    recorder.begin(LiquifyTool::ForwardWarp, &brush, [5.0, 5.0, 1.0], false);
    assert!(matches!(recorder.cancel(CancelReason::Escape), Some(StrokeEvent::Cancel(CancelReason::Escape))));
    assert!(recorder.end([1.0, 1.0]).is_none());
}

// A closed Freeze Lasso records one stroke with amount 1 (0 with Alt at the press) and the first point again at its
// end; fewer than 3 points record nothing.

// The P key and the footer's Preview box each toggle the preview and report one `Preview` event.
#[trial]
fn liquify_preview_key_and_box_each_toggle_the_preview_once() {
    let (mut fixture, app) = open();
    assert!(app.borrow().hosted().workspace().preview(), "the preview is on at each opening");
    app.borrow_mut().events.clear();

    fixture.frame(vec![key_press(Key::P, Modifiers::NONE)]);
    assert!(!app.borrow().hosted().workspace().preview());
    assert!(matches!(app.borrow().events.as_slice(), [LiquifyEvent::Preview(false)]), "{:?}", app.borrow().events);

    app.borrow_mut().events.clear();
    let target = fixture.by_label("Preview").expect("the Preview box is in the footer");
    fixture.click(&target);
    assert!(app.borrow().hosted().workspace().preview());
    assert!(matches!(app.borrow().events.as_slice(), [LiquifyEvent::Preview(true)]), "{:?}", app.borrow().events);
}

// Cmd+I and Cmd+D record the global step in the order pressed; Restore All empties the session.

const REMEMBERED: SaveKey = SaveKey::new("trial.liquify");

/// With `remember`, a settings change is stored at once and the next Liquify opens with the stored settings.
#[trial]
fn liquify_remembers_its_settings_on_every_change() {
    let remembered = || LiquifyWorkspace::new(LiquifyOpen::new(DOCUMENT, "Photo")).remember(REMEMBERED);
    let (mut fixture, app) = open_workspace(remembered());
    let stored = |fixture: &Fixture| saved_value::<Option<LiquifySettings>>(fixture.ctx(), &REMEMBERED);
    assert_eq!(stored(&fixture), None, "nothing changed, nothing stored");
    if let Some(hosted) = app.borrow_mut().host.get_mut::<HostedWorkspace<LiquifyWorkspace>>() {
        hosted.workspace_mut().settings_mut().show_mesh = true;
    }
    fixture.frame(Vec::new());
    assert!(stored(&fixture).is_some_and(|settings| settings.show_mesh), "the change is stored by the pass that reports it");

    let ctx = fixture.ctx().clone();
    assert!(app.borrow_mut().host.cancel::<HostedWorkspace<LiquifyWorkspace>>(&ctx), "the workspace was open");
    fixture.settle();
    let _ = app.borrow_mut().host.take::<HostedWorkspace<LiquifyWorkspace>>();
    app.borrow_mut().host.open(HostedWorkspace::new(remembered(), source()));
    fixture.settle();
    assert!(app.borrow().hosted().workspace().settings().show_mesh, "the next opening takes the stored settings");
}

// A select names itself by its label but does not draw it: each choice of View Options shows its label beside it.
#[trial]
fn liquify_view_options_label_their_choices() {
    let layers = [(7, "Sky".to_owned())];
    let mut fixture = Fixture::new(move |ui| {
        let settings = LiquifySettings { show_backdrop: true, ..LiquifySettings::default() };
        let _ = LiquifyPanel::new(Bind::given(settings)).layers(&layers).show(ui);
    });
    fixture.room(by(320.0, 2000.0)).settle();
    for label in ["Mesh Size", "Use", "Mode"] {
        assert!(fixture.texts().iter().any(|text| text.text.trim_end_matches(':') == label), "{label} is drawn beside its select");
    }
}

/// The picture and the backdrop, as the canvas hands them over: sRGBA, premultiplied
/// (`RasterSource::read`).
fn premultiplied(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    let scale = |c: u8| ((u16::from(c) * u16::from(a) + 127) / 255) as u8;
    Color32::from_rgba_premultiplied(scale(r), scale(g), scale(b), a)
}

/// Layered `picture` over `backdrop` and read the whole document back.
fn layering_read(picture: Color32, backdrop: Color32, layering: BackdropLayering) -> Color32 {
    let size = PixelSize::new(4, 4);
    let image = Solid { size, colour: picture };
    let under = Solid { size, colour: backdrop };
    let layered = LayeredImage::new(&image, &under, layering);
    let mut out = ColorImage::filled([4, 4], Color32::TRANSPARENT);
    layered.read(PixelRect::new(0, 0, 4, 4), 1, &mut out);
    out.pixels[0]
}

/// Below 100 the picture is more transparent, never brighter. A premultiplied texel keeps its
/// colour channels at or below its alpha; fading one by scaling only its alpha breaks that, and the
/// canvas then adds the picture over what is under it instead of blending it, so it brightens.
#[trial]
fn liquify_backdrop_opacity_fades_a_premultiplied_picture() {
    // A half-transparent mid-grey picture over a transparent backdrop, faded to half.
    let picture = premultiplied(128, 128, 128, 128);
    let clear = Color32::TRANSPARENT;
    for mode in [BackdropMode::Behind, BackdropMode::Blend, BackdropMode::InFront] {
        for opacity in [50.0, 25.0] {
            let out = layering_read(picture, clear, BackdropLayering::of(true, mode, opacity));
            assert!(
                out.r() <= out.a() && out.g() <= out.a() && out.b() <= out.a(),
                "{mode:?} at {opacity}: a colour channel is above the alpha ({out:?}), so it draws additively"
            );
        }
    }
}

/// At the slider endpoints, a fully faded layer contributes no texels and need not be read.
#[trial]
fn liquify_backdrop_opacity_endpoints_skip_invisible_inputs() {
    use std::cell::Cell;

    struct Counted {
        colour: Color32,
        reads: Cell<usize>,
    }

    impl RasterSource for Counted {
        fn size(&self) -> PixelSize {
            PixelSize::new(4, 4)
        }

        fn revision(&self) -> Revision {
            Revision::new(1)
        }

        fn damage(&self, _: Revision) -> Option<PixelRect> {
            None
        }

        fn read(&self, _: PixelRect, _: u32, out: &mut ColorImage) {
            self.reads.set(self.reads.get() + 1);
            out.pixels.fill(self.colour);
        }
    }

    let picture = Counted { colour: premultiplied(70, 40, 210, 128), reads: Cell::new(0) };
    let backdrop = Counted { colour: premultiplied(200, 90, 60, 170), reads: Cell::new(0) };
    for (mode, opacity, visible, hidden) in [
        (BackdropMode::InFront, 0.0, &picture, &backdrop),
        (BackdropMode::Behind, 0.0, &backdrop, &picture),
        (BackdropMode::Blend, 0.0, &picture, &backdrop),
        (BackdropMode::Blend, 100.0, &backdrop, &picture),
    ] {
        let read_before = visible.reads.get();
        let hidden_before = hidden.reads.get();
        let layer = LayeredImage::new(&picture, &backdrop, BackdropLayering::of(true, mode, opacity));
        let mut out = ColorImage::filled([4, 4], Color32::WHITE);
        layer.read(PixelRect::new(0, 0, 4, 4), 1, &mut out);
        assert!(out.pixels.iter().all(|pixel| *pixel == visible.colour), "{mode:?} at {opacity}");
        assert_eq!(visible.reads.get(), read_before + 1);
        assert_eq!(hidden.reads.get(), hidden_before, "{mode:?} at {opacity}");
    }
}

#[trial]
fn liquify_opacity_changes_use_the_same_source_pixels_until_the_host_replaces_them() {
    struct Counted {
        solid: Solid,
        reads: AtomicUsize,
    }

    impl RasterSource for Counted {
        fn size(&self) -> PixelSize {
            self.solid.size()
        }

        fn revision(&self) -> Revision {
            self.solid.revision()
        }

        fn damage(&self, since: Revision) -> Option<PixelRect> {
            self.solid.damage(since)
        }

        fn read(&self, region: PixelRect, factor: u32, out: &mut ColorImage) {
            self.reads.fetch_add(1, Ordering::Relaxed);
            self.solid.read(region, factor, out);
        }
    }

    struct Sources {
        picture: Counted,
        backdrop: Counted,
    }

    impl LiquifySource for Sources {
        fn picture(&self) -> &dyn RasterSource {
            &self.picture
        }

        fn freeze_mask(&self) -> Option<(&dyn RasterSource, u32)> {
            None
        }

        fn mesh(&self, _: MeshSize) -> Option<LiquifyMesh> {
            None
        }

        fn backdrop(&self) -> Option<&dyn RasterSource> {
            Some(&self.backdrop)
        }

        fn layers(&self) -> Vec<(u64, String)> {
            Vec::new()
        }
    }

    let sources = |picture, backdrop| {
        let counted = |colour| Counted { solid: Solid { size: PixelSize::new(DOCUMENT[0], DOCUMENT[1]), colour }, reads: AtomicUsize::new(0) };
        Arc::new(Sources { picture: counted(picture), backdrop: counted(backdrop) })
    };
    let counts = |source: &Sources| [source.picture.reads.load(Ordering::Relaxed), source.backdrop.reads.load(Ordering::Relaxed)];
    let settings = LiquifySettings { show_backdrop: true, backdrop_mode: BackdropMode::Blend, backdrop_opacity: 25.0, ..LiquifySettings::default() };
    let workspace = LiquifyWorkspace::new(LiquifyOpen::new(DOCUMENT, "Photo").settings(settings));
    let first = sources(premultiplied(200, 120, 40, 170), premultiplied(30, 90, 210, 200));
    let (mut fixture, app) = host_workspace(HostedWorkspace::new(workspace, first.clone()));
    fixture.record_paint();

    let update_opacity = |fixture: &mut Fixture, source: &Sources, opacity| {
        app.borrow_mut().host.get_mut::<HostedWorkspace<LiquifyWorkspace>>().unwrap().workspace_mut().settings_mut().backdrop_opacity = opacity;
        fixture.settle();
        let mut painted = fixture.take_paint().expect("the canvas repainted");
        let expected =
            layering_read(source.picture.solid.colour, source.backdrop.solid.colour, BackdropLayering::of(true, BackdropMode::Blend, opacity));
        let size = DOCUMENT.map(|side| side as usize);
        let picture = painted.textures_delta.set.values().flatten().find_map(|delta| match &delta.image {
            egui::ImageData::Color(image) if image.size == size => Some(Arc::clone(image)),
            _ => None,
        });
        painted.textures_delta.clear();
        let picture = picture.expect("the canvas updated the picture texture");
        assert!(picture.pixels.iter().all(|pixel| *pixel == expected), "the canvas showed the expected composite");
    };

    let initially = counts(&first);
    assert!(initially.into_iter().all(|reads| reads > 0), "opening the workspace reads both inputs");
    update_opacity(&mut fixture, &first, 50.0);
    update_opacity(&mut fixture, &first, 75.0);
    assert_eq!(counts(&first), initially, "opacity changes reuse the same raster inputs");

    let replacement = sources(premultiplied(180, 50, 150, 180), premultiplied(100, 130, 200, 250));
    app.borrow_mut().host.get_mut::<HostedWorkspace<LiquifyWorkspace>>().unwrap().set_source(replacement.clone());
    // The replacement must repaint even if opacity and both raster revisions stay the same.
    update_opacity(&mut fixture, &replacement, 75.0);
    let fresh = counts(&replacement);
    assert!(fresh.into_iter().all(|reads| reads > 0), "new source pixels are read even when the raster revisions match");
    update_opacity(&mut fixture, &replacement, 50.0);
    assert_eq!(counts(&replacement), fresh, "the new inputs are reused");
}

/// Fading is a scale of the premultiplied texel, so the picture fades towards the backdrop rather
/// than gaining brightness: over black at half opacity it is darker than the picture at full.
#[trial]
fn liquify_backdrop_opacity_darkens_rather_than_brightens() {
    let picture = premultiplied(200, 200, 200, 255);
    let black = premultiplied(0, 0, 0, 255);
    let full = layering_read(picture, black, BackdropLayering::of(true, BackdropMode::Behind, 100.0));
    let half = layering_read(picture, black, BackdropLayering::of(true, BackdropMode::Behind, 50.0));
    assert!(half.r() < full.r(), "half opacity is not brighter than full: {half:?} vs {full:?}");
    assert!(half.r() > 0, "and the picture is still half there: {half:?}");
}

/// Opacity 100 draws the layer as it was, whatever the mode: at full opacity a layer is opaque, so
/// the backdrop in front hides the picture and the picture in front hides the backdrop.
#[trial]
fn liquify_backdrop_at_full_opacity_draws_the_layer_as_it_is() {
    let picture = premultiplied(120, 200, 40, 255);
    let black = premultiplied(0, 0, 0, 255);
    // In Front: the opaque backdrop is in front, so nothing of the picture shows.
    let out = layering_read(picture, black, BackdropLayering::of(true, BackdropMode::InFront, 100.0));
    assert_eq!((out.r(), out.g(), out.b()), (0, 0, 0), "InFront");
    // Blend at 100 fades the picture to nothing under the opaque backdrop.
    let out = layering_read(picture, black, BackdropLayering::of(true, BackdropMode::Blend, 100.0));
    assert_eq!((out.r(), out.g(), out.b()), (0, 0, 0), "Blend");
    // Behind at 100 leaves the opaque picture in front of the backdrop.
    let blue = premultiplied(0, 0, 255, 255);
    let out = layering_read(picture, blue, BackdropLayering::of(true, BackdropMode::Behind, 100.0));
    assert_eq!((out.r(), out.g(), out.b()), (picture.r(), picture.g(), picture.b()), "Behind");
    // And with no backdrop shown the picture is untouched.
    let out = layering_read(picture, black, BackdropLayering::of(false, BackdropMode::InFront, 50.0));
    assert_eq!((out.r(), out.g(), out.b()), (picture.r(), picture.g(), picture.b()), "not shown");
}

// With the app holding OK (photocraft#16664), Enter and the OK button each hand the strokes to the app and keep the
// workspace open until the app answers; the app's answer closes it.
#[trial]
fn a_held_ok_by_enter_or_button_files_the_strokes_until_the_app_answers() {
    for by_enter in [true, false] {
        let workspace = LiquifyWorkspace::new(LiquifyOpen::new(DOCUMENT, "Photo"));
        let (mut fixture, app) = host_workspace(HostedWorkspace::new(workspace, source()).held_ok());
        let at = canvas_point(&fixture, by(-40.0, 0.0));
        drag(&mut fixture, primary, at, at + by(80.0, 0.0));
        if by_enter {
            fixture.key(Key::Enter, Modifiers::NONE);
        } else {
            let ok = fixture.by_label("OK").expect("OK");
            fixture.click(&ok);
        }
        fixture.settle();
        let held = app.borrow_mut().host.get_mut::<HostedWorkspace<LiquifyWorkspace>>().expect("OK keeps the workspace open").take_ok();
        assert_eq!(held.map(|done| done.steps.len()), Some(1), "OK files the stroke for the app (Enter: {by_enter})");
        app.borrow_mut().host.get_mut::<HostedWorkspace<LiquifyWorkspace>>().expect("open").answer_ok(Ok(()));
        fixture.settle();
        assert!(app.borrow().host.get::<HostedWorkspace<LiquifyWorkspace>>().is_none(), "the app's answer closes the workspace");
    }
}

// While a held OK waits for the app, the filed strokes are what the app applies: a stroke or Undo made then would be
// lost when the app accepts, so the workspace takes none until the app answers.
#[trial]
fn a_held_ok_takes_no_stroke_or_undo_until_the_app_answers() {
    let workspace = LiquifyWorkspace::new(LiquifyOpen::new(DOCUMENT, "Photo"));
    let (mut fixture, app) = host_workspace(HostedWorkspace::new(workspace, source()).held_ok());
    let at = canvas_point(&fixture, by(-40.0, 0.0));
    drag(&mut fixture, primary, at, at + by(80.0, 0.0));
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    let steps =
        |app: &Rc<RefCell<App>>| app.borrow().host.get::<HostedWorkspace<LiquifyWorkspace>>().expect("open").workspace().session().steps().len();
    assert_eq!(steps(&app), 1, "the stroke before OK");
    drag(&mut fixture, primary, at, at + by(0.0, 60.0));
    assert_eq!(steps(&app), 1, "no stroke while OK waits");
    fixture.key(Key::Z, Modifiers::COMMAND).settle();
    assert_eq!(steps(&app), 1, "no Undo while OK waits");
    app.borrow_mut().host.get_mut::<HostedWorkspace<LiquifyWorkspace>>().expect("open").answer_ok(Err("refused".into()));
    fixture.settle();
    drag(&mut fixture, primary, at, at + by(0.0, 60.0));
    assert!(steps(&app) > 1, "a refused OK takes strokes again");
}

// Enter during a drag: a held OK ends the stroke in progress and files it, so the app applies what the canvas shows,
// and a refused OK leaves no stroke open behind the Hand that runs while OK waits.
#[trial]
fn a_held_ok_during_a_drag_files_the_open_stroke() {
    let workspace = LiquifyWorkspace::new(LiquifyOpen::new(DOCUMENT, "Photo"));
    let (mut fixture, app) = host_workspace(HostedWorkspace::new(workspace, source()).held_ok());
    let at = canvas_point(&fixture, by(-40.0, 0.0));
    open_stroke(&mut fixture, at);
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    let held = app.borrow_mut().host.get_mut::<HostedWorkspace<LiquifyWorkspace>>().expect("open").take_ok();
    assert_eq!(held.map(|done| done.steps.len()), Some(1), "OK files the stroke in progress");
    fixture.frame(vec![pointer::release(at + by(30.0, 0.0))]);
    app.borrow_mut().host.get_mut::<HostedWorkspace<LiquifyWorkspace>>().expect("open").answer_ok(Err("refused".into()));
    fixture.settle();
    let hosted = app.borrow();
    let workspace = hosted.host.get::<HostedWorkspace<LiquifyWorkspace>>().expect("a refused OK keeps it open").workspace();
    assert_eq!(workspace.session().steps().len(), 1, "the stroke is recorded once");
}

// Enter during an Alt + right-drag brush resize: the held OK cancels the resize, and the size it puts back is what the
// workspace files and remembers, even when the app accepts before another pass runs. A refusal shows the app's reason.
#[trial]
fn a_held_ok_during_a_resize_files_and_remembers_the_brush_it_puts_back() {
    for accept in [true, false] {
        let workspace = LiquifyWorkspace::new(LiquifyOpen::new(DOCUMENT, "Photo")).remember(REMEMBERED);
        let (mut fixture, app) = host_workspace(HostedWorkspace::new(workspace, source()).held_ok());
        let size = |app: &Rc<RefCell<App>>| app.borrow().hosted().workspace().settings().brush.size;
        let before = size(&app);
        let at = canvas_point(&fixture, by(0.0, 0.0));
        fixture.hold(Modifiers::ALT);
        fixture.frame(vec![pointer::moved(at)]);
        fixture.frame(vec![pointer::secondary(at, true)]);
        fixture.frame(vec![pointer::moved(at + by(60.0, 0.0))]);
        fixture.frame(vec![pointer::moved(at + by(120.0, 0.0))]);
        assert_ne!(size(&app), before, "the drag resizes the brush");
        fixture.hold(Modifiers::NONE);
        fixture.frame(vec![key_press(Key::Enter, Modifiers::NONE)]);
        let held = app.borrow_mut().host.get_mut::<HostedWorkspace<LiquifyWorkspace>>().expect("OK waits").take_ok();
        assert_eq!(held.map(|done| done.settings.brush.size), Some(before), "OK files the brush the resize puts back");
        let answer = if accept { Ok(()) } else { Err(REFUSED.into()) };
        app.borrow_mut().host.get_mut::<HostedWorkspace<LiquifyWorkspace>>().expect("OK waits").answer_ok(answer);
        fixture.settle();
        let stored = saved_value::<Option<LiquifySettings>>(fixture.ctx(), &REMEMBERED);
        assert_eq!(stored.map(|settings| settings.brush.size), Some(before), "the brush put back is remembered (accepted: {accept})");
        assert_eq!(fixture.by_label(REFUSED).is_some(), !accept, "a refusal shows its reason (accepted: {accept})");
        if !accept {
            let ctx = fixture.ctx().clone();
            let _ = app.borrow_mut().host.confirm::<HostedWorkspace<LiquifyWorkspace>>(&ctx);
            fixture.settle();
            assert!(fixture.by_label(REFUSED).is_none(), "a confirm from automation is a new OK and clears the refusal");
        }
    }
}

/// The reason the app gives for refusing a held OK.
const REFUSED: &str = "The layer is no longer there.";

/// The automation's `stroke` records the brush inside the ranges the panel and the canvas keep, and refuses a stroke
/// the canvas cannot make instead of recording nothing or a step no tool made.
#[trial]
fn a_stroke_from_automation_keeps_the_brush_ranges_and_refuses_what_the_canvas_cannot_make() {
    let ctx = egui::Context::default();
    let source = source();
    let mut workspace = LiquifyWorkspace::new(LiquifyOpen::new(DOCUMENT, "Photo"));
    let stroke = |tool: &str, brush: f64, points: &[[f64; 3]]| {
        let amount = (tool == "lassoMask").then_some(brush);
        serde_json::json!({ "tool": tool, "size": brush, "density": brush, "pressure": brush, "rate": brush, "points": points, "amount": amount })
    };
    let (path, area) = ([[10.0, 10.0, 0.5], [60.0, 10.0, 7.0]], [[10.0, 10.0, 1.0], [60.0, 10.0, 1.0], [60.0, 60.0, 1.0]]);
    let accepted = [("bloat", 1e300, &path[..]), ("bloat", -1e300, &path[..]), ("lassoMask", 1e300, &area[..])];
    for (tool, brush, points) in accepted {
        workspace.set_json_field(&ctx, &*source, "stroke", stroke(tool, brush, points)).expect("the canvas can make the stroke");
        let Some(LiquifyStep::Stroke(kept)) = workspace.session().steps().last() else { panic!("the stroke is recorded") };
        assert!((1.0..=LiquifyBrush::SIZE_MAX).contains(&kept.size), "{tool} at {brush}: size {}", kept.size);
        for percent in [kept.density, kept.pressure, kept.rate] {
            assert!((0.0..=100.0).contains(&percent), "{tool} at {brush}: {percent}");
        }
        assert!(kept.amount.is_none_or(|amount| (0.0..=1.0).contains(&amount)), "{tool} at {brush}: {:?}", kept.amount);
        for (kept, sent) in kept.points.iter().zip(points) {
            assert_eq!(kept[..2], sent[..2], "a point stays where it was sent");
            assert!((0.0..=1.0).contains(&kept[2]), "{tool}: pressure {}", kept[2]);
        }
    }
    let steps = workspace.session().steps().len();
    assert_eq!(steps, accepted.len());
    for (tool, points) in [("bloat", &[][..]), ("lassoMask", &area[..2]), ("hand", &path[..]), ("zoom", &path[..])] {
        assert!(workspace.set_json_field(&ctx, &*source, "stroke", stroke(tool, 50.0, points)).is_err(), "{tool} with {} points", points.len());
    }
    assert_eq!(workspace.session().steps().len(), steps, "a refused stroke records nothing");
}

/// A refused stroke in a batch rejects the whole batch before running any earlier action, leaving the session,
/// history, queued events, settings and preview unchanged.
#[trial]
fn a_refused_stroke_in_a_batch_leaves_no_earlier_stroke_or_event_behind() {
    let (mut fixture, app) = open();
    app.borrow_mut().events.clear();
    let ctx = fixture.ctx().clone();
    let id = dialog_id(LiquifyWorkspace::KEY);
    let valid = serde_json::json!({
        "tool": "bloat", "size": 50.0, "density": 50.0, "pressure": 80.0, "rate": 60.0,
        "points": [[10.0, 10.0, 1.0], [60.0, 10.0, 1.0]],
    });
    let short_lasso = serde_json::json!({
        "tool": "lassoMask", "size": 50.0, "density": 50.0, "pressure": 100.0, "rate": 80.0,
        "points": [[10.0, 10.0, 1.0], [60.0, 10.0, 1.0]], "amount": 1.0,
    });
    let refused_batch = [
        ("size".to_owned(), serde_json::json!(200.0)),
        ("preview".to_owned(), serde_json::json!(false)),
        ("stroke".to_owned(), valid.clone()),
        ("stroke".to_owned(), short_lasso),
    ];
    assert!(app.borrow_mut().host.set_json_fields(&ctx, id, &refused_batch).is_err(), "a two-point lasso refuses the batch");
    fixture.frame(Vec::new());
    {
        let app = app.borrow();
        let workspace = app.hosted().workspace();
        assert!(workspace.session().is_empty(), "the earlier stroke was not recorded");
        assert!(workspace.preview(), "preview stayed unchanged");
        assert_eq!(workspace.settings().brush.size, LiquifyBrush::default().size, "settings stayed unchanged");
        assert!(app.events.is_empty(), "no Commit or Preview event leaked to the app: {:?}", app.events);
    }

    let valid_batch = [("size".to_owned(), serde_json::json!(200.0)), ("stroke".to_owned(), valid)];
    assert_eq!(app.borrow_mut().host.set_json_fields(&ctx, id, &valid_batch), Ok(()));
    fixture.frame(Vec::new());
    let app = app.borrow();
    let workspace = app.hosted().workspace();
    assert_eq!(workspace.session().steps().len(), 1, "retrying a valid batch records the stroke once");
    assert_eq!(workspace.settings().brush.size, 200.0);
    assert!(matches!(app.events.as_slice(), [LiquifyEvent::Stroke(StrokeEvent::Commit(_)), LiquifyEvent::SettingsChanged(_)]), "{:?}", app.events);
}

/// A valid `stroke` of the automation: Bloat over two points.
fn bloat_stroke() -> serde_json::Value {
    serde_json::json!({
        "tool": "bloat", "size": 50.0, "density": 50.0, "pressure": 80.0, "rate": 60.0,
        "points": [[10.0, 10.0, 1.0], [60.0, 10.0, 1.0]],
    })
}

/// A list of settings, tools and actions runs in its order: the last value of a field stays, the actions are recorded
/// and reported in turn, and Undo takes back the last action alone.
#[trial]
fn a_list_of_settings_tools_and_actions_runs_in_order() {
    let (mut fixture, app) = open();
    app.borrow_mut().events.clear();
    let list = [
        ("size", serde_json::json!(40.0)),
        ("tool", serde_json::json!("pucker")),
        ("stroke", bloat_stroke()),
        ("size", serde_json::json!(90.0)),
        ("invertMask", serde_json::json!(true)),
    ];
    assert_eq!(set_list(&fixture, &app, &list), Ok(()));
    fixture.settle();
    let events = std::mem::take(&mut app.borrow_mut().events);
    let settings = app.borrow().hosted().workspace().settings().clone();
    assert_eq!((settings.tool, settings.brush.size), (LiquifyTool::Pucker, 90.0));
    let [LiquifyEvent::Stroke(StrokeEvent::Commit(stroke)), LiquifyEvent::Global(_), LiquifyEvent::SettingsChanged(reported)] = events.as_slice()
    else {
        panic!("the stroke, the mask, then the settings once: {events:?}");
    };
    assert_eq!((stroke.tool, stroke.size), (LiquifyTool::Bloat, 50.0), "the stroke keeps its own tool and brush");
    assert_eq!(reported, &settings);
    let steps = app.borrow().hosted().workspace().session().steps().to_vec();
    assert!(matches!(steps.as_slice(), [LiquifyStep::Stroke(_), LiquifyStep::Global(_)]), "{steps:?}");

    assert_eq!(set_list(&fixture, &app, &[("undo", serde_json::json!(true))]), Ok(()));
    fixture.settle();
    let app = app.borrow();
    assert_eq!(app.hosted().workspace().session().steps(), &steps[..1], "Undo takes back the mask alone");
    assert!(matches!(app.events.as_slice(), [LiquifyEvent::Replay(replayed)] if replayed == &steps[..1]), "{:?}", app.events);
    assert_eq!(app.hosted().workspace().settings(), &settings, "and leaves the settings");
}

/// An accepted list whose tool ends the stroke under way cancels it before the actions after the tool: the app replays
/// the steps without it, and only the list's own stroke is there to undo.
#[trial]
fn an_accepted_list_that_switches_tools_during_a_stroke_cancels_it_first() {
    let (mut fixture, app) = open();
    let at = canvas_point(&fixture, by(-40.0, 0.0));
    open_stroke(&mut fixture, at);
    app.borrow_mut().events.clear();
    assert_eq!(set_list(&fixture, &app, &[("tool", serde_json::json!("pucker")), ("stroke", bloat_stroke())]), Ok(()));
    fixture.frame(vec![pointer::release(at + by(30.0, 0.0))]);
    fixture.idle(1);
    let events = std::mem::take(&mut app.borrow_mut().events);
    let [
        LiquifyEvent::Stroke(StrokeEvent::Cancel(CancelReason::Removed)),
        LiquifyEvent::Replay(replayed),
        LiquifyEvent::Stroke(StrokeEvent::Commit(stroke)),
        LiquifyEvent::SettingsChanged(settings),
    ] = events.as_slice()
    else {
        panic!("the cancel, its replay, the list's stroke, then the settings: {events:?}");
    };
    assert!(replayed.is_empty(), "the canceled stroke is not replayed: {replayed:?}");
    assert_eq!((stroke.tool, settings.tool), (LiquifyTool::Bloat, LiquifyTool::Pucker));
    assert_eq!(app.borrow().hosted().workspace().session().len(), 1, "only the list's stroke is recorded");

    assert_eq!(set_list(&fixture, &app, &[("undo", serde_json::json!(true))]), Ok(()));
    assert!(app.borrow().hosted().workspace().session().is_empty(), "and one Undo takes it back");
}
