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
fn invalid_sizes_and_failed_placements_do_not_reserve_cells() {
    assert!(matches!(Mask::from_fn(usize::MAX, 4, |_, _| true), Err(Error::Dimensions)));
    assert!(matches!(Mask::from_fn(4, 4, |_, _| false), Err(Error::EmptyMask)));
    assert!(matches!(Sheet::new(8, 9, f64::INFINITY), Err(Error::Clearance)));
    let mut sheet = Sheet::new(8, 9, 0.0).unwrap();
    assert_eq!(sheet.place(&rectangle(8, 9), Position { x: 1, y: 0 }), Err(Error::Occupied));
    assert_eq!(sheet.find(&rectangle(8, 9)).unwrap(), Some(Position { x: 0, y: 0 }));
}
