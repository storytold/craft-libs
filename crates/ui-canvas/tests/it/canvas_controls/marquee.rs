//! The selection outlines (20.6): a press away from every canvas control reaches the tool, a marquee maps its shape
//! through the view, the hover mask finds its edges, the range bands tile, and an app's `Adjust` reaches the lines
//! whether a canvas body shows them or a tool paints them.

use craft_behavior::kurbo::{Point, Rect as DocRect, Size};
use craft_behavior::{CancelReason, CanvasView};
use craft_ui::canvas::{Canvas, CanvasTool, ToolAction, ToolContext, ToolPath, ToolPointer};
use craft_ui::canvas_controls::{Marquee, MarqueeLook, MarqueeStyle, Measure, SmartGuides, SmartGuidesStyle, range_bands};
use craft_ui::contract::{Props as _, Show as _, ShowContainer as _};
use craft_ui::primitives::Draw;
use craft_ui::runtime::env::with_env;
use craft_ui::style::Adjust;
use craft_ui::testing::{Fixture, ToolFixture, trial};
use egui::{Pos2, Shape};

const BAND_WIDTH: f32 = 4.0;

#[trial]
fn range_bands_are_the_four_sides_cut_to_the_clip() {
    let rect = egui::Rect::from_min_max(Pos2::new(10.0, 10.0), Pos2::new(50.0, 40.0));
    let clip = egui::Rect::from_min_max(Pos2::ZERO, Pos2::new(100.0, 100.0));
    assert_eq!(range_bands(rect, BAND_WIDTH, clip).len(), 4);
    let far = egui::Rect::from_min_max(Pos2::new(-2.0e7, 10.0), Pos2::new(2.0e7, 40.0));
    let bands = range_bands(far, BAND_WIDTH, clip);
    assert!(bands.iter().all(|band| band.width() <= clip.width() + 4.0 * BAND_WIDTH), "no side keeps its 40-million-point length");
    assert!(range_bands(egui::Rect::NOTHING, BAND_WIDTH, clip).is_empty());
}

/// A width no other line of the frame has.
const WIDE: f32 = 13.0;
static WIDE_BAND: Adjust<MarqueeStyle> = Adjust::new("test.wide-band", |style, _| style.band_width = WIDE);
static WIDE_CAPS: Adjust<SmartGuidesStyle> = Adjust::new("test.wide-caps", |style, _| style.width = WIDE);

fn band() -> Marquee {
    Marquee::rect("Selection", DocRect::new(100.0, 50.0, 300.0, 200.0)).look(MarqueeLook::Band)
}

fn distance() -> [Measure; 1] {
    [Measure::new(Point::new(100.0, 250.0), Point::new(300.0, 250.0))]
}

/// Whether anything among `shapes` is drawn `WIDE` points wide.
fn has_wide(shapes: &[Shape]) -> bool {
    shapes.iter().any(|shape| match shape {
        Shape::Path(path) => path.stroke.width == WIDE,
        Shape::LineSegment { stroke, .. } => stroke.width == WIDE,
        Shape::Rect(rect) => (rect.rect.height() - WIDE).abs() < 0.51 || (rect.rect.width() - WIDE).abs() < 0.51,
        _ => false,
    })
}

/// A tool that paints the band and the distance, each as `adjusted` says.
struct Painter {
    adjusted: bool,
}

impl CanvasTool for Painter {
    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn paint(&self, _: &Draw<'_>, cx: &ToolContext<'_>) {
        cx.paint_marquee(&if self.adjusted { band().adjust(&WIDE_BAND) } else { band() });
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the band")
    }
}

#[trial]
fn an_adjustment_reaches_the_lines_of_a_canvas_body_and_of_a_tool() {
    let body = |paint: fn(&mut egui::Ui, egui::Rect)| {
        let mut fixture = Fixture::new(move |ui| {
            let view = CanvasView::new(ui.available_rect_before_wrap(), Point::new(200.0, 150.0), 1.0);
            let _ = Canvas::new("Document").document(Size::new(400.0, 300.0)).view(view).show(ui, |ui, body| paint(ui, body.rect));
        });
        fixture.settle();
        has_wide(&fixture.frame_shapes())
    };
    let tool = |adjusted: bool| {
        let view = |room: egui::Rect| CanvasView::new(room, Point::new(200.0, 150.0), 1.0);
        has_wide(&ToolFixture::with_view("Document", Painter { adjusted }, view, |_, _| {}).fixture().frame_shapes())
    };
    let shown = [
        (
            "the shared looks",
            body(|ui, at| {
                let _ = band().show_at(ui, at);
                let _ = SmartGuides::new(&[], &distance()).show_at(ui, at);
            }),
        ),
        ("a tool's shared look", tool(false)),
        (
            "a band",
            body(|ui, at| {
                let _ = band().adjust(&WIDE_BAND).show_at(ui, at);
            }),
        ),
        (
            "a band in a scope",
            body(|ui, at| {
                with_env(
                    ui,
                    |scope| _ = scope.adjust(&WIDE_BAND),
                    |ui| {
                        let _ = band().show_at(ui, at);
                    },
                );
            }),
        ),
        (
            "guides",
            body(|ui, at| {
                let _ = SmartGuides::new(&[], &distance()).adjust(&WIDE_CAPS).show_at(ui, at);
            }),
        ),
        ("a tool's band", tool(true)),
    ];
    for (at, (name, wide)) in shown.into_iter().enumerate() {
        assert_eq!(wide, at > 1, "{name}");
    }
}
