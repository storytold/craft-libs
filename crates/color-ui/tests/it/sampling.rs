//! The Color Picker dialog, the droppers, the eyedropper, the colour samplers and the screen pick.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use craft_behavior::CanvasView;
use craft_behavior::kurbo::Point;
use craft_cms::convert::CmykConverter;
use craft_color_ui::ui::{
    CaptureResult, CaptureSource, ColorPicker, ColorPickerLayout, ColorSamplerPass, ColorSamplerTool, ColorSamplers, DropperMode, DropperTool,
    EyedropperOptions, EyedropperTool, MAX_SAMPLERS, PickedColor, SamplerCache, SamplerEvent, SamplerReadouts, ScreenColorPicker, ScreenPick,
    ScreenPickGesture, ScreenPickerWords, StillCapture,
};
use craft_theme::Srgba;
use craft_ui::contract::Bind;
use craft_ui::runtime::frame;
use craft_ui::testing::{Fixture, ToolFixture, trial};
use egui::{Context, Modifiers, Pos2, Rect, vec2};

const SIZE: [u32; 2] = [300, 200];

#[trial]
fn readouts_are_cached_per_document_and_converter() {
    use std::cell::Cell;
    let mut samplers = ColorSamplers::new();
    samplers.add([1.0, 1.0], [10, 10]).unwrap();
    let reads = Cell::new(0);
    let read = |_: [f64; 2]| {
        reads.set(reads.get() + 1);
        Srgba { r: 0.0, g: 0.0, b: 1.0, a: 1.0 }
    };
    let mut cache = SamplerCache::default();
    let coated = CmykConverter::coated();
    let first = SamplerReadouts::new(&samplers, read).revision(3).document("a").cmyk(coated).get(&mut cache);
    let again = SamplerReadouts::new(&samplers, read).revision(3).document("a").cmyk(coated).get(&mut cache);
    assert!(Arc::ptr_eq(&first, &again) && reads.get() == 1, "unchanged: from the cache");
    SamplerReadouts::new(&samplers, read).revision(3).document("b").cmyk(coated).get(&mut cache);
    assert_eq!(reads.get(), 2, "another document at the same revision reads again");
    let fogra = CmykConverter::new(Arc::new(craft_cms::Builtin::CoatedFogra39.profile().clone())).unwrap();
    let other = SamplerReadouts::new(&samplers, read).revision(3).document("a").cmyk(&fogra).get(&mut cache);
    assert_eq!(reads.get(), 3, "another CMYK working space reads again");
    assert_ne!(other[0].cmyk, first[0].cmyk);
}

fn sampler_tool(points: &[[f64; 2]]) -> ColorSamplerPass<'static> {
    let mut samplers = ColorSamplers::new();
    for p in points {
        samplers.add(*p, SIZE).unwrap();
    }
    // The fixture owns the pass for the whole trial, so the tool and the points live as long.
    let samplers: &'static ColorSamplers = Box::leak(Box::new(samplers));
    let tool: &'static mut ColorSamplerTool = Box::leak(Box::new(ColorSamplerTool::new()));
    tool.pass(samplers, SIZE)
}

/// The document's origin at the room's top left, one pixel per point: a view the canvas shows as given, since it
/// keeps the fixture's document over the whole room.
fn sampler_view(rect: Rect) -> CanvasView {
    CanvasView::new(rect, Point::new(f64::from(rect.width()) / 2.0, f64::from(rect.height()) / 2.0), 1.0)
}

fn sampler_fixture(points: &[[f64; 2]]) -> ToolFixture<ColorSamplerPass<'static>> {
    let mut tool = ToolFixture::with_view("Color Sampler", sampler_tool(points), sampler_view, |_, _| {});
    tool.fixture().room(vec2(800.0, 600.0));
    tool.fixture().settle();
    tool
}

/// The screen position of document point `doc` under `sampler_view`.
fn doc_to_screen(tool: &ToolFixture<ColorSamplerPass<'static>>, doc: [f64; 2]) -> Pos2 {
    tool.canvas().rect.min + vec2(doc[0] as f32, doc[1] as f32)
}

fn events(tool: &ToolFixture<ColorSamplerPass<'static>>) -> Vec<SamplerEvent> {
    tool.tool_mut().take_events()
}

#[trial]
fn the_held_sampling_ring_carries_over_to_the_next_pass_tool() {
    // An app whose sample closure borrows its state builds the tool anew each pass: the ring the press held must reach
    // the next pass's tool, which gets no pointer input to sample again, or the ring flickers (photocraft#17931).
    let red = Srgba::rgb(1.0, 0.0, 0.0);
    let tool = EyedropperTool::new(EyedropperOptions::default(), move |_, _, _| Some(red));
    let mut tool = ToolFixture::with_view("Eyedropper", tool, sampler_view, |_, _| {});
    tool.fixture().room(vec2(800.0, 600.0));
    tool.fixture().settle();
    let at = tool.canvas().rect.min + vec2(40.0, 30.0);
    tool.press_at(at);
    let ring = tool.tool().ring().expect("the held button shows the ring");
    assert_eq!((ring.center, ring.color), (at, red));
    let next = EyedropperTool::new(EyedropperOptions::default(), |_, _, _| None).held(Some(ring));
    assert_eq!(next.ring(), Some(ring));
    tool.release_at(at);
    assert_eq!(tool.tool().ring(), None, "the release ends the ring");
}

#[trial]
fn the_sampling_ring_stays_where_nothing_can_be_sampled() {
    // The left half of the canvas samples red, the right half nothing (the pasteboard, a clear pixel of the sampled
    // layer): the ring stays and follows the pointer there, with the colour picked so far, else the previous colour.
    let (red, yellow) = (Srgba::rgb(1.0, 0.0, 0.0), Srgba::rgb(1.0, 0.8, 0.0));
    let tool = EyedropperTool::new(EyedropperOptions::default(), move |[x, _], _, _| (x < 200.0).then_some(red)).foreground(yellow);
    let mut tool = ToolFixture::with_view("Eyedropper", tool, sampler_view, |_, _| {});
    tool.fixture().room(vec2(800.0, 600.0));
    tool.fixture().settle();
    let origin = tool.canvas().rect.min;
    let (left, right) = (origin + vec2(100.0, 50.0), origin + vec2(300.0, 50.0));
    tool.press_at(right);
    let ring = tool.tool().ring().expect("a press with nothing to sample still shows the ring");
    assert_eq!((ring.center, ring.color), (right, yellow), "both halves the previous colour");
    assert_eq!(tool.tool_mut().take(), None, "and nothing is picked");
    tool.move_to(left);
    assert_eq!(tool.tool().ring().map(|r| r.color), Some(red), "a sampleable pixel shows its colour");
    let away = right + vec2(20.0, 10.0);
    tool.move_to(away);
    let ring = tool.tool().ring().expect("the ring stays off the sampleable area");
    assert_eq!((ring.center, ring.color), (away, red), "it follows the pointer with the colour picked so far");
    tool.release_at(away);
    assert_eq!(tool.tool().ring(), None);
}

