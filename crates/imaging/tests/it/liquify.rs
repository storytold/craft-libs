//! Tests of the Liquify workspace: its session, tools and keys, and the canvas gestures.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft_behavior::{CancelReason, PixelSize};
use craft_imaging::ui::liquify::{
    BackdropLayering, BackdropMode, LayeredImage, LiquifyBrush, LiquifyEvent, LiquifyMesh, LiquifyOpen, LiquifyPanel, LiquifySettings, LiquifySource,
    LiquifyTool, LiquifyWorkspace, MeshSize, StrokeEvent, StrokeRecorder,
};
use craft_ui::canvas::{PixelRect, RasterSource};
use craft_ui::contract::Bind;
use craft_ui::dialog::{DialogHost, HostedWorkspace};
use craft_ui::primitives::Revision;
use craft_ui::runtime::access::Role;
use craft_ui::runtime::memory::{SaveKey, saved_value};
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Color32, ColorImage, Event, Key, Modifiers, Pos2, Vec2};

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

fn open_workspace_with_source(workspace: LiquifyWorkspace, source: Arc<dyn LiquifySource>) -> (Fixture, Rc<RefCell<App>>) {
    host_workspace(HostedWorkspace::new(workspace, source))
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

/// A raster that records the regions the workspace actually reads.
struct DamageRaster {
    revision: std::sync::atomic::AtomicU64,
    reads: std::sync::Mutex<Vec<PixelRect>>,
}

impl DamageRaster {
    fn new() -> Self {
        Self { revision: std::sync::atomic::AtomicU64::new(1), reads: std::sync::Mutex::new(Vec::new()) }
    }

    fn advance(&self, revision: u64) {
        self.revision.store(revision, std::sync::atomic::Ordering::Relaxed);
    }

    fn take_reads(&self) -> Vec<PixelRect> {
        std::mem::take(&mut *self.reads.lock().unwrap())
    }
}

fn first_dab() -> PixelRect {
    PixelRect::new(300, 240, 320, 260)
}

fn second_dab() -> PixelRect {
    PixelRect::new(320, 250, 340, 270)
}

impl RasterSource for DamageRaster {
    fn size(&self) -> PixelSize {
        PixelSize::new(DOCUMENT[0], DOCUMENT[1])
    }

    fn revision(&self) -> Revision {
        Revision::new(self.revision.load(std::sync::atomic::Ordering::Relaxed))
    }

    fn damage(&self, since: Revision) -> Option<PixelRect> {
        match (since.get(), self.revision().get()) {
            (1, 2) => Some(first_dab()),
            (2, 3) => Some(second_dab()),
            (1, 3) => Some(first_dab().union(&second_dab())),
            (before, now) if before == now => Some(PixelRect::default()),
            _ => None,
        }
    }

    fn read(&self, region: PixelRect, factor: u32, out: &mut ColorImage) {
        self.reads.lock().unwrap().push(region);

        let revision = self.revision().get();
        let factor = factor as i32;
        let width = out.size[0];

        for (index, pixel) in out.pixels.iter_mut().enumerate() {
            let x = region.x0 + (index % width) as i32 * factor;
            let y = region.y0 + (index / width) as i32 * factor;
            let inside = |r: PixelRect| (r.x0..r.x1).contains(&x) && (r.y0..r.y1).contains(&y);
            let changed = (revision >= 2 && inside(first_dab())) || (revision >= 3 && inside(second_dab()));

            *pixel = if changed { Color32::WHITE } else { Color32::from_rgb(40, 120, 200) };
        }
    }
}

struct DamageSource {
    picture: DamageRaster,
    backdrop: DamageRaster,
}

impl LiquifySource for DamageSource {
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
        vec![(7, "Sky".to_owned())]
    }
}

