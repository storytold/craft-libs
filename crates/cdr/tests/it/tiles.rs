//! Fills of repeated tiles: two-color patterns and textures, where their tiles lie, what is left
//! out with a warning, the bitmap limits and hostile records.

use std::sync::Arc;

use craft_cdr::model::{Color, Drawing, Mono, Object, Pixels, Pt, Raster, Shape, Tiles};
use craft_cdr::synth::{self, Bitmap, Tile, V, chunk, color, list};
use craft_cdr::{Limits, Warning, WriteError, read, write, write_cmx};
use proptest::prelude::*;

/// Every layout of the records: before version 13, from it, and from 16 in data streams.
const VERSIONS: [u16; 5] = [600, 700, 1200, 1300, 1700];

/// A drawing of `version` whose fill record 1 is `fill`, with `pictures` and one layer of `objects`.
fn drawing(version: u16, fill: Vec<u8>, pictures: Vec<synth::Node>, objects: Vec<synth::Node>) -> Vec<u8> {
    let v = V(version);
    let body = [
        chunk(b"vrsn", version.to_le_bytes().to_vec()),
        list(b"doc ", vec![list(b"filt", vec![chunk(b"fild", fill)]), list(b"bmpt", pictures)]),
        synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "Art", objects)]),
    ];
    if version >= 1600 { synth::package16(version, &body, true, &[]) } else { synth::riff(version, &body) }
}

/// A curve of fill 1 around the box from the origin to (`w`, `h`), placed by `matrix`.
fn shape(v: V, w: f64, h: f64, matrix: [f64; 6]) -> synth::Node {
    let points = v.points(&[(0.0, 0.0, 0), (w, 0.0, 0x40), (w, h, 0x40), (0.0, h, 0x40), (0.0, 0.0, 0x48)]);
    synth::object(v, 3, &[(20, 1u32.to_le_bytes().to_vec()), (30, points)], Some(matrix))
}

fn shapes(d: &Drawing) -> Vec<&Shape> {
    d.pages.iter().flat_map(|p| &p.layers).flat_map(|l| &l.objects).filter_map(|o| if let Object::Shape(s) = o { Some(&**s) } else { None }).collect()
}

fn tiles(d: &Drawing) -> &Tiles {
    let [s] = shapes(d)[..] else { panic!("{:?}", d.pages) };
    assert!(s.fill.is_none());
    s.tiles.as_ref().unwrap()
}

/// The bottom left and top right corners of the first tile.
fn corners(t: &Tiles) -> [f64; 4] {
    let a = t.matrix.apply(Pt { x: 0.0, y: f64::from(t.raster.height) });
    let b = t.matrix.apply(Pt { x: f64::from(t.raster.width), y: 0.0 });
    [a.x, a.y, b.x, b.y]
}

fn near(a: [f64; 4], b: [f64; 4]) {
    assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01), "{a:?} is not {b:?}");
}

const AT: [f64; 6] = [1.0, 0.0, 0.0, 1.0, 100.0, 50.0];
/// Half an inch by a quarter.
const SIZE: [i32; 2] = [127_000, 63_500];

fn inks() -> [[u8; 12]; 2] {
    [color(2, [0, 100, 0, 0]), color(5, [0, 0, 255, 0])]
}

/// Ten pixels wide and two high; the bits past the width are set in the file.
fn pattern() -> synth::Node {
    synth::bmpf(9, 10, &[vec![0b1010_0000, 0xff], vec![0b0000_1111, 0x3f]])
}

fn texture(v: V) -> synth::Node {
    pixels(v, 9)
}

/// Bitmap `id` of 1 × 2 pixels, which decodes to 6 bytes.
fn pixels(v: V, id: u32) -> synth::Node {
    let stored = Bitmap { model: 1, bpp: 24, width: 1, height: 2, palette: vec![], rows: vec![vec![1, 2, 3], vec![4, 5, 6]] };
    synth::bmp(v, id, &stored, None)
}