#[trial]
fn the_sampling_ring_is_cut_at_the_scroll_bars_and_stays_centred_on_the_pointer() {
    // Measured in the reference application: only the part of the ring inside the image area is drawn, and the ring is
    // never moved to the edge (photocraft#28260). A view without scroll bars keeps the whole view.
    fn grey(shape: &egui::Shape, clip: Rect, out: &mut Vec<(Rect, Rect)>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| grey(s, clip, out)),
            egui::Shape::PaintChunk(chunk) => chunk.iter().for_each(|c| grey(&c.shape, clip.intersect(c.clip_rect), out)),
            egui::Shape::Path(p) if p.fill == egui::Color32::from_gray(127) => out.push((shape.visual_bounding_rect(), clip)),
            egui::Shape::Mesh(m) if m.vertices.iter().any(|v| v.color == egui::Color32::from_gray(127)) => out.push((m.calc_bounds(), clip)),
            _ => {}
        }
    }
    for bars in [true, false] {
        let tool = EyedropperTool::new(EyedropperOptions::default(), |_, _, _| Some(Srgba::rgb(1.0, 0.0, 0.0))).scroll_bars(bars);
        let mut tool = ToolFixture::with_view("Eyedropper", tool, sampler_view, |_, _| {});
        tool.fixture().room(vec2(800.0, 600.0));
        tool.fixture().settle();
        let view = tool.canvas().rect;
        let at = view.max - vec2(30.0, 30.0);
        tool.fixture().record_paint();
        tool.press_at(at);
        let mut paint = tool.fixture().take_paint().expect("the frames were recorded");
        paint.textures_delta.clear();
        let mut parts = Vec::new();
        for clipped in &paint.shapes {
            grey(&clipped.shape, clipped.clip_rect, &mut parts);
        }
        let whole = parts.iter().map(|(bounds, _)| *bounds).reduce(Rect::union).expect("the held button paints the ring");
        let seen = parts.iter().map(|(bounds, clip)| bounds.intersect(*clip)).reduce(Rect::union).unwrap();
        assert!((whole.center() - at).length() < 3.0, "centred on the pointer: {whole:?} vs {at:?}");
        if bars {
            assert!(seen.max.x < view.max.x && seen.max.y < view.max.y, "the scroll bars stay clear: {seen:?} in {view:?}");
        } else {
            assert!((seen.max - view.max).length() < 0.5, "no scroll bars: the ring reaches the view's corner: {seen:?} in {view:?}");
        }
        tool.release_at(at);
    }
}

#[trial]
fn a_new_point_lands_at_the_release_and_a_dragged_point_moves_on_release() {
    // A new point: nothing at the press, an Add at the release; off the canvas or on Escape, nothing.
    let mut tool = sampler_fixture(&[]);
    let at = doc_to_screen(&tool, [100.5, 50.5]);
    tool.press_at(at);
    assert!(events(&tool).is_empty(), "a press only starts the carry");
    tool.release_at(at);
    assert_eq!(events(&tool), [SamplerEvent::add([100.5, 50.5])]);
    let outside = doc_to_screen(&tool, [320.5, 50.5]);
    tool.press_at(at).release_at(outside);
    assert!(events(&tool).is_empty(), "released off the canvas places none");
    tool.press_at(at).escape().release_at(at);
    assert!(events(&tool).is_empty(), "Escape drops the carry");

    // A point: a click 2 px off moves it to the release pixel; dropped off the canvas it is removed.
    let mut tool = sampler_fixture(&[[100.0, 50.0]]);
    let on = doc_to_screen(&tool, [100.5, 50.5]);
    let near = doc_to_screen(&tool, [102.5, 50.5]);
    tool.press_at(on).release_at(on);
    assert!(events(&tool).is_empty(), "a click on the point's own pixel moves nothing");
    tool.press_at(near).release_at(near);
    assert_eq!(events(&tool), [SamplerEvent::moved(0, [102.5, 50.5])]);
    let outside = doc_to_screen(&tool, [320.5, 50.5]);
    tool.drag_from(on, outside - on);
    assert_eq!(events(&tool), [SamplerEvent::removed(0)], "a point dropped off the canvas is removed");

    // Alt: a click on a point removes it, off a point it adds.
    tool.fixture().hold(Modifiers::ALT);
    tool.press_at(on).release_at(on);
    assert_eq!(events(&tool), [SamplerEvent::removed(0)]);
    let empty = doc_to_screen(&tool, [200.5, 150.5]);
    tool.press_at(empty).release_at(empty);
    assert_eq!(events(&tool), [SamplerEvent::add([200.5, 150.5])]);
    tool.fixture().hold(Modifiers::NONE);

    // At the limit nothing is carried and one notice is set.
    let full: Vec<[f64; 2]> = (0..MAX_SAMPLERS).map(|i| [10.0 + 20.0 * i as f64, 10.0]).collect();
    let mut tool = sampler_fixture(&full);
    let empty = doc_to_screen(&tool, [100.5, 150.5]);
    tool.press_at(empty).release_at(empty);
    assert!(events(&tool).is_empty(), "no point is placed at the limit");
    assert!(tool.tool_mut().take_error().is_some(), "the refused press sets a notice");
    assert!(tool.tool_mut().take_error().is_none(), "once");
}

#[trial]
fn a_point_is_taken_from_its_pixels_centre_however_small_the_reach_is() {
    // Zoomed in, the pointer's reach is less than a document pixel: it lies around the pixel's centre, the same to
    // every side, and not around the pixel's top-left corner (photocraft#33272).
    let mut samplers = ColorSamplers::new();
    samplers.add([30.2, 20.9], [60, 40]).unwrap();
    let reach = 0.25;
    for off in [[0.0, 0.0], [0.2, 0.0], [-0.2, 0.0], [0.0, 0.2], [0.0, -0.2]] {
        assert_eq!(samplers.hit([30.5 + off[0], 20.5 + off[1]], reach), Some(0), "{off:?} off the centre");
    }
    assert_eq!(samplers.hit([30.0, 20.0], reach), None, "the pixel's corner is out of reach");
}