fn damage_workspace() -> (Fixture, Rc<RefCell<App>>, Arc<DamageSource>) {
    let source = Arc::new(DamageSource { picture: DamageRaster::new(), backdrop: DamageRaster::new() });

    let settings =
        LiquifySettings { show_backdrop: true, backdrop_mode: BackdropMode::InFront, backdrop_opacity: 50.0, ..LiquifySettings::default() };

    let workspace = LiquifyWorkspace::new(LiquifyOpen::new(DOCUMENT, "Photo").settings(settings));

    let (fixture, app) = open_workspace_with_source(workspace, source.clone());

    assert!(!source.picture.take_reads().is_empty(), "initial picture is read");
    assert!(!source.backdrop.take_reads().is_empty(), "initial backdrop is read");

    (fixture, app, source)
}

fn assert_dab_reads(source: &DamageSource, dirty: PixelRect) {
    for reads in [source.picture.take_reads(), source.backdrop.take_reads()] {
        assert!(!reads.is_empty(), "the changed region must be read");
        assert!(reads.iter().all(|region| region.width() <= 64 && region.height() <= 64), "only the damaged region should be read: {reads:?}");
        for y in dirty.y0..dirty.y1 {
            for x in dirty.x0..dirty.x1 {
                assert!(
                    reads.iter().any(|region| { (region.x0..region.x1).contains(&x) && (region.y0..region.y1).contains(&y) }),
                    "damaged pixel ({x}, {y}) was not read: {reads:?}"
                );
            }
        }
    }
}

#[trial]
fn liquify_backdrop_damage_reads_only_the_dab() {
    let (mut fixture, _, source) = damage_workspace();

    source.picture.advance(2);
    fixture.frame(Vec::new());
    fixture.settle();

    assert_dab_reads(&source, first_dab());
}

#[trial]
fn liquify_backdrop_damage_covers_skipped_revisions() {
    let (mut fixture, _, source) = damage_workspace();

    source.picture.advance(2);
    source.picture.advance(3);
    fixture.frame(Vec::new());
    fixture.settle();

    assert_dab_reads(&source, first_dab().union(&second_dab()));
}

#[trial]
fn liquify_backdrop_damage_falls_back_when_compositing_changes() {
    let (mut fixture, app, source) = damage_workspace();

    source.picture.advance(2);
    source.backdrop.advance(2);
    fixture.frame(Vec::new());
    fixture.settle();

    assert!(source.picture.take_reads().iter().any(|r| r.width() > 64), "a changed backdrop requires a full refresh");
    source.backdrop.take_reads();

    {
        let mut app = app.borrow_mut();
        let hosted = app.host.get_mut::<HostedWorkspace<LiquifyWorkspace>>().unwrap();
        hosted.workspace_mut().settings_mut().backdrop_opacity = 25.0;
    }

    source.picture.advance(3);
    fixture.frame(Vec::new());
    fixture.settle();

    assert!(source.picture.take_reads().iter().any(|r| r.width() > 64), "changed opacity requires a full refresh");
}

#[trial]
fn liquify_backdrop_damage_falls_back_when_source_history_is_missing() {
    let (mut fixture, _, source) = damage_workspace();

    source.picture.advance(100);
    fixture.frame(Vec::new());
    fixture.settle();

    assert!(source.picture.take_reads().iter().any(|r| r.width() > 64), "unknown damage requires a full refresh");
}

#[trial]
fn liquify_backdrop_damage_refreshes_after_selection_changes() {
    let (mut fixture, app, source) = damage_workspace();

    {
        let mut app = app.borrow_mut();
        let hosted = app.host.get_mut::<HostedWorkspace<LiquifyWorkspace>>().unwrap();
        hosted.workspace_mut().settings_mut().backdrop = craft_imaging::ui::liquify::BackdropUse::Layer(7);
    }

    fixture.frame(Vec::new());
    fixture.settle();

    assert!(source.picture.take_reads().iter().any(|r| r.width() > 64), "a new backdrop selection must refresh the composite");

    assert!(source.backdrop.take_reads().iter().any(|r| r.width() > 64), "the selected backdrop must be read");

    source.picture.advance(2);
    fixture.frame(Vec::new());
    fixture.settle();

    assert_dab_reads(&source, first_dab());
}