#[test]
fn a_two_color_pattern_reads_as_tiles_from_the_bottom_left_corner() {
    for version in VERSIONS {
        let v = V(version);
        let fill = v.tiles(1, Tile { picture: 9, size: SIZE, ..Tile::default() }, Some(inks()));
        let d = read(&drawing(version, fill, vec![pattern()], vec![shape(v, 72.0, 36.0, AT)]), Limits::default()).unwrap();
        assert!(d.warnings.is_empty(), "{version}: {:?}", d.warnings);
        let t = tiles(&d);
        near(corners(t), [100.0, 50.0, 136.0, 68.0]);
        // Rows from the top, the bits past the width cleared.
        assert_eq!((t.raster.width, t.raster.height), (10, 2), "{version}");
        assert_eq!(t.raster.pixels, Pixels::Mono(vec![0b1010_0000, 0xc0, 0b0000_1111, 0]), "{version}");
        // The first color is the one of the 0 bits.
        let mono = Mono { foreground: Some(Color::Cmyk([0.0, 1.0, 0.0, 0.0])), background: Some(Color::Rgb([1.0, 0.0, 0.0])) };
        assert_eq!(t.mono, Some(mono), "{version}");
    }
}

#[test]
fn a_texture_reads_as_tiles_of_its_bitmap() {
    for version in VERSIONS {
        let v = V(version);
        let fill = v.tiles(1, Tile { picture: 9, size: SIZE, ..Tile::default() }, None);
        let d = read(&drawing(version, fill, vec![texture(v)], vec![shape(v, 72.0, 36.0, AT)]), Limits::default()).unwrap();
        assert!(d.warnings.is_empty(), "{version}: {:?}", d.warnings);
        let t = tiles(&d);
        near(corners(t), [100.0, 50.0, 136.0, 68.0]);
        assert_eq!((&t.raster.pixels, &t.mono), (&Pixels::Rgb(vec![3, 2, 1, 6, 5, 4]), &None), "{version}");
    }
}

#[test]
fn a_color_bitmap_reads_as_tiles_of_its_picture() {
    for version in VERSIONS {
        let v = V(version);
        let mut fill = v.tiles(1, Tile { picture: 9, size: SIZE, ..Tile::default() }, None);
        // Laid out as a texture's record (R89), with its own fill type after the id and, from
        // version 13, the tag and length of the record.
        let kind = if version >= 1300 { 12..14 } else { 4..6 };
        assert_eq!(fill[kind.clone()], 11u16.to_le_bytes(), "{version}");
        fill[kind].copy_from_slice(&9u16.to_le_bytes());
        let d = read(&drawing(version, fill, vec![texture(v)], vec![shape(v, 72.0, 36.0, AT)]), Limits::default()).unwrap();
        assert!(d.warnings.is_empty(), "{version}: {:?}", d.warnings);
        let t = tiles(&d);
        near(corners(t), [100.0, 50.0, 136.0, 68.0]);
        assert_eq!((&t.raster.pixels, &t.mono), (&Pixels::Rgb(vec![3, 2, 1, 6, 5, 4]), &None), "{version}");
    }
}

#[test]
fn tiles_keep_their_size_and_stay_upright_on_a_turned_and_scaled_shape() {
    let v = V(1200);
    // 72 by 36 points, turned a quarter and doubled: a box of 72 by 144 from (28, 50).
    let turned = [0.0, 2.0, -2.0, 0.0, 100.0, 50.0];
    let at = |flags| {
        let fill = v.tiles(1, Tile { picture: 9, size: SIZE, flags, ..Tile::default() }, Some(inks()));
        read(&drawing(1200, fill, vec![pattern()], vec![shape(v, 72.0, 36.0, turned)]), Limits::default()).unwrap()
    };
    let d = at(0);
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    near(corners(tiles(&d)), [28.0, 50.0, 64.0, 68.0]);
    // Tiles that change with the shape are named, and read the same.
    let d = at(1);
    assert_eq!(d.warnings, vec![Warning::UnsupportedFills]);
    near(corners(tiles(&d)), [28.0, 50.0, 64.0, 68.0]);
}