/// A capture that has no answer until `ready` is set.
struct Late {
    ready: Arc<std::sync::atomic::AtomicBool>,
    result: std::sync::Mutex<Option<CaptureResult>>,
}

impl CaptureSource for Late {
    fn poll(&self) -> Option<CaptureResult> {
        if self.ready.load(std::sync::atomic::Ordering::Relaxed) { self.result.lock().ok()?.take() } else { None }
    }
}

const PICKED: Srgba = Srgba { r: 0.25, g: 0.5, b: 0.75, a: 1.0 };

/// A dropper in `mode` over the sampled document, the flag that discards its next pass, and its count of samples read.
fn dropper_rig(mode: DropperMode) -> (ToolFixture<DropperTool<'static>>, Rc<Cell<bool>>, Rc<Cell<usize>>) {
    let reads = Rc::new(Cell::new(0));
    let sampled = Rc::clone(&reads);
    let dropper = DropperTool::new(move |at| {
        sampled.set(sampled.get() + 1);
        (at[0] >= 0.0 && at[1] >= 0.0 && at[0] < f64::from(SIZE[0]) && at[1] < f64::from(SIZE[1])).then_some(PICKED)
    })
    .mode(mode);
    let rerun = Rc::new(Cell::new(false));
    let discard = Rc::clone(&rerun);
    let mut tool = ToolFixture::with_view("Dropper", dropper, sampler_view, move |ui, _| {
        if frame::discardable(ui.ctx()) && discard.replace(false) {
            frame::discard_pass(ui.ctx(), "rerun a dropper pass");
        }
    });
    tool.fixture().room(vec2(800.0, 600.0)).settle();
    (tool, rerun, reads)
}

/// A point inside the sampled document.
fn inside(tool: &ToolFixture<DropperTool<'static>>) -> Pos2 {
    tool.canvas().rect.min + vec2(100.5, 50.5)
}

/// A pick dropper's hover: its loupe stays while the pointer rests and through a rerun, leaves with the pointer, and
/// neither samples again nor picks.
fn a_pick_droppers_hover_keeps_its_loupe_and_never_picks() {
    let (mut tool, rerun, reads) = dropper_rig(DropperMode::Pick);
    let at = inside(&tool);
    let without_loupe = tool.fixture().texts().to_vec();
    tool.move_to(at);
    let loupe = tool.fixture().texts().to_vec();
    assert!(loupe.len() > without_loupe.len(), "hover paints the colour readout");
    assert_eq!(tool.fixture().cursor_icon(), egui::CursorIcon::Crosshair);
    let after_hover = reads.get();
    tool.fixture().frame(Vec::new());
    assert_eq!(tool.fixture().texts(), loupe.as_slice(), "a resting pointer keeps the loupe");
    assert_eq!(tool.fixture().cursor_icon(), egui::CursorIcon::Crosshair);
    rerun.set(true);
    tool.fixture().frame(Vec::new());
    assert_eq!(tool.fixture().texts(), loupe.as_slice(), "an input-free rerun keeps the loupe");
    assert_eq!(tool.fixture().cursor_icon(), egui::CursorIcon::Crosshair);
    assert_eq!(reads.get(), after_hover, "resting passes and a rerun do not resample");
    tool.fixture().frame(vec![egui::Event::PointerGone]);
    assert_eq!(tool.fixture().texts(), without_loupe.as_slice(), "a departed pointer clears the loupe");
    assert_ne!(tool.fixture().cursor_icon(), egui::CursorIcon::Crosshair);
    rerun.set(true);
    tool.fixture().frame(Vec::new());
    assert_eq!(tool.fixture().texts(), without_loupe.as_slice(), "a rerun cannot restore a departed pointer's loupe");
    assert_eq!(reads.get(), after_hover, "pointer departure and its idle passes do not sample");
    {
        let mut dropper = tool.tool_mut();
        assert!(dropper.take_at().is_none() && !dropper.ended(), "hover never picks or disarms");
    }
}

/// A sample dropper samples on press, through a drag and once on release, stays armed, and a cancel never ends it.
fn a_sample_dropper_samples_while_pressed_and_stays_armed() {
    let (mut tool, rerun, reads) = dropper_rig(DropperMode::Sample);
    let at = inside(&tool);
    tool.press_at(at);
    assert_eq!(tool.tool_mut().take(), Some(PICKED), "sample mode samples on press");
    tool.move_to(at + vec2(60.0, 20.0));
    assert_eq!(tool.tool_mut().take(), Some(PICKED), "sample mode samples during a drag");
    let before_release = reads.get();
    rerun.set(true);
    tool.release_at(at + vec2(60.0, 20.0));
    assert_eq!(reads.get(), before_release + 1, "a second pass in one frame does not repeat the release sample");
    assert_eq!(tool.tool_mut().take(), Some(PICKED));
    assert!(!tool.tool().ended(), "sample mode stays armed after release");
    tool.escape();
    {
        let mut dropper = tool.tool_mut();
        assert!(dropper.cancelled() && !dropper.ended(), "sample cancellation never becomes a pick ending");
    }
}

