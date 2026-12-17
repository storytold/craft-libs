//! A collection's scroll bar: the lane it takes beside the rows, and its own width.

use super::kit::{Count, List, ROW_H, Row};
use craft_ui::contract::{Props as _, SelectMode, ShowCollection as _};
use craft_ui::runtime::env::{Direction, Env, with_env};
use craft_ui::testing::layout::in_region;
use craft_ui::testing::{Frames, pointer, trial};
use egui::{Pos2, Rect, Shape, Ui, Vec2};
use std::cell::{Cell, RefCell};

const VIEW: Vec2 = Vec2::new(300.0, 200.0);
const ORIGIN: Pos2 = Pos2::new(10.0, 10.0);
/// The rows of the list.
const ROWS: usize = 40;
/// How far a measurement may differ.
const SLACK: f32 = 0.5;

/// The lane a bar takes beside the rows: the docked bar's thickness under the ambient theme.
fn lane_of(ui: &Ui) -> f32 {
    Env::of(ui).tokens.size.icon.md
}

/// The bar's track and thumb among the shapes a frame painted: the narrow, tall rects at the list's end edge.
fn bar_rects(shapes: &[Shape], lane: f32) -> Vec<Rect> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Rect(rect) if rect.rect.width() <= lane + 1.0 && rect.rect.height() >= ROW_H * 2.0 => Some(rect.rect),
            _ => None,
        })
        .collect()
}

/// The track of the bar: the taller of the two.
fn track_of(shapes: &[Shape], lane: f32) -> Rect {
    let mut rects = bar_rects(shapes, lane);
    rects.sort_by_key(|rect| -(rect.height() * 1000.0) as i64);
    rects.first().copied().unwrap_or(Rect::NOTHING)
}

/// The thumb of the bar: the shorter of the two. A bar that paints a track alone has no thumb.
fn thumb_of(shapes: &[Shape], lane: f32) -> Rect {
    let mut rects = bar_rects(shapes, lane);
    if rects.len() < 2 {
        return Rect::NOTHING;
    }
    rects.sort_by_key(|rect| (rect.height() * 1000.0) as i64);
    rects.first().copied().unwrap_or(Rect::NOTHING)
}

/// Shows a list of `rows` rows in a region, and reports the rows' rects and the lane the theme gives a docked bar.
fn show_list(ui: &mut Ui, rows: usize, rect: &Cell<Rect>, shown: &RefCell<Vec<Rect>>, lane: &Cell<f32>) {
    lane.set(lane_of(ui));
    in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
        let response = List::new(SelectMode::Single).id_salt("bar").show_items(ui, &Count(rows), &mut |_, _| Row::new());
        rect.set(response.response.rect);
        *shown.borrow_mut() = response.shown.iter().map(|row| row.rect).collect();
    });
}

/// A list whose rows run past its view takes a lane for its bar beside the rows, and the rows end where the lane
/// begins: no highlight runs under the bar.
#[trial]
fn a_list_that_scrolls_keeps_its_rows_clear_of_its_scroll_bar() {
    let mut frames = Frames::new();
    let (rect, shown, lane) = (Cell::new(Rect::NOTHING), RefCell::new(Vec::new()), Cell::new(0.0));
    let mut show = |ui: &mut Ui| show_list(ui, ROWS, &rect, &shown, &lane);
    frames.idle(3, &mut show);
    let rows = shown.borrow().clone();
    assert!(!rows.is_empty(), "the list shows rows");
    let shapes = frames.frame_shapes(&mut show);
    let track = track_of(&shapes, lane.get());
    assert!(track.is_positive(), "the bar paints a track: {shapes:?}");
    let right = rows.iter().map(|row| row.max.x).fold(f32::MIN, f32::max);
    assert!((track.min.x - right).abs() < SLACK, "the track butts against the rows: {track:?} and {right}");
    assert!(rows.iter().all(|row| row.max.x <= track.min.x + SLACK), "no row runs under the bar: {rows:?}");
    assert!((track.width() - lane.get()).abs() < SLACK, "the lane is as wide as the docked bar: {track:?}");
}

/// A list whose rows fit its view keeps its whole width: no empty lane at its end.
#[trial]
fn a_list_that_fits_keeps_its_rows_under_the_whole_width() {
    let mut frames = Frames::new();
    let (rect, shown, lane) = (Cell::new(Rect::NOTHING), RefCell::new(Vec::new()), Cell::new(0.0));
    let mut show = |ui: &mut Ui| show_list(ui, 2, &rect, &shown, &lane);
    frames.idle(3, &mut show);
    let rows = shown.borrow().clone();
    let shapes = frames.frame_shapes(&mut show);
    assert!(bar_rects(&shapes, lane.get()).is_empty(), "a list that fits paints no bar: {shapes:?}");
    let rect = rect.get();
    let right = rows.iter().map(|row| row.max.x).fold(f32::MIN, f32::max);
    assert!((right - rect.max.x).abs() < SLACK, "the rows reach the list's end edge: {right} in {rect:?}");
}

