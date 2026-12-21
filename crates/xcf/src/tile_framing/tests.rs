use std::cell::Cell;

use super::*;

fn framed_file(level: usize, width: usize, offsets: &[u64], terminator: u64) -> Vec<u8> {
    let mut file = vec![0xa9; 211];
    let image_width = if offsets.len() == 1 { 1_u32 } else { 65_u32 };
    file[level..level + 4].copy_from_slice(&image_width.to_be_bytes());
    file[level + 4..level + 8].copy_from_slice(&1_u32.to_be_bytes());
    let mut cursor = level + 8;
    for pointer in offsets.iter().copied().chain([terminator]) {
        file[cursor..cursor + width].copy_from_slice(&pointer.to_be_bytes()[8 - width..]);
        cursor += width;
    }
    file
}

#[test]
fn tile_region_can_occupy_any_gap_around_the_two_headers() {
    // Each fixture has two tiles. The last frame reaches the next known
    // header, or the end of the file when both headers precede the tiles.
    let placements = [(19, 57, 127, 211), (19, 127, 57, 127), (57, 127, 19, 57), (57, 19, 127, 211), (127, 19, 57, 127), (127, 57, 19, 57)];
    for width in [4, 8] {
        for (hierarchy, level, tile, limit) in placements {
            let header = hierarchy..hierarchy + 12 + width;
            let file = framed_file(level, width, &[tile as u64, (tile + 3) as u64], 0);
            let frames = read(&file, header, level, width, 2, &|| true).unwrap();
            assert_eq!(frames.ranges().collect::<Vec<_>>(), vec![tile..tile + 3, tile + 3..limit]);
        }
    }
}

#[test]
fn tile_region_can_touch_both_headers() {
    // Level bytes occupy 25..45, tiles occupy 45..50, hierarchy occupies 50..66.
    let file = framed_file(25, 4, &[45, 49], 0);
    let frames = read(&file, 50..66, 25, 4, 2, &|| true).unwrap();
    assert_eq!(frames.ranges().collect::<Vec<_>>(), vec![45..49, 49..50]);

    // Hierarchy bytes occupy 9..25, tiles occupy 25..30, level occupies 30..50.
    let file = framed_file(30, 4, &[25, 29], 0);
    let frames = read(&file, 9..25, 30, 4, 2, &|| true).unwrap();
    assert_eq!(frames.ranges().collect::<Vec<_>>(), vec![25..29, 29..30]);
}

#[test]
fn one_tile_can_use_the_last_byte_of_the_file() {
    let file = framed_file(53, 8, &[210], 0);
    let frames = read(&file, 17..37, 53, 8, 1, &|| true).unwrap();
    assert_eq!(frames.ranges().collect::<Vec<_>>(), vec![210..211]);
}

#[test]
fn malformed_tile_offsets_are_rejected() {
    for offsets in [
        [0, 101],
        [211, 212],
        [21, 101], // first tile is in the hierarchy header
        [56, 101], // first tile is in the level header
        [101, 0],
        [101, 101],
        [101, 100],
        [101, 211],
        [101, u64::MAX],
        [19, 21],  // next tile starts in the hierarchy header
        [19, 101], // hierarchy and level headers interrupt the tile series
        [47, 53],  // next tile starts exactly at the level header
        [47, 101], // level header interrupts the tile series
    ] {
        let file = framed_file(53, 8, &offsets, 0);
        assert!(read(&file, 21..41, 53, 8, 2, &|| true).is_err(), "accepted offsets {offsets:?}");
    }
}

#[test]
fn invalid_header_extents_and_table_sizes_are_rejected() {
    let file = framed_file(53, 8, &[101, 109], 0);
    for header in [0..20, 21..21, 21..212, 51..71, 81..101] {
        assert!(read(&file, header, 53, 8, 2, &|| true).is_err());
    }

    assert!(read(&file[..84], 21..41, 53, 8, 2, &|| true).is_err());
    assert!(read(&file, 21..41, 53, 3, 2, &|| true).is_err());
    assert!(read(&file, 21..41, 53, 8, 0, &|| true).is_err());
    assert!(read(&file, 21..41, 53, 8, usize::MAX, &|| true).is_err());
    assert!(read(&file, 21..41, usize::MAX, 8, 2, &|| true).is_err());
    assert!(read(&file, 21..41, usize::MAX - 8, 8, 2, &|| true).is_err());
}

#[test]
fn tile_pointer_table_requires_zero_after_expected_number_of_entries() {
    let file = framed_file(53, 4, &[101, 109], 113);
    assert!(read(&file, 21..37, 53, 4, 2, &|| true).is_err());
}

#[test]
fn cancellation_is_observed_before_parsing_and_between_tiles() {
    let file = framed_file(53, 4, &[101, 109], 0);
    for allowed_checks in [0, 1, 2] {
        let checks = Cell::new(0);
        let result = read(&file, 21..37, 53, 4, 2, &|| {
            checks.set(checks.get() + 1);
            checks.get() <= allowed_checks
        });
        assert!(matches!(result, Err(Error::Cancelled)));
        assert_eq!(checks.get(), allowed_checks + 1);
    }
}