#[trial]
fn a_pick_dropper_picks_once_and_ends_on_escape_a_secondary_press_or_a_press_off_the_document() {
    let make = dropper_rig;
    a_pick_droppers_hover_keeps_its_loupe_and_never_picks();
    a_sample_dropper_samples_while_pressed_and_stays_armed();

    let (mut tool, rerun, reads) = make(DropperMode::Pick);
    let at = inside(&tool);
    tool.press_at(at);
    {
        let mut dropper = tool.tool_mut();
        assert!(dropper.take().is_none() && !dropper.ended(), "the press only arms a click");
    }
    let release = at + vec2(1.0, 0.0);
    let expected = sampler_view(tool.canvas().rect).to_doc(release);
    rerun.set(true);
    tool.release_at(release);
    assert_eq!(tool.tool_mut().take_at(), Some(([expected.x, expected.y], PICKED)), "the release point travels with its colour");
    assert!(tool.tool().ended(), "taking the answer leaves the arming ended");
    let after_pick = reads.get();
    tool.press_at(at).release_at(at);
    assert!(tool.tool_mut().take().is_none(), "another press cannot pick from the same arming");
    assert_eq!(reads.get(), after_pick, "an ended tool stops sampling");

    let (mut tool, _, _) = make(DropperMode::Pick);
    let at = inside(&tool);
    tool.press_at(at).release_at(at);
    assert_eq!(tool.tool_mut().take(), Some(PICKED), "the colour-only reader consumes the same sample");
    {
        let mut dropper = tool.tool_mut();
        assert!(dropper.take_at().is_none() && dropper.ended());
    }

    // Both Escape routes are real host input: a key while idle and a cancellation during a held press.
    for during_press in [false, true] {
        let (mut tool, _, _) = make(DropperMode::Pick);
        let at = inside(&tool);
        if during_press {
            tool.press_at(at);
        }
        tool.escape();
        if during_press {
            tool.release_at(at);
        }
        {
            let mut dropper = tool.tool_mut();
            assert!(dropper.ended() && dropper.take().is_none(), "Escape ends either phase without a pick");
        }
        assert!(tool.tool_mut().cancelled(), "the cancellation remains available to its reader");
        assert!(tool.tool().ended(), "reading cancellation cannot rearm the tool");
    }

    let (mut tool, _, _) = make(DropperMode::Pick);
    let at = inside(&tool);
    tool.secondary_drag_from(at, vec2(0.0, 0.0));
    {
        let mut dropper = tool.tool_mut();
        assert!(dropper.ended() && dropper.take().is_none(), "the secondary press cancels instead of picking");
    }

    let (mut tool, _, _) = make(DropperMode::Pick);
    let outside = tool.canvas().rect.min + vec2(SIZE[0] as f32 + 20.0, 50.5);
    tool.press_at(outside);
    {
        let mut dropper = tool.tool_mut();
        assert!(dropper.ended() && dropper.take().is_none(), "a press outside the sampled document cancels immediately");
    }
    tool.release_at(outside);

    let (mut tool, rerun, _) = make(DropperMode::Pick);
    let at = inside(&tool);
    tool.drag_from(at, vec2(60.0, 20.0));
    {
        let mut dropper = tool.tool_mut();
        assert!(!dropper.ended() && dropper.take().is_none(), "crossing the click distance leaves the pick armed");
    }
    tool.press_at(at);
    rerun.set(true);
    tool.release_at(at);
    {
        let mut dropper = tool.tool_mut();
        assert!(dropper.ended() && dropper.take().is_some(), "a later click still picks after a discarded pass");
    }
}

#[trial]
fn a_screen_pick_cancelled_while_queued_or_beaten_by_a_cancel_or_a_target_change_answers_nothing() {
    let ctx = Context::default();
    let still = || -> Box<dyn CaptureSource> { Box::new(StillCapture::color(PICKED)) };

    // Cancelled while queued: no capture starts and the next pick is not poisoned.
    let mut pick = ScreenPick::new();
    let started = std::cell::Cell::new(false);
    pick.start("a");
    pick.cancel();
    pick.tick_with(&ctx, 1, &|| {
        started.set(true);
        still()
    });
    assert!(!started.get() && !pick.busy(), "a cancelled request starts nothing");
    pick.start("b");
    pick.tick_with(&ctx, 1, &still);
    assert_eq!(pick.take("b"), Some(PICKED), "the next pick answers");

    // A capture that is ready in the pass the pick is cancelled loses to the cancel.
    let ready = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let late = |ready: &Arc<std::sync::atomic::AtomicBool>| -> Box<dyn CaptureSource> {
        Box::new(Late { ready: ready.clone(), result: std::sync::Mutex::new(Some(Ok(craft_platform::screen::Capture::Color([0.25, 0.5, 0.75])))) })
    };
    let mut pick = ScreenPick::new();
    pick.start("a");
    pick.tick_with(&ctx, 1, &|| late(&ready));
    assert!(pick.busy());
    ready.store(true, std::sync::atomic::Ordering::Relaxed);
    pick.cancel();
    pick.tick_with(&ctx, 1, &|| late(&ready));
    assert!(!pick.busy() && pick.take("a").is_none(), "the cancel wins over a finished capture");

    // A target change discards the pending result.
    let ready = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut pick = ScreenPick::new();
    pick.start("a");
    pick.tick_with(&ctx, 1, &|| late(&ready));
    ready.store(true, std::sync::atomic::Ordering::Relaxed);
    pick.tick_with(&ctx, 2, &|| late(&ready));
    assert!(!pick.busy() && pick.take("a").is_none(), "another target discards the answer");

    // Only the owner takes a finished colour.
    let mut pick = ScreenPick::new();
    pick.start("a");
    pick.tick_with(&ctx, 1, &still);
    assert_eq!(pick.take("b"), None, "another owner takes nothing");
    assert_eq!(pick.take("a"), Some(PICKED));
}

/// An armed pick counts as busy, so the picker's button stays off while it waits; and a host answer that comes before
/// the pick's first tick keeps its colour for the owner.
#[trial]
fn an_armed_pick_is_busy_and_an_answer_before_its_first_tick_keeps_its_colour() {
    let ctx = Context::default();
    let still = || -> Box<dyn CaptureSource> { Box::new(StillCapture::color(PICKED)) };
    let mut pick = ScreenPick::new();
    pick.arm("a");
    assert!(pick.busy(), "an armed pick is busy");
    assert!(pick.answer_armed(PICKED), "the armed pick takes the host's answer");
    pick.tick_with(&ctx, 1, &still);
    assert_eq!(pick.take("a"), Some(PICKED), "the answer survives the pick's first tick");
    assert!(!pick.busy(), "the answered pick has ended");
}