#[test]
fn tiles_start_at_the_arc_of_a_corner_rounded_past_half_a_side() {
    let v = V(1200);
    let k = std::f64::consts::FRAC_1_SQRT_2;
    // 100 points a side, the corner at (100, 0) rounded by 75 and turned to point down.
    let rect = [v.coord(100.0), v.coord(100.0), v.coord(75.0), v.coord(0.0), v.coord(0.0), v.coord(0.0)].concat();
    let object = synth::object(v, 1, &[(20, 1u32.to_le_bytes().to_vec()), (30, rect)], Some([k, -k, k, k, 100.0, 50.0]));
    let fill = v.tiles(1, Tile { picture: 9, size: [100, 100], flags: 4, ..Tile::default() }, Some(inks()));
    let d = read(&drawing(1200, fill, vec![pattern()], vec![object]), Limits::default()).unwrap();
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    near(corners(tiles(&d)), [100.0, 50.0 * k - 25.0, 100.0 + 200.0 * k, 50.0 + 100.0 * k]);
}

#[test]
fn a_tile_sized_to_its_object_is_a_length_or_a_percentage() {
    let v = V(700);
    for (size, corner) in [(SIZE, [136.0, 68.0]), ([100, 100], [172.0, 86.0]), ([50, 25], [136.0, 59.0])] {
        let fill = v.tiles(1, Tile { picture: 9, size, flags: 4, ..Tile::default() }, Some(inks()));
        let d = read(&drawing(700, fill, vec![pattern()], vec![shape(v, 72.0, 36.0, AT)]), Limits::default()).unwrap();
        assert!(d.warnings.is_empty(), "{size:?}: {:?}", d.warnings);
        near(corners(tiles(&d)), [100.0, 50.0, corner[0], corner[1]]);
    }
}

#[test]
fn tiles_that_start_elsewhere_or_are_staggered_or_mirrored_read_plain_with_a_warning() {
    let v = V(1300);
    let plain = Tile { picture: 9, size: SIZE, ..Tile::default() };
    for t in [Tile { start: [60, 0], ..plain }, Tile { start: [0, 50], ..plain }, Tile { stagger: 50, ..plain }, Tile { flags: 2, ..plain }] {
        let d = read(&drawing(1300, v.tiles(1, t, Some(inks())), vec![pattern()], vec![shape(v, 72.0, 36.0, AT)]), Limits::default()).unwrap();
        assert_eq!(d.warnings, vec![Warning::UnsupportedFills], "{t:?}");
        near(corners(tiles(&d)), [100.0, 50.0, 136.0, 68.0]);
    }
}

