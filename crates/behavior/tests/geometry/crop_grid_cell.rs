//! The crop overlay's Grid guide: square cells of one step on screen, centred in the frame as the turn grid's are,
//! with no line on the outline (photocraft#17671).

use craft_behavior::geometry::{CropGuide, turn_grid};
use kurbo::{Point, Rect};

/// The reference application's cell: 48 screen points at every zoom.
const CELL: f64 = 48.0;

/// Where the Grid guide's upright and level lines cross a `w` by `h` frame, in screen points, each sorted.
fn grid(w: f64, h: f64, grid_max: usize) -> (Vec<f64>, Vec<f64>) {
    let (mut xs, mut ys) = (Vec::new(), Vec::new());
    for line in CropGuide::Grid.guides(0, w, h, CELL, grid_max) {
        let [a, b] = line.as_slice() else { panic!("a Grid line is one segment: {line:?}") };
        if (a.x - b.x).abs() < 1e-9 {
            xs.push(a.x * w);
        } else {
            assert!((a.y - b.y).abs() < 1e-9, "a Grid line is upright or level: {line:?}");
            ys.push(a.y * h);
        }
    }
    xs.sort_by(f64::total_cmp);
    ys.sort_by(f64::total_cmp);
    (xs, ys)
}

/// `first`, `first + CELL`, ... `count` lines.
fn every_cell(first: f64, count: usize) -> Vec<f64> {
    (0..count).map(|i| first + i as f64 * CELL).collect()
}

fn assert_lines(got: &[f64], want: &[f64], what: &str) {
    assert_eq!(got.len(), want.len(), "{what}: {got:?}");
    for (g, w) in got.iter().zip(want) {
        assert!((g - w).abs() < 1e-6, "{what}: {got:?}, measured {want:?}");
    }
}

#[test]
fn grid_cells_are_48_points_centred_in_the_frame() {
    // The reference application's measured lines: a 600 x 400 frame at 100 %, the same document at 200 % and 50 %,
    // and a 400 x 600 frame at 100 %.
    for (w, h, xs, ys) in [
        (600.0, 400.0, every_cell(12.0, 13), every_cell(8.0, 9)),
        (1200.0, 800.0, every_cell(24.0, 25), every_cell(16.0, 17)),
        (300.0, 200.0, every_cell(6.0, 7), every_cell(4.0, 5)),
        (400.0, 600.0, every_cell(8.0, 9), every_cell(12.0, 13)),
    ] {
        let (got_x, got_y) = grid(w, h, 96);
        assert_lines(&got_x, &xs, &format!("upright lines of a {w} x {h} frame"));
        assert_lines(&got_y, &ys, &format!("level lines of a {w} x {h} frame"));
    }
}

#[test]
fn grid_lays_out_as_the_turn_grid() {
    for (w, h) in [(600.0, 400.0), (333.0, 517.0), (90.0, 47.0)] {
        let mut guide = CropGuide::Grid.guides(0, w, h, CELL, 96);
        let mut turn = turn_grid(w, h, CELL, Rect::new(0.0, 0.0, w, h));
        let key = |l: &Vec<Point>| (l[0].x, l[0].y, l[1].x, l[1].y);
        guide.sort_by(|a, b| key(a).partial_cmp(&key(b)).unwrap_or(std::cmp::Ordering::Equal));
        turn.sort_by(|a, b| key(a).partial_cmp(&key(b)).unwrap_or(std::cmp::Ordering::Equal));
        assert_eq!(guide, turn, "{w} x {h}: the Grid guide is the turn grid's layout");
    }
}

#[test]
fn no_grid_line_lies_on_the_outline() {
    for (w, h) in [(600.0, 400.0), (96.0, 96.0), (480.0, 144.0), (48.0, 30.0)] {
        let (xs, ys) = grid(w, h, 96);
        for x in &xs {
            assert!(*x > 1e-6 && *x < w - 1e-6, "{w} x {h}: an upright line at {x} on the outline");
        }
        for y in &ys {
            assert!(*y > 1e-6 && *y < h - 1e-6, "{w} x {h}: a level line at {y} on the outline");
        }
    }
}

#[test]
fn a_frame_past_the_line_limit_keeps_square_centred_cells() {
    let (w, h) = (20_000.0, 9_000.0);
    let (xs, ys) = grid(w, h, 96);
    assert!(xs.len() <= 96 && ys.len() <= 96, "at most 96 lines a side: {} and {}", xs.len(), ys.len());
    let gap = |v: &[f64]| v.windows(2).map(|p| p[1] - p[0]).fold(f64::NAN, f64::max);
    let (gx, gy) = (gap(&xs), gap(&ys));
    assert!((gx - gy).abs() < 1e-6, "the cells stay square: {gx} across, {gy} down");
    assert!(gx > CELL && (gx / CELL - (gx / CELL).round()).abs() < 1e-9, "a whole number of cells: {gx}");
    assert!(xs.iter().any(|x| (x - w / 2.0).abs() < 1e-6), "a line through the centre");
}