#[trial]
fn an_invalid_capture_ends_the_pick_with_a_status() {
    let ctx = Context::default();
    let words = ScreenPickerWords::default();
    let images = |images: Vec<craft_platform::screen::ScreenImage>| -> Box<dyn CaptureSource> {
        Box::new(StillCapture::new(Ok(craft_platform::screen::Capture::Images(images))))
    };

    // A pixel buffer of the wrong length.
    let mut broken = monitor([0, 0], [4, 4], 1);
    broken.rgba = Arc::new(vec![0; 7]);
    let mut pick = ScreenPick::new();
    pick.start("a");
    pick.tick_with(&ctx, 1, &|| images(vec![broken.clone()]));
    assert!(!pick.busy() && pick.take("a").is_none(), "a malformed image ends the pick without a colour");
    assert!(pick.take_status(&words).is_some(), "and says why");
    assert!(pick.take_status(&words).is_none(), "once");

    // A valid profile of another colour space: a CMYK monitor profile is not an RGB profile. The smallest grids make
    // it as valid as the default coated profile, which takes far longer to build.
    let mut odd = monitor([0, 0], [4, 4], 1);
    let params = craft_cms::synth::CmykParams { grid_a2b: 2, grid_b2a: 2, ..craft_cms::synth::CmykParams::default() };
    odd.icc_profile = Some(craft_cms::synth::cmyk_profile(&params).expect("the synthetic CMYK profile").to_bytes());
    let mut pick = ScreenPick::new();
    pick.start("a");
    pick.tick_with(&ctx, 1, &|| images(vec![odd.clone()]));
    assert!(!pick.busy() && pick.take("a").is_none());
    assert!(pick.take_status(&words).is_some(), "a profile of another colour space says why");
}

/// A fixture showing the capture windows of a pick that started over one 200 x 150 monitor.
fn capture_fixture() -> (Fixture, Rc<RefCell<ScreenPick>>) {
    capture_fixture_over(vec![monitor([0, 0], [200, 150], 1)])
}

/// A fixture showing the capture windows of a pick that started over `monitors`.
fn capture_fixture_over(monitors: Vec<craft_platform::screen::ScreenImage>) -> (Fixture, Rc<RefCell<ScreenPick>>) {
    let pick = Rc::new(RefCell::new(ScreenPick::new()));
    pick.borrow_mut().start("a");
    let shared = pick.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut pick = shared.borrow_mut();
        let images = monitors.clone();
        pick.tick_with(ui.ctx(), 1, &move || Box::new(StillCapture::new(Ok(craft_platform::screen::Capture::Images(images.clone())))));
        ScreenColorPicker::new(&mut pick, "Test").show(ui);
    });
    fixture.room(vec2(300.0, 200.0));
    fixture.settle();
    assert!(pick.borrow().busy(), "a valid capture keeps the pick running while its windows show");
    (fixture, pick)
}

#[trial]
fn every_way_out_of_the_capture_windows_ends_the_pick() {
    use craft_ui::testing::pointer;
    let words = ScreenPickerWords::default();

    let (mut fixture, pick) = capture_fixture();
    fixture.key(egui::Key::Escape, Modifiers::NONE);
    assert!(!pick.borrow().busy(), "Escape ends the pick");
    assert!(pick.borrow_mut().take("a").is_none() && pick.borrow_mut().take_status(&words).is_none(), "quietly");

    let (mut fixture, pick) = capture_fixture();
    let at = Pos2::new(50.0, 40.0);
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]);
    fixture.settle();
    assert!(!pick.borrow().busy(), "a right-click ends the pick");
    assert!(pick.borrow_mut().take("a").is_none() && pick.borrow_mut().take_status(&words).is_none(), "quietly");

    let (mut fixture, pick) = capture_fixture();
    fixture.click_at(at);
    assert!(!pick.borrow().busy(), "a click ends the pick");
    assert!(pick.borrow_mut().take("a").is_some(), "with the colour under it");
}

/// A click in the capture window over a scale 1 monitor beside a scale 2 one picks that monitor's pixel, also where its
/// pixel rect overlaps the scale 2 one's (macOS gives each origin in points times its own scale). Here the scale 2
/// monitor is 200 x 100 points at the origin and the scale 1 one is 100 x 150 points to its right, 50 above its top.
/// Guards a click that reads the other monitor's pixel at the same desktop coordinates.
#[trial]
fn a_click_on_a_monitor_beside_one_of_another_scale_picks_from_the_monitor_clicked() {
    let mut main = monitor([0, 0], [400, 200], 1);
    main.scale = 2.0;
    let side = monitor([200, -50], [100, 150], 2);
    let (mut fixture, pick) = capture_fixture_over(vec![main.clone(), side.clone()]);
    // 50 points across and 130 down on the scale 1 monitor: desktop pixel (250, 80), inside the scale 2 one's rect.
    fixture.click_at(Pos2::new(250.0, 80.0));
    assert!(!pick.borrow().busy(), "the click ends the pick");
    let color = pick.borrow_mut().take("a").expect("the colour under the click");
    assert_eq!(color, pixel_of(&side, 50, 130), "the pixel under the click on the monitor clicked");
    assert_ne!(color, pixel_of(&main, 250, 80), "not the other monitor's pixel at the same desktop coordinates");
}

/// The colour of pixel (`x`, `y`) of `m`.
fn pixel_of(m: &craft_platform::screen::ScreenImage, x: usize, y: usize) -> Srgba {
    let at = (y * m.size[0] as usize + x) * 4;
    Srgba::rgb(f32::from(m.rgba[at]) / 255.0, f32::from(m.rgba[at + 1]) / 255.0, f32::from(m.rgba[at + 2]) / 255.0)
}

#[trial]
fn the_sampler_tool_meets_the_tool_rules() {
    let mut tool = ToolFixture::with_view("Color Sampler", sampler_tool(&[]), sampler_view, |_, _| {});
    tool.check();
}

/// By default the armed eyedropper leaves Escape to the canvas: it reports no dismissal.
#[trial]
fn escape_leaves_an_eyedropper_that_does_not_take_it() {
    let eyedropper = EyedropperTool::new(EyedropperOptions::default(), |_, _, _| Some(PICKED));
    let mut tool = ToolFixture::with_view("Eyedropper", eyedropper, sampler_view, |_, _| {});
    tool.fixture().room(vec2(800.0, 600.0));
    tool.fixture().settle();
    tool.escape();
    assert!(!tool.tool_mut().cancelled(), "the tool took no Escape");
    assert!(tool.tool_mut().take().is_none());
}

#[trial]
fn escape_while_the_eyedropper_is_armed_reports_a_dismissal_and_no_pick() {
    let eyedropper = EyedropperTool::new(EyedropperOptions::default(), |_, _, _| Some(PICKED)).escape_dismisses();
    let mut tool = ToolFixture::with_view("Eyedropper", eyedropper, sampler_view, |_, _| {});
    tool.fixture().room(vec2(800.0, 600.0));
    tool.fixture().settle();
    tool.escape();
    assert!(tool.tool_mut().cancelled());
    assert!(!tool.tool_mut().cancelled());
    assert!(tool.tool_mut().take().is_none());
}