/// A list whose bar zooms its rows keeps the bar, even when the rows fit the view: a zoom bar that
/// is zoomed out to fit must stay, or there is no way to zoom back in.
#[trial]
fn a_zooming_list_keeps_its_bar_when_its_rows_fit() {
    let mut frames = Frames::new();
    let (rect, shown, lane) = (Cell::new(Rect::NOTHING), RefCell::new(Vec::new()), Cell::new(0.0));
    let mut show = |ui: &mut Ui| {
        lane.set(lane_of(ui));
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let response = List::new(SelectMode::Single).zooms_rows().id_salt("zoombar").show_items(ui, &Count(2), &mut |_, _| Row::new());
            rect.set(response.response.rect);
            *shown.borrow_mut() = response.shown.iter().map(|row| row.rect).collect();
        });
    };
    frames.idle(3, &mut show);
    let rows = shown.borrow().clone();
    assert_eq!(rows.len(), 2, "the rows fit the view: {rows:?}");
    let shapes = frames.frame_shapes(&mut show);
    let track = track_of(&shapes, lane.get());
    assert!(track.is_positive(), "the bar paints a track: {shapes:?}");
    let thumb = thumb_of(&shapes, lane.get());
    assert!(thumb.is_positive(), "the bar paints a thumb: {shapes:?}");
}

/// The bar of a list is the same width at rest and under the pointer: the row's end edge does not move when the
/// pointer comes near it.
#[trial]
fn the_bar_of_a_list_keeps_its_width_at_rest_and_under_the_pointer() {
    let mut frames = Frames::new();
    let (rect, shown, lane) = (Cell::new(Rect::NOTHING), RefCell::new(Vec::new()), Cell::new(0.0));
    let mut show = |ui: &mut Ui| show_list(ui, ROWS, &rect, &shown, &lane);
    frames.idle(3, &mut show);
    let rest = frames.frame_shapes(&mut show);
    let (rest_track, rest_thumb) = (track_of(&rest, lane.get()), thumb_of(&rest, lane.get()));
    assert!(rest_thumb.is_positive(), "the bar paints a thumb: {rest:?}");
    assert!((rest_thumb.width() - rest_track.width()).abs() < SLACK, "the thumb fills the track at rest: {rest_thumb:?} in {rest_track:?}");
    frames.frame(vec![pointer::moved(rest_track.center())], &mut show);
    let hover = frames.frame_shapes(&mut show);
    let (hover_track, hover_thumb) = (track_of(&hover, lane.get()), thumb_of(&hover, lane.get()));
    assert!((hover_track.width() - lane.get()).abs() < SLACK, "the track keeps the lane's width under the pointer: {hover_track:?}");
    assert!((hover_thumb.width() - lane.get()).abs() < SLACK, "the thumb keeps the lane's width under the pointer: {hover_thumb:?}");
    assert!(
        (hover_thumb.width() - hover_track.width()).abs() < SLACK,
        "the thumb fills the track under the pointer: {hover_thumb:?} in {hover_track:?}"
    );
}

/// The lane of a right-to-left list is at its start edge: the rows end where the lane begins, on the left.
#[trial]
fn a_right_to_left_list_keeps_its_rows_clear_of_its_scroll_bar_on_the_left() {
    let mut frames = Frames::new();
    let (rect, shown, lane) = (Cell::new(Rect::NOTHING), RefCell::new(Vec::new()), Cell::new(0.0));
    let mut show = |ui: &mut Ui| with_env(ui, |over| over.direction = Some(Direction::Rtl), |ui: &mut Ui| show_list(ui, ROWS, &rect, &shown, &lane));
    frames.idle(3, &mut show);
    let rows = shown.borrow().clone();
    assert!(!rows.is_empty(), "the list shows rows");
    let shapes = frames.frame_shapes(&mut show);
    let track = track_of(&shapes, lane.get());
    assert!(track.is_positive(), "the bar paints a track: {shapes:?}");
    let left = rows.iter().map(|row| row.min.x).fold(f32::MAX, f32::min);
    assert!((track.max.x - left).abs() < SLACK, "the track butts against the rows: {track:?} and {left}");
    assert!(rows.iter().all(|row| row.min.x >= track.max.x - SLACK), "no row runs under the bar: {rows:?}");
}