#[test]
fn adjacent_frames_supply_raw_grayscale_samples_for_a_partial_edge_tile() {
    let image_width = 67;
    let image_height = 3;
    let first_tile_width = 64;
    let edge_tile_width = image_width - first_tile_width;
    let level = 15;
    let first_tile_start = level + 8 + 3 * 4;
    let edge_tile_start = first_tile_start + first_tile_width * image_height;
    let hierarchy_start = edge_tile_start + edge_tile_width * image_height;
    let hierarchy_end = hierarchy_start + 16;

    let mut file = framed_file(level, 4, &[first_tile_start as u64, edge_tile_start as u64], 0);
    file.resize(hierarchy_end + 4, 0);
    file[level..level + 4].copy_from_slice(&(image_width as u32).to_be_bytes());
    file[level + 4..level + 8].copy_from_slice(&(image_height as u32).to_be_bytes());
    file.copy_within(level..level + 8, hierarchy_start);
    file[hierarchy_start + 8..hierarchy_start + 12].copy_from_slice(&1_u32.to_be_bytes());
    file[hierarchy_start + 12..hierarchy_end].copy_from_slice(&(level as u32).to_be_bytes());

    let expected: Vec<u8> = (0..image_width * image_height).map(|n| n as u8).collect();
    for (row, scanline) in expected.chunks_exact(image_width).enumerate() {
        let (first, edge) = scanline.split_at(first_tile_width);
        let first_start = first_tile_start + row * first_tile_width;
        file[first_start..first_start + first_tile_width].copy_from_slice(first);
        let edge_start = edge_tile_start + row * edge_tile_width;
        file[edge_start..edge_start + edge_tile_width].copy_from_slice(edge);
    }

    let hierarchy = hierarchy_start..hierarchy_end;
    let frames = read(&file, hierarchy, level, 4, 2, &|| true).unwrap();
    let ranges: Vec<_> = frames.ranges().collect();
    assert_eq!(ranges, [first_tile_start..edge_tile_start, edge_tile_start..hierarchy_start]);
    let mut decoded = vec![0; expected.len()];
    for (range, col, width) in [(ranges[0].clone(), 0, first_tile_width), (ranges[1].clone(), first_tile_width, edge_tile_width)] {
        let raw = file[range].get(..width * image_height).unwrap();
        for (row, samples) in raw.chunks_exact(width).enumerate() {
            let start = row * image_width + col;
            decoded[start..start + width].copy_from_slice(samples);
        }
    }
    assert_eq!(decoded, expected);

    file.remove(hierarchy_start - 1);
    let short_hierarchy = hierarchy_start - 1..hierarchy_end - 1;
    let frames = read(&file, short_hierarchy, level, 4, 2, &|| true).unwrap();
    let range = frames.ranges().last().unwrap();
    assert_eq!(range, edge_tile_start..hierarchy_start - 1);
    assert!(file[range].get(..edge_tile_width * image_height).is_none());
}

#[test]
fn hierarchy_suffix_bytes_do_not_introduce_additional_boundaries() {
    let hierarchy = 19..35;
    let level = 101;
    let mut file = framed_file(level, 4, &[53, 69], 0);
    let initial = read(&file, hierarchy.clone(), level, 4, 2, &|| true).unwrap();
    assert_eq!(initial.ranges().collect::<Vec<_>>(), vec![53..69, 69..101]);

    // A dummy entry could contain a number that points into either tile.
    // The caller recognizes only the known hierarchy extent.
    file[35..39].copy_from_slice(&55_u32.to_be_bytes());
    file[39..43].copy_from_slice(&71_u32.to_be_bytes());
    file[43..47].copy_from_slice(&0_u32.to_be_bytes());
    let modified = read(&file, hierarchy, level, 4, 2, &|| true).unwrap();
    assert_eq!(modified.ranges().collect::<Vec<_>>(), initial.ranges().collect::<Vec<_>>());
}

#[test]
fn expected_tile_count_must_match_the_pointer_table() {
    let level = 53;
    let hierarchy = 21..37;
    let mut file = framed_file(level, 4, &[101, 109], 0);
    file[73..77].copy_from_slice(&0_u32.to_be_bytes());

    assert!(read(&file, hierarchy.clone(), level, 4, 1, &|| true).is_err());
    assert!(read(&file, hierarchy.clone(), level, 4, 3, &|| true).is_err());
    let frames = read(&file, hierarchy, level, 4, 2, &|| true).unwrap();
    assert_eq!(frames.ranges().count(), 2);
}

fn put_pointer(file: &mut [u8], at: usize, width: usize, value: u64) {
    file[at..at + width].copy_from_slice(&value.to_be_bytes()[8 - width..]);
}

#[test]
fn adjacent_structures_leave_exactly_the_two_grayscale_tiles() {
    // A 65 × 2 drawable stores two rows of 64 samples, then two edge samples.
    // Put the first tile flush with the table and the last against the hierarchy.
    for width in [4, 8] {
        let level = 32;
        let data = level + 8 + 3 * width;
        let edge = data + 2 * 64;
        let hierarchy = edge + 2;
        let mut file = vec![0; hierarchy + 12 + 2 * width];
        for start in [level, hierarchy] {
            file[start..start + 4].copy_from_slice(&65u32.to_be_bytes());
            file[start + 4..start + 8].copy_from_slice(&2u32.to_be_bytes());
        }
        file[hierarchy + 8..hierarchy + 12].copy_from_slice(&1u32.to_be_bytes());
        put_pointer(&mut file, hierarchy + 12, width, level as u64);
        put_pointer(&mut file, level + 8, width, data as u64);
        put_pointer(&mut file, level + 8 + width, width, edge as u64);
        file[data..edge].fill(7);
        file[edge..hierarchy].copy_from_slice(&[9, 11]);

        let header = hierarchy..hierarchy + 12 + width;
        let frames = read(&file, header, level, width, 2, &|| true).unwrap();
        let tiles: Vec<_> = frames.ranges().map(|range| &file[range]).collect();
        assert_eq!(tiles, [&[7; 128][..], &[9, 11][..]]);
    }
}