/// A monitor of `size` pixels at `origin` in the virtual desktop whose pixel (x, y) is (x, y, `tag`), so a pick shows
/// which monitor and which pixel it read.
fn monitor(origin: [i32; 2], size: [u32; 2], tag: u8) -> craft_platform::screen::ScreenImage {
    let rgba = (0..size[1]).flat_map(|y| (0..size[0]).flat_map(move |x| [x as u8, y as u8, tag, 255])).collect();
    craft_platform::screen::ScreenImage { origin, size, scale: 1.0, rgba: Arc::new(rgba), icc_profile: None, name: format!("monitor {tag}") }
}

/// Dragging from the picker's screen button and releasing outside the app's window picks the colour under the pointer on
/// whichever monitor it is over, not only inside the window. Guards the capture of every monitor ending without a colour.
#[trial]
fn a_release_outside_the_window_picks_the_colour_under_the_pointer_on_any_monitor() {
    let pick = Rc::new(RefCell::new(ScreenPick::new()));
    let shared = pick.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut color = PickedColor::rgb(Srgba::rgb(0.2, 0.5, 0.8));
        let out = ColorPicker::new("Foreground color", Bind::bound(&mut color)).layout(ColorPickerLayout::Compact).eyedropper(true).show(ui);
        if let Some(gesture) = out.screen_pick {
            shared.borrow_mut().hold(ui.ctx(), "fill", gesture);
        }
    });
    fixture.room(vec2(720.0, 640.0));
    fixture.settle();
    let button = fixture.by_label("Sample color from the screen").expect("the screen button");
    // The window is the first monitor; the second one starts where the first ends.
    let by = vec2(900.0 - button.center().x, 50.0 - button.center().y);
    fixture.drag(&button, by);
    assert!(pick.borrow().busy(), "a release outside the window captures the screen");
    let monitors = [monitor([0, 0], [720, 700], 1), monitor([720, 0], [400, 700], 2)];
    let capture = || -> Box<dyn CaptureSource> { Box::new(StillCapture::new(Ok(craft_platform::screen::Capture::Images(monitors.to_vec())))) };
    pick.borrow_mut().tick_with(&Context::default(), 1, &capture);
    assert!(!pick.borrow().busy(), "the pick ends with the capture");
    let color = pick.borrow_mut().take("fill").expect("the colour under the pointer");
    let released = button.center() + by;
    let under = |m: &craft_platform::screen::ScreenImage| {
        let (x, y) = ((released.x as i32 - m.origin[0]) as usize, (released.y as i32 - m.origin[1]) as usize);
        let at = (y * m.size[0] as usize + x) * 4;
        Srgba::rgb(f32::from(m.rgba[at]) / 255.0, f32::from(m.rgba[at + 1]) / 255.0, f32::from(m.rgba[at + 2]) / 255.0)
    };
    assert_eq!(color, under(&monitors[1]), "the pixel under the pointer on the monitor it is over");
    assert_ne!(color, under(&monitors[0]), "not the same coordinates on the first monitor");
}

/// A host's own press (a canvas tool's) let go outside the window picks the color there, and one let go inside the
/// window captures nothing.
#[trial]
fn a_host_press_let_go_outside_the_window_picks_the_color_there() {
    let pick = Rc::new(RefCell::new(ScreenPick::new()));
    let released = Rc::new(Cell::new(None));
    let (shared, at) = (pick.clone(), released.clone());
    let mut fixture = Fixture::new(move |ui| {
        if let Some(at) = at.take() {
            shared.borrow_mut().hold(ui.ctx(), "tool", ScreenPickGesture::released(at));
        }
    });
    fixture.window(vec2(300.0, 200.0));
    fixture.settle();
    released.set(Some(Pos2::new(150.0, 100.0)));
    fixture.frame(vec![]);
    assert!(!pick.borrow().busy(), "inside the window");

    released.set(Some(Pos2::new(340.0, 50.0)));
    fixture.frame(vec![]);
    assert!(pick.borrow().busy());
    let capture = || -> Box<dyn CaptureSource> {
        Box::new(StillCapture::new(Ok(craft_platform::screen::Capture::Images(vec![monitor([0, 0], [400, 300], 1)]))))
    };
    pick.borrow_mut().tick_with(&Context::default(), 1, &capture);
    assert!(!pick.borrow().busy());
    // Pixel (340, 50) of the monitor, whose first byte wraps at 256.
    assert_eq!(pick.borrow_mut().take("tool"), Some(Srgba::rgb(84.0 / 255.0, 50.0 / 255.0, 1.0 / 255.0)));
}