#[test]
fn a_fill_without_a_picture_it_can_show_leaves_the_shape_unfilled() {
    for version in VERSIONS {
        let v = V(version);
        let t = Tile { picture: 9, size: SIZE, ..Tile::default() };
        let unread = |fill: Vec<u8>, pictures: Vec<synth::Node>, limits: Limits| {
            let d = read(&drawing(version, fill, pictures, vec![shape(v, 72.0, 36.0, AT)]), limits).unwrap();
            assert!(shapes(&d)[0].fill.is_none() && shapes(&d)[0].tiles.is_none(), "{version}");
            d.warnings
        };
        let all = Limits::default;
        // A pattern the file does not hold is damage; a texture may be stored without its bitmap.
        assert_eq!(unread(v.tiles(1, t, Some(inks())), vec![texture(v)], all()), vec![Warning::Damaged], "{version}");
        assert_eq!(unread(v.tiles(1, t, None), vec![pattern()], all()), vec![Warning::UnsupportedFills], "{version}");
        // A bitmap of 2 bits a pixel in a color model not read.
        let unknown = Bitmap { model: 8, bpp: 2, width: 1, height: 1, palette: vec![], rows: vec![vec![0]] };
        assert_eq!(unread(v.tiles(1, t, None), vec![synth::bmp(v, 9, &unknown, None)], all()), vec![Warning::UnsupportedFills], "{version}");
        // The pattern's 2 rows of 10 bits take 4 bytes.
        let small = Limits { image_bytes: 3, ..all() };
        assert_eq!(unread(v.tiles(1, t, Some(inks())), vec![pattern()], small), vec![Warning::TooDeep], "{version}");
        // A tile without a size, and records cut short.
        for size in [[0, 63_500], [127_000, -1]] {
            assert_eq!(unread(v.tiles(1, Tile { size, ..t }, None), vec![texture(v)], all()), vec![Warning::Damaged], "{version}");
        }
        for colors in [Some(inks()), None] {
            let mut cut = v.tiles(1, t, colors);
            cut.truncate(cut.len() - 6);
            assert_eq!(unread(cut, vec![pattern(), texture(v)], all()), vec![Warning::Damaged], "{version}");
        }
    }
}

#[test]
fn a_pattern_chunk_of_another_kind_is_not_read_and_a_short_one_is_damage() {
    let v = V(1200);
    let fill = v.tiles(1, Tile { picture: 9, size: SIZE, ..Tile::default() }, Some(inks()));
    let warned = |edit: &dyn Fn(&mut Vec<u8>)| {
        let synth::Node::Chunk(_, mut body) = pattern() else { panic!("a list") };
        edit(&mut body);
        let d = read(&drawing(1200, fill.clone(), vec![chunk(b"bmpf", body)], vec![shape(v, 72.0, 36.0, AT)]), Limits::default()).unwrap();
        assert!(shapes(&d)[0].tiles.is_none());
        d.warnings
    };
    // The header's length, the bits a pixel, the compression and the palette.
    for at in [4, 18, 20, 48] {
        assert_eq!(warned(&|b| b[at] = 7), vec![Warning::UnsupportedFills], "{at}");
    }
    // No columns, a height below 0, and rows that end early.
    assert_eq!(warned(&|b| b[8] = 0), vec![Warning::Damaged]);
    assert_eq!(warned(&|b| b[15] = 0xff), vec![Warning::Damaged]);
    assert_eq!(warned(&|b| b.truncate(b.len() - 1)), vec![Warning::Damaged]);
}

#[test]
fn a_picture_that_fills_two_shapes_is_read_once() {
    let v = V(1300);
    let fill = v.tiles(1, Tile { picture: 9, size: SIZE, ..Tile::default() }, Some(inks()));
    let two = vec![shape(v, 72.0, 36.0, AT), shape(v, 10.0, 10.0, AT)];
    let d = read(&drawing(1300, fill, vec![pattern()], two), Limits { tile_bytes: 4, ..Limits::default() }).unwrap();
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    let [a, b] = shapes(&d)[..] else { panic!("{:?}", d.pages) };
    assert!(Arc::ptr_eq(&a.tiles.as_ref().unwrap().raster, &b.tiles.as_ref().unwrap().raster));
}

/// The bitmaps that the bitmap objects of `d` show.
fn images(d: &Drawing) -> Vec<&Arc<Raster>> {
    d.pages
        .iter()
        .flat_map(|p| &p.layers)
        .flat_map(|l| &l.objects)
        .filter_map(|o| if let Object::Image(i) = o { Some(&i.raster) } else { None })
        .collect()
}

/// An object that shows bitmap `id` of 1 × 2 pixels.
fn picture(v: V, id: u32) -> synth::Node {
    synth::bitmap_object(v, id, (0.0, 2.0), (1.0, 0.0), None)
}

