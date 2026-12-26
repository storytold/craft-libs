use super::{Error, Mask, Position, Sheet};

fn rectangle(width: usize, height: usize) -> Mask {
    Mask::from_fn(width, height, |_, _| true).unwrap()
}

#[test]
fn a_frame_can_hold_an_insert_with_clearance() {
    let frame = Mask::from_fn(12, 12, |x, y| !(2..10).contains(&x) || !(2..10).contains(&y)).unwrap();
    let mut sheet = Sheet::new(12, 12, 1.0).unwrap();
    sheet.place(&frame, Position { x: 0, y: 0 }).unwrap();
    assert_eq!(sheet.find(&rectangle(7, 7)).unwrap(), None);
    let insert = rectangle(4, 4);
    let at = sheet.find(&insert).unwrap().unwrap();
    assert!((3..=5).contains(&at.x) && (3..=5).contains(&at.y), "{at:?}");
    assert_eq!(sheet.find(&insert).unwrap(), Some(at), "search does not reserve cells");
    sheet.place(&insert, at).unwrap();
    assert_eq!(sheet.place(&insert, at), Err(Error::Occupied));
}

#[test]
fn a_roll_grows_until_the_height_limit() {
    let piece = rectangle(71, 3);
    let mut roll = Sheet::new(71, 7, 1.0).unwrap();
    let first = roll.find(&piece).unwrap().unwrap();
    roll.place(&piece, first).unwrap();
    let second = roll.find(&piece).unwrap().unwrap();
    assert!(second.y > first.y + 2);
    roll.place(&piece, second).unwrap();
    assert_eq!(roll.find(&piece).unwrap(), None);
}

#[test]
fn overlap_checks_align_cells_across_word_boundaries() {
    let mut sheet = Sheet::new(132, 1, 0.0).unwrap();
    sheet.place(&rectangle(65, 1), Position { x: 3, y: 0 }).unwrap();
    let wide = rectangle(64, 1);
    assert_eq!(sheet.place(&wide, Position { x: 67, y: 0 }), Err(Error::Occupied));
    let at = sheet.find(&wide).unwrap().unwrap();
    assert_eq!(at, Position { x: 68, y: 0 });
    sheet.place(&wide, at).unwrap();
    assert_eq!(sheet.find(&wide).unwrap(), None);
}

#[test]
fn tiny_positive_clearance_reserves_occupied_and_touching_cells() {
    let cell = rectangle(1, 1);
    let mut sheet = Sheet::new(4, 4, 1e-200).unwrap();
    let at = Position { x: 0, y: 0 };
    sheet.place(&cell, at).unwrap();
    assert_eq!(sheet.place(&cell, at), Err(Error::Occupied));
    assert_eq!(sheet.place(&cell, Position { x: 1, y: 1 }), Err(Error::Occupied));
    assert_eq!(sheet.place(&cell, Position { x: 2, y: 0 }), Ok(()));
}

#[test]
fn integer_clearance_boundaries_fit_in_both_orientations() {
    let cell = rectangle(1, 1);
    for (width, height, at) in [(9, 26, Position { x: 8, y: 25 }), (26, 9, Position { x: 25, y: 8 })] {
        for clearance in [25.0_f64.next_down(), 25.0, 25.0_f64.next_up()] {
            let mut sheet = Sheet::new(width, height, clearance).unwrap();
            sheet.place(&cell, Position { x: 0, y: 0 }).unwrap();
            if clearance <= 25.0 {
                assert_eq!(sheet.find(&cell).unwrap(), Some(at), "{width}x{height}, {clearance}");
                sheet.place(&cell, at).unwrap();
            } else {
                assert_eq!(sheet.find(&cell).unwrap(), None);
                let before = sheet.bits.clone();
                assert_eq!(sheet.place(&cell, at), Err(Error::Occupied));
                assert_eq!(sheet.bits, before);
            }
        }
    }
}

#[test]
fn clearance_reservations_match_discrete_edge_distances() {
    let cell = rectangle(1, 1);
    for clearance in [0.0, f64::from_bits(1), 1.0, 2.5, 5.0, 13.0, 25.0, 362.0_f64.sqrt().next_up(), f64::MAX] {
        let mut sheet = Sheet::new(32, 32, clearance).unwrap();
        sheet.place(&cell, Position { x: 0, y: 0 }).unwrap();
        for y in 0_usize..32 {
            for x in 0_usize..32 {
                let dx = x.saturating_sub(1);
                let dy = y.saturating_sub(1);
                let expected = (x == 0 && y == 0) || ((dx * dx + dy * dy) as f64).sqrt() < clearance;
                let mut budget = super::MAX_WORK;
                assert_eq!(sheet.fits(&cell, Position { x, y }, &mut budget).unwrap(), !expected, "({x}, {y}), clearance {clearance}");
            }
        }
    }
}

#[test]
fn rounding_cannot_admit_a_cell_inside_clearance() {
    let cell = rectangle(1, 1);
    let distance = 362.0_f64.sqrt();
    for at in [Position { x: 20, y: 2 }, Position { x: 2, y: 20 }] {
        for clearance in [distance, distance.next_up()] {
            let mut sheet = Sheet::new(21, 21, clearance).unwrap();
            sheet.place(&cell, Position { x: 0, y: 0 }).unwrap();
            let before = sheet.bits.clone();
            if clearance == distance {
                sheet.place(&cell, at).unwrap();
            } else {
                assert_eq!(sheet.place(&cell, at), Err(Error::Occupied));
                assert_eq!(sheet.bits, before);
            }
        }
    }
}

#[test]
fn invalid_sizes_and_failed_placements_do_not_reserve_cells() {
    assert!(matches!(Mask::from_fn(usize::MAX, 4, |_, _| true), Err(Error::Dimensions)));
    assert!(matches!(Mask::from_fn(4, 4, |_, _| false), Err(Error::EmptyMask)));
    assert!(matches!(Sheet::new(8, 9, f64::INFINITY), Err(Error::Clearance)));
    let mut sheet = Sheet::new(8, 9, 0.0).unwrap();
    assert_eq!(sheet.place(&rectangle(8, 9), Position { x: 1, y: 0 }), Err(Error::Occupied));
    assert_eq!(sheet.find(&rectangle(8, 9)).unwrap(), Some(Position { x: 0, y: 0 }));
}