/// An armed pick waits while the pointer is over the app's window, on its last pixel too, and the OS reporting the
/// pointer gone (what it sends one pixel out) starts the capture once, though the pass it left in runs again. The
/// window losing the focus, a second arm and a change of the pick's target (the project it picks for closed) end the
/// wait; a host answer completes it for its owner only, and `answer_armed` completes the waiting pick once.
#[trial]
fn an_armed_pick_waits_in_the_app_starts_when_the_pointer_leaves_ends_on_focus_loss_and_takes_a_host_answer() {
    use craft_ui::testing::pointer;
    let pick = Rc::new(RefCell::new(ScreenPick::new()));
    let starts = Rc::new(Cell::new(0_u32));
    let rerun = Rc::new(Cell::new(false));
    let target = Rc::new(Cell::new(1_u64));
    let (shared, counted, discard, ticked_for) = (pick.clone(), starts.clone(), rerun.clone(), target.clone());
    let mut fixture = Fixture::new(move |ui| {
        if frame::discardable(ui.ctx()) && discard.replace(false) {
            frame::discard_pass(ui.ctx(), "rerun the pass the pointer left in");
        }
        let mut pick = shared.borrow_mut();
        let counted = counted.clone();
        pick.tick_with(ui.ctx(), ticked_for.get(), &move || -> Box<dyn CaptureSource> {
            counted.set(counted.get() + 1);
            Box::new(StillCapture::new(Ok(craft_platform::screen::Capture::Images(vec![monitor([0, 0], [200, 150], 1)]))))
        });
        ScreenColorPicker::new(&mut pick, "Test").show(ui);
    });
    fixture.window(vec2(300.0, 200.0));
    fixture.settle();
    let key = ScreenPick::key("a");

    // The pointer on the window's last pixel is over it: the pick stays armed and captures nothing.
    fixture.frame(vec![pointer::moved(Pos2::new(299.5, 199.5))]);
    pick.borrow_mut().arm("a");
    fixture.frame(vec![]).frame(vec![]);
    assert_eq!(pick.borrow().armed(), Some(key), "an armed pick waits over the window");
    assert_eq!(starts.get(), 0, "and starts no capture");

    // The window losing the focus ends the wait.
    fixture.frame(vec![pointer::window_blurred()]);
    assert_eq!(pick.borrow().armed(), None, "focus loss ends the armed pick");
    fixture.frame(vec![egui::Event::WindowFocused(true)]);

    // A second arm ends the wait too.
    pick.borrow_mut().arm("a");
    fixture.frame(vec![]);
    pick.borrow_mut().arm("b");
    fixture.frame(vec![]);
    assert_eq!(pick.borrow().armed(), None, "a second arm ends the armed pick");

    // A host answer completes the armed pick of its owner only.
    pick.borrow_mut().arm("a");
    fixture.frame(vec![]);
    pick.borrow_mut().answer("b", PICKED);
    assert_eq!(pick.borrow().armed(), Some(key), "another owner's answer leaves the pick armed");
    pick.borrow_mut().answer("a", PICKED);
    fixture.frame(vec![]);
    assert_eq!(pick.borrow_mut().take("a"), Some(PICKED), "the owner's answer is its colour");
    assert_eq!(pick.borrow().armed(), None, "and ends the pick");

    // `answer_armed` completes whatever pick waits, once.
    pick.borrow_mut().arm("a");
    fixture.frame(vec![]);
    assert!(pick.borrow_mut().answer_armed(PICKED), "a waiting pick takes the answer");
    assert_eq!(pick.borrow_mut().take("a"), Some(PICKED), "for its owner");
    assert!(!pick.borrow_mut().answer_armed(PICKED), "with nothing waiting no pick takes it");
    assert_eq!(starts.get(), 0, "no wait so far captured");

    // The pointer leaving the window starts the capture, once across both passes of the frame.
    pick.borrow_mut().arm("a");
    fixture.frame(vec![]);
    rerun.set(true);
    fixture.frame(vec![pointer::gone()]);
    assert!(fixture.passes() > 1, "the frame the pointer left in ran its pass again");
    assert_eq!(starts.get(), 1, "the pointer leaving starts one capture");
    assert!(pick.borrow().busy(), "the capture windows show");
    assert_eq!(pick.borrow().armed(), Some(key), "for the armed owner");
    pick.borrow_mut().cancel();
    fixture.settle();
    assert!(!pick.borrow().busy() && pick.borrow_mut().take("a").is_none(), "a cancel ends it without a colour");

    // A change of target ends the wait; a pick armed after it waits for the new target.
    fixture.frame(vec![pointer::moved(Pos2::new(150.0, 100.0))]);
    pick.borrow_mut().arm("a");
    fixture.frame(vec![]);
    assert_eq!(pick.borrow().armed(), Some(key), "the pick waits for its target");
    target.set(2);
    fixture.frame(vec![]);
    assert_eq!(pick.borrow().armed(), None, "a change of target ends the armed pick");
    pick.borrow_mut().arm("a");
    fixture.frame(vec![]).frame(vec![]);
    assert_eq!(pick.borrow().armed(), Some(key), "a pick armed for the new target waits");
    assert_eq!(starts.get(), 1, "and no wait since the first leave captured");
}

#[trial]
fn the_eyedropper_sample_menu_lists_the_sources_in_menu_order_with_lower_case_no() {
    use craft_color_ui::ui::{EyedropperWords, SampleSource};

    let words = EyedropperWords::default();
    let menu: Vec<(&str, String)> = SampleSource::ALL.into_iter().map(|source| (source.id(), source.label(&words).as_str().to_owned())).collect();
    assert_eq!(
        menu,
        [
            ("current", "Current Layer"),
            ("currentAndBelow", "Current & Below"),
            ("all", "All Layers"),
            ("allNoAdjustments", "All Layers no Adjustments"),
            ("currentAndBelowNoAdjustments", "Current & Below no Adjustments"),
        ]
        .map(|(id, label)| (id, label.to_owned())),
        "the reference application's Sample list: same ids and order, \"no\" in lower case"
    );
}

/// A canvas over a `size` document, Overscroll on, whose view starts at `zoom` around the document's centre and keeps
/// what the Eyedropper's passes set, as an app copies the host's view back. Returns the fixture, the view and the room.
fn scrolling_eyedropper(size: craft_behavior::kurbo::Size, zoom: f64) -> (Fixture, Rc<Cell<Option<CanvasView>>>) {
    let (fixture, (kept, _)) = eyedropper_over(size, zoom, true, None);
    (fixture, kept)
}

/// The view a canvas fixture keeps, and the last document point an Eyedropper sampled.
type Kept = (Rc<Cell<Option<CanvasView>>>, Rc<Cell<Option<[f64; 2]>>>);

/// [`scrolling_eyedropper`] with Overscroll `overscroll`, the view starting around `center` (else the document's
/// centre), and the last document point the Eyedropper sampled.
fn eyedropper_over(size: craft_behavior::kurbo::Size, zoom: f64, overscroll: bool, center: Option<Point>) -> (Fixture, Kept) {
    use craft_ui::canvas::{Canvas, NavigationOptions, ToolHost, tool_pass};
    use craft_ui::contract::ShowContainer as _;
    let sampled = Rc::new(Cell::new(None));
    let at = Rc::clone(&sampled);
    let sample = move |point: [f64; 2], _, _| {
        at.set(Some(point));
        Some(Srgba::rgb(1.0, 0.0, 0.0))
    };
    let tool = Rc::new(RefCell::new(EyedropperTool::new(EyedropperOptions::default(), sample)));
    let kept = Rc::new(Cell::new(None::<CanvasView>));
    let held = Rc::clone(&kept);
    let mut navigation = NavigationOptions::default();
    navigation.overscroll = overscroll;
    let center = center.unwrap_or(Point::new(size.width / 2.0, size.height / 2.0));
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let mut view = held.get().unwrap_or_else(|| CanvasView::new(room, center, zoom));
        view.rect = room;
        let mut reply = None;
        let _ = Canvas::new("Document").document(size).navigation(navigation).view(view).show(ui, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                reply = Some(ToolHost::new().run(ui, &pass, &mut *tool.borrow_mut()));
            }
        });
        held.set(Some(reply.and_then(|reply| reply.view).unwrap_or(view)));
    });
    fixture.room(vec2(800.0, 600.0));
    fixture.settle();
    (fixture, (kept, sampled))
}