/// The pattern's 4 bytes and the texture's 6 come before the bitmap object's 6, whose limit holds
/// that one bitmap.
#[test]
fn the_pictures_of_fills_take_nothing_from_the_bitmap_objects_after_them() {
    for version in VERSIONS {
        let v = V(version);
        let t = Tile { picture: 9, size: SIZE, ..Tile::default() };
        for (fill, bytes) in [(v.tiles(1, t, Some(inks())), 4), (v.tiles(1, t, None), 6)] {
            let pictures = vec![pattern(), texture(v), pixels(v, 8)];
            let file = drawing(version, fill, pictures, vec![shape(v, 72.0, 36.0, AT), picture(v, 8)]);
            let d = read(&file, Limits { bitmap_bytes: 6, tile_bytes: bytes, ..Limits::default() }).unwrap();
            assert!(d.warnings.is_empty(), "{version}: {:?}", d.warnings);
            assert!(tiles(&d).raster.width > 0 && images(&d).len() == 1, "{version}");
            // Past the bytes of the fills, the shape alone loses its picture.
            let d = read(&file, Limits { bitmap_bytes: 6, tile_bytes: bytes - 1, ..Limits::default() }).unwrap();
            assert_eq!(d.warnings, vec![Warning::TooDeep], "{version}");
            assert!(shapes(&d)[0].tiles.is_none() && images(&d).len() == 1, "{version}");
        }
    }
}

/// The pattern takes 4 bytes and the texture 6. A caller that sets only `bitmap_bytes` limits them.
#[test]
fn the_limit_of_the_bitmap_objects_holds_for_the_pictures_of_fills_too() {
    let v = V(1300);
    let t = Tile { picture: 9, size: SIZE, ..Tile::default() };
    for (fill, bytes) in [(v.tiles(1, t, Some(inks())), 4), (v.tiles(1, t, None), 6)] {
        let file = drawing(1300, fill, vec![pattern(), texture(v)], vec![shape(v, 72.0, 36.0, AT)]);
        for bitmap_bytes in [0, bytes - 1] {
            let d = read(&file, Limits { bitmap_bytes, ..Limits::default() }).unwrap();
            assert!(shapes(&d)[0].tiles.is_none(), "{bitmap_bytes} of {bytes}");
            assert_eq!(d.warnings, vec![Warning::TooDeep], "{bitmap_bytes} of {bytes}");
        }
        let d = read(&file, Limits { bitmap_bytes: bytes, ..Limits::default() }).unwrap();
        assert!(d.warnings.is_empty() && shapes(&d)[0].tiles.is_some(), "{bytes}: {:?}", d.warnings);
    }
}

/// A fill and an object that name one bitmap, in either order: what the limit of the first refuses
/// is read for the second, and what the first has read counts nothing for the second. Another
/// bitmap object comes before both.
#[test]
fn a_bitmap_refused_to_a_fill_is_read_for_an_object_and_the_other_way_around() {
    let v = V(1300);
    let fill = v.tiles(1, Tile { picture: 9, size: SIZE, ..Tile::default() }, None);
    let orders = [vec![picture(v, 8), shape(v, 72.0, 36.0, AT), picture(v, 9)], vec![picture(v, 8), picture(v, 9), shape(v, 72.0, 36.0, AT)]];
    for (n, objects) in orders.into_iter().enumerate() {
        let file = drawing(1300, fill.clone(), vec![pixels(v, 8), texture(v)], objects);
        let d = read(&file, Limits { tile_bytes: 0, ..Limits::default() }).unwrap();
        let fill_first = n == 0;
        // The fill takes the bitmap that the object before it has read.
        assert_eq!((images(&d).len(), shapes(&d)[0].tiles.is_none()), (2, fill_first), "{n}");
        assert_eq!(d.warnings, if fill_first { vec![Warning::TooDeep] } else { vec![] }, "{n}");
        // The first object takes the 6 bytes there are for objects. The fill has 6 of its own.
        let d = read(&file, Limits { bitmap_bytes: 6, ..Limits::default() }).unwrap();
        assert_eq!((images(&d).len(), shapes(&d)[0].tiles.is_some()), (1 + usize::from(fill_first), true), "{n}");
        assert_eq!(d.warnings, if fill_first { vec![] } else { vec![Warning::TooDeep] }, "{n}");
        let shared = images(&d).iter().any(|i| Arc::ptr_eq(i, &shapes(&d)[0].tiles.as_ref().unwrap().raster));
        assert_eq!(shared, fill_first, "{n}");
        // With room for both, one picture serves both.
        let d = read(&file, Limits::default()).unwrap();
        assert!(Arc::ptr_eq(images(&d)[1], &shapes(&d)[0].tiles.as_ref().unwrap().raster), "{n}");
    }
}

