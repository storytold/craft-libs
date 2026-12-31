//! Memoized views in a canvas's body: a view that reads the canvas's space or its tool input runs in every pass, and a
//! view that reads neither replays.

use craft_behavior::CanvasView;
use craft_behavior::kurbo::{Point, Size};
use craft_ui::buttons::Button;
use craft_ui::canvas::{Canvas, canvas_snap, canvas_space, tool_pass};
use craft_ui::contract::{Bind, Entry, MemoProps, MemoView, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::pickers::Select;
use craft_ui::runtime::env::Env;
use craft_ui::testing::layout::in_region;
use craft_ui::testing::{Fixture, MemoRun, last_frame_memo_runs, trial};
use egui::{Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const DOCUMENT: Size = Size::new(1200.0, 900.0);
const FRAMES: usize = 5;

/// A view that reads nothing of the canvas. Its select keeps its size across passes under a key of the whole scope
/// (`MeasureCx::kept`).
#[derive(MemoProps)]
struct Plain;

fn plain(_: &mut Plain, ui: &mut Ui) {
    let entries = [Entry::new(0u8, "First"), Entry::new(1, "Second")];
    let _ = Select::new("Plain", Bind::given(0u8), &entries).sizing(Sizing::Content).show(ui);
}

/// A view that reads what `reads` names of the canvas around it.
#[derive(MemoProps)]
struct Reader {
    reads: &'static str,
}

/// Returns where the document's origin shows, for the view that reads the space.
fn reader(props: &mut Reader, ui: &mut Ui) -> Option<Pos2> {
    Button::new(props.reads).show(ui);
    let env = Env::of(ui);
    match props.reads {
        "space" => canvas_space(&env.view()).map(|space| space.view.to_screen(Point::ORIGIN)),
        "snap" => {
            let _ = canvas_snap(&env.view());
            None
        }
        _ => {
            let _ = tool_pass(&env.view());
            None
        }
    }
}

const READERS: [&str; 3] = ["space", "snap", "tool"];

/// Over idle frames and over the frames of a pan, the view that reads nothing of the canvas replays in every pass. Each
/// view that reads the canvas runs, and the one that reads the space has the origin of the view the frame shows.
#[trial]
fn only_the_views_that_read_the_canvas_run_in_every_pass() {
    let center = Rc::new(Cell::new(Point::new(600.0, 450.0)));
    let origins = Rc::new(RefCell::new((None, None)));
    let (shown_center, seen) = (Rc::clone(&center), Rc::clone(&origins));
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let view = CanvasView::new(room, shown_center.get(), 1.0);
        Canvas::new("Document").document(DOCUMENT).view(view).show(ui, |ui, body| {
            let region = |at: usize| Rect::from_min_size(room.min + Vec2::new(20.0, 20.0 + 50.0 * at as f32), Vec2::new(140.0, 40.0));
            in_region(ui, region(0), |ui| MemoView::new("plain", Plain, plain).show(ui));
            for (at, reads) in READERS.into_iter().enumerate() {
                let origin = in_region(ui, region(at + 1), |ui| MemoView::new(reads, Reader { reads }, reader).show(ui).flatten());
                if reads == "space" {
                    *seen.borrow_mut() = (origin, canvas_space(&body.env).map(|space| space.view.to_screen(Point::ORIGIN)));
                }
            }
        });
    });
    fixture.settle();
    for pan in [0.0, 7.0] {
        for frame in 0..FRAMES {
            center.set(center.get() + craft_behavior::kurbo::Vec2::new(pan, 0.0));
            fixture.frame(Vec::new());
            let runs = last_frame_memo_runs(fixture.ctx());
            let of = |name: &str| -> Vec<MemoRun> { runs.iter().filter(|(of, _, _)| of.ends_with(name)).map(|(_, _, run)| *run).collect() };
            let plain = of("Plain");
            assert!(!plain.is_empty() && plain.iter().all(|run| *run == MemoRun::Replayed), "pan {pan}, frame {frame}: {plain:?}");
            let readers = of("Reader");
            assert!(readers.len() >= READERS.len() && readers.iter().all(|run| *run == MemoRun::Ran), "pan {pan}, frame {frame}: {readers:?}");
            let (read, shown) = *origins.borrow();
            assert!(read.is_some() && read == shown, "pan {pan}, frame {frame}: the reader has the view the frame shows: {read:?}, {shown:?}");
        }
    }
}