/// The view's centre in screen points from its start: how far the drag scrolled.
fn scrolled(kept: &Rc<Cell<Option<CanvasView>>>, from: CanvasView) -> egui::Vec2 {
    let now = kept.get().expect("the canvas showed");
    vec2(((now.center.x - from.center.x) * now.zoom) as f32, ((now.center.y - from.center.y) * now.zoom) as f32)
}

#[trial]
fn an_eyedropper_drag_past_the_edge_scrolls_one_step_per_move_and_never_while_held_still() {
    use craft_ui::testing::pointer;
    // Measured in the reference application: each pointer move past the edge of the image area scrolls half the
    // distance past it, 1 to 32 screen points; a pointer held still does not scroll; a release outside scrolls once more.
    let (mut fixture, kept) = scrolling_eyedropper(craft_behavior::kurbo::Size::new(4000.0, 3000.0), 1.0);
    let start = kept.get().unwrap();
    let edge = start.rect.right();
    let y = start.rect.center().y;
    fixture.frame(vec![pointer::press(start.rect.center())]);
    let steps = |fixture: &mut Fixture, d: f32| {
        let before = kept.get().unwrap();
        fixture.frame(vec![pointer::moved(Pos2::new(edge + d, y))]);
        fixture.frame(vec![pointer::moved(Pos2::new(edge + d + 1.0, y))]);
        scrolled(&kept, before).x / 2.0
    };
    let inside = steps(&mut fixture, -2.0);
    assert_eq!(inside, 0.0, "inside the image area, even next to its edge, nothing scrolls");
    let near = steps(&mut fixture, 10.0);
    let far = steps(&mut fixture, 40.0);
    assert!(near > 0.0 && far > near, "a move further past the edge scrolls further: {near} then {far}");
    let capped = steps(&mut fixture, 200.0);
    let further = steps(&mut fixture, 400.0);
    assert!(capped > far && (further - capped).abs() < 1.0, "the step stops growing: {capped} then {further}");
    let held = kept.get().unwrap();
    for _ in 0..5 {
        fixture.frame(Vec::new());
    }
    assert_eq!(scrolled(&kept, held), vec2(0.0, 0.0), "a pointer held still does not scroll");
    fixture.frame(vec![pointer::release(Pos2::new(edge + 40.0, y))]);
    assert!(scrolled(&kept, held).x > 0.0, "the release outside scrolls one more step");
    let released = kept.get().unwrap();
    fixture.frame(vec![pointer::moved(Pos2::new(edge + 41.0, y))]);
    assert_eq!(scrolled(&kept, released), vec2(0.0, 0.0), "with the button up a move scrolls nothing");
}

#[trial]
fn an_eyedropper_drag_past_a_corner_scrolls_both_axes_the_same_screen_step_at_any_zoom() {
    use craft_ui::testing::pointer;
    let mut seen = Vec::new();
    for zoom in [0.5, 1.0, 2.0] {
        let (mut fixture, kept) = scrolling_eyedropper(craft_behavior::kurbo::Size::new(4000.0, 3000.0), zoom);
        let start = kept.get().unwrap();
        fixture.frame(vec![pointer::press(start.rect.center())]);
        let corner = start.rect.right_top() + vec2(40.0, -40.0);
        fixture.frame(vec![pointer::moved(corner)]);
        let by = scrolled(&kept, start);
        assert!(by.x > 0.0 && by.y < 0.0, "at {zoom}: past the top right corner both axes scroll toward it: {by:?}");
        seen.push(by);
    }
    assert!(seen.windows(2).all(|w| (w[0] - w[1]).length() < 0.01), "the step is in screen points at every zoom: {seen:?}");
}

#[trial]
fn an_eyedropper_drag_scrolls_into_the_pasteboard_up_to_the_scroll_bars_limit_also_when_the_document_fits() {
    use craft_ui::testing::pointer;
    for size in [craft_behavior::kurbo::Size::new(4000.0, 3000.0), craft_behavior::kurbo::Size::new(400.0, 300.0)] {
        let (mut fixture, kept) = scrolling_eyedropper(size, 1.0);
        let start = kept.get().unwrap();
        fixture.frame(vec![pointer::press(start.rect.center())]);
        let past = Pos2::new(start.rect.right() + 100.0, start.rect.center().y);
        let mut last = start;
        for k in 0..400 {
            fixture.frame(vec![pointer::moved(past + vec2(0.0, (k % 2) as f32))]);
            let now = kept.get().unwrap();
            if now.center == last.center {
                break;
            }
            last = now;
        }
        let now = kept.get().unwrap();
        let left = now.rect.left() as f64;
        let doc_right_on_screen = left + (size.width - (now.center.x - f64::from(now.rect.width()) / 2.0 / now.zoom)) * now.zoom;
        assert!(doc_right_on_screen < f64::from(now.rect.right()), "{size:?}: it scrolls into the pasteboard past the document's edge");
        assert!(doc_right_on_screen > left, "{size:?}: and stops while part of the document is still in view");
        fixture.frame(vec![pointer::moved(past + vec2(0.0, 5.0))]);
        assert_eq!(kept.get().unwrap().center, now.center, "{size:?}: at the limit it stays");
    }
}

#[trial]
fn with_overscroll_off_an_eyedropper_drag_past_the_edge_samples_through_the_view_the_canvas_keeps() {
    use craft_ui::testing::pointer;
    // The view starts at the right end of what the canvas allows with Overscroll off: two moves past the right edge in
    // one pass must not sample through a view the canvas then clamps back.
    let (mut fixture, (kept, sampled)) =
        eyedropper_over(craft_behavior::kurbo::Size::new(4000.0, 3000.0), 1.0, false, Some(Point::new(3900.0, 1500.0)));
    let start = kept.get().unwrap();
    fixture.frame(vec![pointer::press(start.rect.center())]);
    let (far, near) = (Pos2::new(start.rect.right() + 40.0, start.rect.center().y), Pos2::new(start.rect.right() - 400.0, start.rect.center().y));
    fixture.frame(vec![pointer::moved(far), pointer::moved(near)]);
    let view = kept.get().unwrap();
    let under = view.to_doc(near);
    assert_eq!(sampled.get(), Some([under.x, under.y]), "the pick is the pixel under the pointer in the view on screen");
}
