use std::cell::Cell;

use super::*;

const FILE_SIZE: usize = 192;

fn put_pointer(file: &mut [u8], at: usize, width: usize, value: u64) {
    file[at..at + width].copy_from_slice(&value.to_be_bytes()[8 - width..]);
}

fn fixture(pointer_bytes: usize, hierarchy_start: usize, level_start: usize, tiles: [u64; 2]) -> (Vec<u8>, Range<usize>) {
    let mut file = vec![0xa5; FILE_SIZE];

    // A 69-by-1 grayscale image needs one full tile and one five-pixel tile.
    for at in [hierarchy_start, level_start] {
        file[at..at + 4].copy_from_slice(&69u32.to_be_bytes());
        file[at + 4..at + 8].copy_from_slice(&1u32.to_be_bytes());
    }
    file[hierarchy_start + 8..hierarchy_start + 12].copy_from_slice(&1u32.to_be_bytes());
    let first_level = hierarchy_start + 12;
    let hierarchy_end = first_level + pointer_bytes;
    put_pointer(&mut file, first_level, pointer_bytes, level_start as u64);
    put_pointer(&mut file, hierarchy_end, pointer_bytes, 0);

    let table_start = level_start + 8;
    for (index, value) in tiles.into_iter().chain([0]).enumerate() {
        put_pointer(&mut file, table_start + index * pointer_bytes, pointer_bytes, value);
    }
    (file, hierarchy_start..hierarchy_end)
}

#[test]
fn frames_legacy_tiles_before_the_level() {
    let (file, header) = fixture(4, 16, 96, [45, 79]);
    let frames = read(&file, header, 96, 4, 2, &|| true).expect("legacy tile frames");
    assert_eq!(frames.ranges().collect::<Vec<_>>(), [45..79, 79..96]);
}

#[test]
fn frames_current_tiles_after_the_level() {
    let (file, header) = fixture(8, 16, 60, [105, 130]);
    let frames = read(&file, header, 60, 8, 2, &|| true).expect("current tile frames");
    assert_eq!(frames.ranges().collect::<Vec<_>>(), [105..130, 130..FILE_SIZE]);
}

#[test]
fn bounds_the_last_tile_at_the_hierarchy_header() {
    let (file, header) = fixture(8, 104, 32, [73, 88]);
    let frames = read(&file, header, 32, 8, 2, &|| true).expect("tiles below the hierarchy");
    assert_eq!(frames.ranges().collect::<Vec<_>>(), [73..88, 88..104]);
}

#[test]
fn rejects_tiles_across_or_inside_known_structures() {
    for (hierarchy, level, tiles) in [(16, 64, [49, 113]), (16, 64, [49, 64]), (16, 64, [76, 113]), (104, 32, [73, 137]), (104, 32, [108, 137])] {
        let (file, header) = fixture(4, hierarchy, level, tiles);
        assert!(read(&file, header, level, 4, 2, &|| true).is_err());
    }
}

#[test]
fn rejects_overlapping_hierarchy_and_level_metadata() {
    let (file, header) = fixture(4, 76, 64, [105, 130]);
    assert!(read(&file, header, 64, 4, 2, &|| true).is_err());
}

#[test]
fn rejects_invalid_tile_pointers() {
    for tiles in [[92, 92], [98, 92], [0, 92], [92, FILE_SIZE as u64], [92, u64::MAX]] {
        let (file, header) = fixture(8, 16, 48, tiles);
        assert!(read(&file, header, 48, 8, 2, &|| true).is_err());
    }
}

#[test]
fn requires_exactly_the_expected_tile_pointers_and_a_zero() {
    let (mut file, header) = fixture(4, 16, 64, [87, 113]);
    assert!(read(&file, header.clone(), 64, 4, 1, &|| true).is_err());
    assert!(read(&file, header.clone(), 64, 4, 3, &|| true).is_err());
    assert!(read(&file[..83], header.clone(), 64, 4, 2, &|| true).is_err());

    put_pointer(&mut file, 80, 4, 141);
    assert!(read(&file, header, 64, 4, 2, &|| true).is_err());
}

#[test]
fn dummy_level_positions_do_not_affect_framing() {
    let (mut file, header) = fixture(8, 52, 125, [24, 39]);
    put_pointer(&mut file, header.end, 8, 4);
    put_pointer(&mut file, header.end + 8, 8, 166);
    put_pointer(&mut file, header.end + 16, 8, 0);
    let frames = read(&file, header, 125, 8, 2, &|| true).expect("tiles before both headers");
    assert_eq!(frames.ranges().collect::<Vec<_>>(), [24..39, 39..52]);
}

#[test]
fn interrupts_pointer_validation() {
    let (file, header) = fixture(4, 16, 64, [87, 113]);
    let keep_reading = Cell::new(true);
    let result = read(&file, header, 64, 4, 2, &|| keep_reading.replace(false));
    assert!(matches!(result, Err(Error::Cancelled)));
}
