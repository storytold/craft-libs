//! The functions that also say where a path's anchors went: each anchor they follow is at the point
//! it was at.

use craft_geom::{PathData, SubPath};
use craft_pathops::addons::keep_shape::simplify_keep_shape_with_origin;
use craft_pathops::addons::pathtools::shapes::recognise_with_order;
use craft_pathops::addons::pathtools::{Stretch, insert_at_mapped, merged_anchor};
use craft_pathops::addons::{merge_duplicate_anchors, merge_duplicate_anchors_mapped, remove_collinear_anchors, remove_collinear_anchors_mapped};
use craft_pathops::{
    SimplifyOptions, refitted_key_anchor, simplify_with, simplify_with_origin, smooth_level, smooth_level_with_origin, start_nearest,
    start_nearest_with_anchors,
};
use kurbo::Point;

fn line(pts: &[(f64, f64)], closed: bool) -> SubPath {
    SubPath::polyline(&pts.iter().map(|&p| p.into()).collect::<Vec<_>>(), closed)
}

/// A row of points along a wave, the peaks sharp.
fn wave() -> SubPath {
    line(&(0..40_i32).map(|i| (f64::from(i) * 5.0, f64::from((i % 10 - 5).abs()) * 8.0)).collect::<Vec<_>>(), false)
}

fn square() -> SubPath {
    line(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)], true)
}

#[test]
fn inserted_anchors_move_the_ones_after_them() {
    let sp = square();
    let (out, marks, moved) = insert_at_mapped(&sp, &[(0, 0.5), (2, 0.25), (2, 0.75)]);
    assert_eq!((out.anchors.len(), marks.len(), moved.len()), (7, 3, 4));
    for (a, &to) in sp.anchors.iter().zip(&moved) {
        assert_eq!(a.p, out.anchors[to].p);
        assert!(!marks.contains(&to));
    }
}

#[test]
fn refits_report_the_anchors_they_keep() {
    let path = PathData::new(vec![line(&[(0.0, 0.0)], false), wave(), square()]);
    let opts = SimplifyOptions::default();
    let simplified = simplify_with_origin(&path, &opts);
    let smoothed = smooth_level_with_origin(&path, 50.0);
    assert_eq!(simplified.path, simplify_with(&path, &opts));
    assert_eq!(smoothed.path, smooth_level(&path, 50.0));
    for fitted in [simplified, smoothed] {
        assert!(fitted.anchors.len() > 2 && fitted.anchors.len() <= fitted.path.anchor_count());
        for (&(si, ai), &to) in &fitted.anchors {
            let p = fitted.path.subpaths[to.0].anchors[to.1].p;
            assert!(path.subpaths[si].anchors[ai].p.distance(p) < 1e-6, "{si}, {ai}");
            assert_eq!(refitted_key_anchor(&path, &fitted, (si, ai)), Some(to));
        }
        let dropped = (0..40).find(|&ai| !fitted.anchors.contains_key(&(1, ai))).unwrap();
        assert_eq!(refitted_key_anchor(&path, &fitted, (1, dropped)), None);
    }
}

#[test]
fn an_end_that_collapses_into_the_anchor_before_it_goes() {
    let sp = line(&[(0.0, 0.0), (0.0, 10.0), (1e-13, 10.0)], false);
    let fitted = simplify_with_origin(&PathData::single(sp), &SimplifyOptions::default());
    assert_eq!(fitted.path.subpaths[0].anchors.len(), 2);
    assert_eq!(fitted.anchors.get(&(0, 1)), Some(&(0, 1)));
    assert_eq!(fitted.anchors.get(&(0, 2)), None);
}

#[test]
fn anchors_left_by_a_keep_shape_simplify_come_from_their_points() {
    let sp = line(&(0..10).map(|i| (f64::from(i) * 10.0, 0.0)).chain([(90.0, 50.0)]).collect::<Vec<_>>(), false);
    let (out, kept) = simplify_keep_shape_with_origin(&sp, 1.0, true);
    assert!(out.anchors.len() < sp.anchors.len());
    assert_eq!(out.anchors.len(), kept.len());
    assert!(out.anchors.iter().zip(&kept).all(|(a, &from)| a.p == sp.anchors[from].p));
}

