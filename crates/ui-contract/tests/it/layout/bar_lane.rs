//! A scroll body whose content is taller beside the vertical bar's lane than at the full width (wrapped text): the
//! body shows no bar when the content fits the view at the full width, and scrolls to the end of the content it lays
//! out beside the bar when it does not.

use craft_behavior::ColumnKey;
use craft_ui::contract::{ContainerProps, Props as _, Scroll, Show as _, ShowContainer as _, Sizing};
use craft_ui::layout::ambient_width;
use craft_ui::testing::layout::Block;
use craft_ui::testing::{Frames, is_measuring, pointer, trial};
use craft_ui_test_kit::body::Slab;
use egui::{Pos2, Rect, Ui, Vec2};
use std::cell::Cell;

/// The container's rect.
const AT: Rect = Rect { min: Pos2::new(20.0, 20.0), max: Pos2::new(220.0, 120.0) };

/// A column the rows of a label-column body read, other than its labels.
const COLUMN: ColumnKey = ColumnKey::new("values");

/// The content's height, in views, at the widths of at least `full` and at the narrower ones.
#[derive(Clone, Copy, Debug)]
struct Content {
    full: f32,
    at_full: f32,
    narrower: f32,
}

impl Content {
    /// Content as tall at every width.
    fn even(views: f32) -> Self {
        Self { full: 0.0, at_full: views, narrower: views }
    }
}

/// The width the content was laid out at in the body's last real run, and where its block lay after a wheel to the
/// end, under `content`.
fn laid_out(content: Content) -> (f32, Rect) {
    let (width, block) = (Cell::new(f32::NAN), Cell::new(Rect::NOTHING));
    let mut show = |ui: &mut Ui| {
        let props = ContainerProps::new().sizing(Sizing::Fill).scroll(Scroll::vertical());
        Slab::new(props).id_salt("wraps").show_at(ui, AT, |ui, _| {
            let room = ui.available_width();
            let views = if room >= content.full - 0.5 { content.at_full } else { content.narrower };
            let rect = Block::new(Vec2::new(room, AT.height() * views)).show(ui).rect;
            if !is_measuring(ui.ctx()) {
                width.set(room);
                block.set(rect);
            }
        });
    };
    let mut frames = Frames::new();
    frames.frame(vec![pointer::moved(AT.center())], &mut show);
    frames.idle(4, &mut show);
    frames.frame(vec![pointer::wheel(-10_000.0)], &mut show);
    frames.idle(4, &mut show);
    (width.get(), block.get())
}

#[trial]
fn content_that_fits_at_the_full_width_shows_no_bar() {
    let (full, _) = laid_out(Content::even(0.5));
    let (lane, _) = laid_out(Content::even(1.5));
    assert!(full.is_finite() && lane.is_finite() && lane < full - 0.5, "content that overflows lies beside the bar: full {full}, beside {lane}");
    let (wraps, _) = laid_out(Content { full, at_full: 0.5, narrower: 1.5 });
    assert!((wraps - full).abs() < 0.5, "content that fits at the full width takes it, with no bar: full {full}, laid out at {wraps}");
}

#[trial]
fn a_label_column_that_settles_into_a_view_of_overflow_runs_no_full_width_measure() {
    let (full, _) = laid_out(Content::even(0.5));
    let at_full = Cell::new(0_usize);
    let mut show = |ui: &mut Ui| {
        let props = ContainerProps::new().sizing(Sizing::Fill).scroll(Scroll::vertical()).label_column(true);
        Slab::new(props).id_salt("settles").show_at(ui, AT, |ui, _| {
            let room = ui.available_width();
            // The first row reads the column before the second widens it: the first sweep finds the narrower width and
            // the settled sweep the wider one.
            let first = ambient_width(ui.ctx(), &COLUMN, 10.0).unwrap_or(10.0);
            let _ = ambient_width(ui.ctx(), &COLUMN, 50.0);
            let views = if first < 50.0 - 0.5 { 1.5 } else { 3.0 };
            Block::new(Vec2::new(room, AT.height() * views)).show(ui);
            if is_measuring(ui.ctx()) && room >= full - 0.5 {
                at_full.set(at_full.get() + 1);
            }
        });
    };
    let mut frames = Frames::new();
    frames.frame(vec![pointer::moved(AT.center())], &mut show);
    frames.idle(4, &mut show);
    assert_eq!(at_full.get(), 0, "content that settles a view or more past the lane is not measured at the full width ({full})");
}

#[trial]
fn content_that_overflows_at_the_full_width_too_scrolls_to_its_end_beside_the_bar() {
    let (full, _) = laid_out(Content::even(0.5));
    let (width, block) = laid_out(Content { full, at_full: 1.2, narrower: 1.6 });
    assert!(width < full - 0.5, "content that overflows at the full width lies beside the bar: full {full}, laid out at {width}");
    assert!((block.max.y - AT.max.y).abs() < 0.5, "a wheel to the end shows the end of the content laid out beside the bar: {block:?} in {AT:?}");
}