#[test]
fn no_picture_is_read_past_the_one_a_fill_names() {
    let v = V(1700);
    let fill = v.tiles(1, Tile { picture: 9, size: SIZE, ..Tile::default() }, Some(inks()));
    // A pattern nothing names, of 32 MiB in a data stream of its own.
    let body = [
        chunk(b"vrsn", 1700u16.to_le_bytes().to_vec()),
        list(b"doc ", vec![list(b"filt", vec![chunk(b"fild", fill)]), list(b"bmpt", vec![pattern()])]),
        list(b"bmpt", vec![chunk(b"bmpf", vec![0; 32 << 20])]),
        synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "Art", vec![shape(v, 72.0, 36.0, AT)])]),
    ];
    let d = read(&synth::package16(1700, &body, true, &[]), Limits { inflated: 4 << 20, ..Limits::default() }).unwrap();
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    near(corners(tiles(&d)), [100.0, 50.0, 136.0, 68.0]);
}

#[test]
fn a_shape_without_an_extent_reads_no_picture_for_its_tiles() {
    let v = V(700);
    let fill = v.tiles(1, Tile { picture: 9, size: [100, 100], flags: 4, ..Tile::default() }, Some(inks()));
    // Flat itself, and flattened by its own matrix.
    let flat = [shape(v, 72.0, 0.0, AT), shape(v, 72.0, 36.0, [1.0, 0.0, 0.0, 0.0, 100.0, 50.0])];
    let linked = flat.clone().map(|s| synth::linked_group(v, 15, Some([2.0, 0.0, 0.0, 2.0, 0.0, 0.0]), None, vec![s]));
    for object in flat.into_iter().chain(linked) {
        let file = drawing(700, fill.clone(), vec![pattern()], vec![object]);
        // No picture fits the limit, so reading one would warn.
        let d = read(&file, Limits { tile_bytes: 0, ..Limits::default() }).unwrap();
        assert!(d.warnings.is_empty() && innermost(&d).tiles.is_none(), "{:?}", d.warnings);
    }
}

/// The shape of the one group on the page.
fn grouped(d: &Drawing) -> &Shape {
    let [Object::Group { objects, .. }] = d.pages[0].layers[0].objects.as_slice() else { panic!("{:?}", d.pages) };
    let [Object::Shape(s)] = objects.as_slice() else { panic!("{objects:?}") };
    s
}