#[test]
fn a_closed_path_started_elsewhere_turns_its_anchors() {
    let sp = square();
    let start = Point::new(100.0, 50.0);
    let mut anchors: Vec<Option<usize>> = (0..4).map(Some).collect();
    let out = start_nearest_with_anchors(sp.clone(), start, &sp, &mut anchors);
    assert_eq!(out, start_nearest(sp.clone(), start, &sp));
    for (a, to) in sp.anchors.iter().zip(anchors) {
        assert_eq!(a.p, out.anchors[to.unwrap()].p);
    }
}

#[test]
fn a_recognized_shape_lists_the_anchors_in_its_order() {
    let mut sp = square();
    sp.anchors.rotate_left(1);
    let (shape, order) = recognise_with_order(&PathData::single(sp.clone())).unwrap();
    let outline = shape.path().unwrap();
    assert_eq!(order.len(), 4);
    for ((_, _, a), from) in outline.anchors().zip(order) {
        assert!(a.p.distance(sp.anchors[from].p) < 1e-6);
    }
}

#[test]
fn removed_collinear_anchors_shift_the_ones_after_them() {
    let sp = line(&[(0.0, 0.0), (50.0, 0.0), (100.0, 0.0), (100.0, 40.0), (100.0, 80.0), (0.0, 80.0)], true);
    let (mut out, mut counted) = (sp.clone(), sp.clone());
    assert_eq!(remove_collinear_anchors_mapped(&mut out, 0.005), [Some(0), None, Some(1), None, Some(2), Some(3)]);
    assert_eq!((remove_collinear_anchors(&mut counted, 0.005), counted), (2, out.clone()));
    // With nothing to remove, each anchor is where it was.
    assert_eq!(remove_collinear_anchors_mapped(&mut out, 0.005), [Some(0), Some(1), Some(2), Some(3)]);
    assert_eq!(remove_collinear_anchors_mapped(&mut line(&[(0.0, 0.0), (1.0, 0.0)], false), 0.005), [Some(0), Some(1)]);
}

#[test]
fn merged_anchors_go_to_the_one_they_merge_into() {
    let pts = [(0.0, 0.0), (50.0, 0.0), (50.0, 0.0), (100.0, 0.0), (100.0, 80.0), (0.0, 0.0), (0.0, 0.0)];
    let (mut closed, mut open, mut counted) = (line(&pts, true), line(&pts, false), line(&pts, true));
    assert_eq!(merge_duplicate_anchors_mapped(&mut closed, 0.01), [0, 1, 1, 2, 3, 0, 0]);
    assert_eq!(merge_duplicate_anchors_mapped(&mut open, 0.01), [0, 1, 1, 2, 3, 4, 4]);
    assert_eq!((merge_duplicate_anchors(&mut counted, 0.01), counted), (3, closed));
    assert_eq!(merge_duplicate_anchors_mapped(&mut line(&[], true), 0.01), [0_usize; 0]);
}

#[test]
fn anchors_outside_a_replaced_stretch_shift_with_it() {
    let sp = line(&[(0.0, 0.0), (10.0, 0.0), (20.0, 0.0), (30.0, 0.0), (40.0, 0.0)], false);
    let st = Stretch { subpath: 0, start: 1, segments: 2, reversed: false };
    let new = line(&[(0.0, 0.0), (10.0, 0.0), (30.0, 0.0), (40.0, 0.0)], false);
    let to: Vec<_> = (0..5).map(|i| merged_anchor(&sp, &new, st, i)).collect();
    assert_eq!(to, [Some(0), Some(1), None, Some(2), Some(3)]);
    // An anchor inside it that the new stretch has too stays.
    let new = line(&[(0.0, 0.0), (10.0, 0.0), (15.0, 0.0), (20.0, 0.0), (30.0, 0.0), (40.0, 0.0)], false);
    let to: Vec<_> = (0..5).map(|i| merged_anchor(&sp, &new, st, i)).collect();
    assert_eq!(to, [Some(0), Some(1), Some(3), Some(4), Some(5)]);
}