/// The matrix of a linked group moves and doubles the shape in it. Its tiles start at the corner
/// of the box it has then, keep their size unless that is a share of the box, and stay upright.
#[test]
fn tiles_start_at_the_corner_a_linked_groups_matrix_gives_the_shape() {
    let v = V(1200);
    let double = Some([2.0, 0.0, 0.0, 2.0, 100.0, -30.0]);
    let at = |size, flags, bounds| {
        let fill = v.tiles(1, Tile { picture: 9, size, flags, ..Tile::default() }, Some(inks()));
        let linked = synth::linked_group(v, 15, double, bounds, vec![shape(v, 72.0, 36.0, AT)]);
        read(&drawing(1200, fill, vec![pattern()], vec![linked]), Limits::default()).unwrap()
    };
    let changes = vec![Warning::UnsupportedFills];
    for (size, flags, first, warnings) in [
        (SIZE, 0, [300.0, 70.0, 336.0, 88.0], vec![]),
        ([50, 25], 4, [300.0, 70.0, 372.0, 88.0], vec![]),
        // Tiles that change with the shape, which only the group's matrix scales, are named.
        (SIZE, 1, [300.0, 70.0, 336.0, 88.0], changes),
    ] {
        let d = at(size, flags, None);
        assert_eq!(d.warnings, warnings, "{size:?} {flags}");
        let placed = grouped(&d);
        near(corners(placed.tiles.as_ref().unwrap()), first);
        let [a, _, _, d, e, f] = placed.matrix.0;
        near([a, d, e, f], [2.0, 2.0, 300.0, 70.0]);
    }
    // A shape that already lies at the group's box stays there, and so do its tiles.
    let d = at(SIZE, 1, Some([100.0, 86.0, 172.0, 50.0]));
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    near(corners(grouped(&d).tiles.as_ref().unwrap()), [100.0, 50.0, 136.0, 68.0]);
}

/// The shape in the groups on the page, each in the one before it.
fn innermost(d: &Drawing) -> &Shape {
    let mut objects = &d.pages[0].layers[0].objects;
    while let [Object::Group { objects: inner, .. }] = objects.as_slice() {
        objects = inner;
    }
    let [Object::Shape(s)] = objects.as_slice() else { panic!("{objects:?}") };
    s
}

/// Three linked groups move the shape, and its tiles are placed once, after the last. The groups
/// count one, two and three objects toward the limit; the tiles count nothing.
#[test]
fn tiles_take_nothing_from_the_limit_of_nested_linked_groups() {
    let v = V(1200);
    let fill = v.tiles(1, Tile { picture: 9, size: SIZE, ..Tile::default() }, Some(inks()));
    let mut node = shape(v, 72.0, 36.0, AT);
    for _ in 0..3 {
        node = synth::linked_group(v, 15, Some([1.0, 0.0, 0.0, 1.0, 10.0, 0.0]), None, vec![node]);
    }
    let file = drawing(1200, fill, vec![pattern()], vec![node]);
    let d = read(&file, Limits { coordinates: 6, ..Limits::default() }).unwrap();
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    let s = innermost(&d);
    let [sx, _, _, sy, x, y] = s.matrix.0;
    near([sx, sy, x, y], [1.0, 1.0, 130.0, 50.0]);
    near(corners(s.tiles.as_ref().unwrap()), [130.0, 50.0, 166.0, 68.0]);
}

/// Only where the outermost linked group leaves the shape decides over its tiles: not a place on
/// the way there that is past what an f64 holds, nor a scale that a later group takes back.
#[test]
fn tiles_are_judged_where_the_last_linked_group_leaves_the_shape() {
    let v = V(1200);
    let scale = |x: f64| [x, 0.0, 0.0, 1.0, 0.0, 0.0];
    let at_origin = scale(1.0);
    // The shape's own matrix, then the ones of the linked groups around it, from the inside out.
    for (own, groups, flags) in
        [(at_origin, vec![1e308, 1e-308], 0), (scale(1e308), vec![1e-308], 0), (at_origin, vec![2.0, 0.5], 1), (scale(2.0), vec![0.5], 1)]
    {
        let fill = v.tiles(1, Tile { picture: 9, size: SIZE, flags, ..Tile::default() }, Some(inks()));
        let mut node = shape(v, 72.0, 36.0, own);
        for &x in &groups {
            node = synth::linked_group(v, 15, Some(scale(x)), None, vec![node]);
        }
        let d = read(&drawing(1200, fill, vec![pattern()], vec![node]), Limits::default()).unwrap();
        assert!(d.warnings.is_empty(), "{own:?} {groups:?}: {:?}", d.warnings);
        near(corners(innermost(&d).tiles.as_ref().unwrap()), [0.0, 0.0, 36.0, 18.0]);
    }
}

/// So far out that its left and right edges are one f64, a shape has no width to size its tiles by
/// until the linked group around it brings it back.
#[test]
fn a_linked_group_brings_back_the_width_that_tiles_are_a_share_of() {
    let v = V(1200);
    let by = |x: f64| [1.0, 0.0, 0.0, 1.0, x, 0.0];
    let fill = v.tiles(1, Tile { picture: 9, size: [100, 50], flags: 4, ..Tile::default() }, Some(inks()));
    let linked = synth::linked_group(v, 15, Some(by(-1e20)), None, vec![shape(v, 72.0, 36.0, by(1e20))]);
    let d = read(&drawing(1200, fill, vec![pattern()], vec![linked]), Limits::default()).unwrap();
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    near(corners(grouped(&d).tiles.as_ref().unwrap()), [0.0, 0.0, 72.0, 18.0]);
}

#[test]
fn tiles_past_what_a_number_holds_are_left_out_with_a_warning() {
    let v = V(1200);
    let fill = v.tiles(1, Tile { picture: 9, size: SIZE, ..Tile::default() }, Some(inks()));
    let far = [f64::MAX, 0.0, 0.0, 1.0, 0.0, 0.0];
    // By the shape's own matrix, and by the one of a linked group around it.
    let d = read(&drawing(1200, fill.clone(), vec![pattern()], vec![shape(v, 72.0, 36.0, far)]), Limits::default()).unwrap();
    assert_eq!(d.warnings, vec![Warning::UnsupportedFills]);
    assert!(shapes(&d)[0].tiles.is_none());
    let linked = synth::linked_group(v, 15, Some(far), None, vec![shape(v, 72.0, 36.0, AT)]);
    let d = read(&drawing(1200, fill, vec![pattern()], vec![linked]), Limits::default()).unwrap();
    assert_eq!(d.warnings, vec![Warning::UnsupportedFills]);
    assert!(grouped(&d).tiles.is_none());
}

#[test]
fn a_bitmap_object_does_not_take_tiles() {
    let v = V(1300);
    let fill = v.tiles(1, Tile { picture: 9, size: SIZE, ..Tile::default() }, None);
    let object = synth::bitmap_object_with(v, 9, (0.0, 2.0), (1.0, 0.0), None, &[(20, 1u32.to_le_bytes().to_vec())]);
    let d = read(&drawing(1300, fill, vec![texture(v)], vec![object]), Limits::default()).unwrap();
    assert_eq!(d.warnings, vec![Warning::UnsupportedFills]);
    assert!(matches!(&d.pages[0].layers[0].objects[..], [Object::Image(i)] if i.fill.is_none()));
}

#[test]
fn the_writers_do_not_drop_tiles_in_silence() {
    let v = V(1300);
    let fill = v.tiles(1, Tile { picture: 9, size: SIZE, ..Tile::default() }, None);
    let d = read(&drawing(1300, fill, vec![texture(v)], vec![shape(v, 72.0, 36.0, AT)]), Limits::default()).unwrap();
    assert_eq!(write(&d, Limits::default()), Err(WriteError::Unwritable("pattern and texture fills")));
    assert!(write_cmx(&d, Limits::default()).unwrap().left_out);
}

proptest! {
    #[test]
    fn never_panics_on_mutated_tiles(version in prop::sample::select(VERSIONS.to_vec()), two_color: bool, edits in prop::collection::vec((any::<usize>(), any::<u8>()), 1..24)) {
        let v = V(version);
        let fill = v.tiles(1, Tile { picture: 9, size: SIZE, ..Tile::default() }, two_color.then(inks));
        let mut b = drawing(version, fill, vec![pattern(), texture(v)], vec![shape(v, 72.0, 36.0, AT)]);
        let n = b.len();
        for (at, x) in edits {
            b[at % n] = x;
        }
        let _ = read(&b, Limits::default());
    }
}
