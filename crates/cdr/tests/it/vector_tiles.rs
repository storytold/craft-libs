//! Vector pattern fills (R107): the drawing they repeat, the part of it a tile shows, where the
//! tiles lie, what is left out with a warning, the limits and hostile records.

use std::sync::Arc;

use craft_cdr::model::{Color, Drawing, Geometry, LeftOut, Matrix, Object, Pt, Shape, VectorTiles};
use craft_cdr::synth::{self, Bitmap, Node, Tile, V, chunk, list};
use craft_cdr::synth_cmx as cmx;
use craft_cdr::{Limits, Warning, WriteError, read, read_with_blends, write, write_cmx};
use proptest::prelude::*;

/// Every layout of the records: before version 13, from it, and from 16 in data streams.
const VERSIONS: [u16; 5] = [600, 700, 1200, 1300, 1700];
const AT: [f64; 6] = [1.0, 0.0, 0.0, 1.0, 100.0, 50.0];
/// Half an inch by a quarter: 36 × 18 points.
const TILE: Tile = Tile { picture: 9, size: [127_000, 63_500], start: [0, 0], stagger: 0, flags: 0 };
/// An inch around the center of the pattern's page: left, top, right and bottom.
const PART: [i32; 4] = [-127_000, 127_000, 127_000, -127_000];

/// A drawing of `version` whose fill record 1 is `fill`, with `patterns` and one layer of `objects`.
fn drawing(version: u16, fill: Vec<u8>, patterns: Vec<Node>, objects: Vec<Node>) -> Vec<u8> {
    drawing_of(version, vec![fill], patterns, objects)
}

/// [`drawing`] with several fill records.
fn drawing_of(version: u16, fills: Vec<Vec<u8>>, patterns: Vec<Node>, objects: Vec<Node>) -> Vec<u8> {
    let v = V(version);
    let fills = fills.into_iter().map(|fill| chunk(b"fild", fill)).collect();
    let body = [
        chunk(b"vrsn", version.to_le_bytes().to_vec()),
        list(b"doc ", vec![list(b"filt", fills), list(b"vect", patterns)]),
        synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "Art", objects)]),
    ];
    if version >= 1600 { synth::package16(version, &body, true, &[]) } else { synth::riff(version, &body) }
}

/// A `.cmx` file whose page starts with `begin` and holds `objects`, with coordinates of `size`
/// (`b'4'` for 32 bits).
fn file(size: u8, begin: Vec<u8>, objects: &[Vec<u8>]) -> Vec<u8> {
    let mut instructions = vec![begin, cmx::begin_layer("Art", None)];
    instructions.extend_from_slice(objects);
    instructions.extend([cmx::end_layer(), cmx::end_page()]);
    let mut children = vec![cmx::cont(size, 1e-7), cmx::page(&instructions)];
    children.extend(cmx::tables());
    cmx::riff(&children)
}

/// A red square of half an inch, up and right from the center of a page of ten.
fn square() -> Vec<u8> {
    file(b'4', cmx::begin_page(Some((2_540_000, 2_540_000))), &[cmx::square(&cmx::attrs(Some(1), None, false), 0, 0, 127_000)])
}

/// A curve of fill 1 around the box from the origin to (`w`, `h`), placed by `matrix`.
fn shape(v: V, w: f64, h: f64, matrix: [f64; 6]) -> Node {
    let points = v.points(&[(0.0, 0.0, 0), (w, 0.0, 0x40), (w, h, 0x40), (0.0, h, 0x40), (0.0, 0.0, 0x48)]);
    synth::object(v, 3, &[(20, 1u32.to_le_bytes().to_vec()), (30, points)], Some(matrix))
}

/// `object` with a matrix of its fill in the list that holds its `loda`.
fn with_fill_matrix(mut object: Node, matrix: [f64; 6]) -> Node {
    let Node::List(_, kids) = &mut object else { panic!("not an object list") };
    let Some(Node::List(_, own)) = kids.last_mut() else { panic!("no list with the loda") };
    own.push(chunk(b"ftil", matrix.map(f64::to_le_bytes).concat()));
    object
}

/// The one shape on the page, also when it lies in a group.
fn only(d: &Drawing) -> &Shape {
    let mut objects = &d.pages[0].layers[0].objects;
    while let [Object::Group { objects: inner, .. }] = objects.as_slice() {
        objects = inner;
    }
    let [Object::Shape(s)] = objects.as_slice() else { panic!("{objects:?}") };
    s
}

fn tiles(d: &Drawing) -> &VectorTiles {
    let s = only(d);
    assert!(s.fill.is_none() && s.tiles.is_none());
    s.vector_tiles.as_ref().unwrap()
}

/// The bottom left and top right corners of the first tile.
fn corners(t: &VectorTiles) -> [f64; 4] {
    let [x0, y0, x1, y1] = t.part;
    let (a, b) = (t.matrix.apply(Pt { x: x0, y: y0 }), t.matrix.apply(Pt { x: x1, y: y1 }));
    [a.x, a.y, b.x, b.y]
}

/// The point the first object's path starts at, in the drawing's own space.
fn start(t: &VectorTiles) -> Pt {
    let Some(Object::Shape(s)) = t.objects.first() else { panic!("{:?}", t.objects) };
    let Geometry::Path(p) = &s.geometry else { panic!("{:?}", s.geometry) };
    p.subpaths[0].start
}

fn near<const N: usize>(a: [f64; N], b: [f64; N]) {
    assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01), "{a:?} is not {b:?}");
}

/// The drawing of one shape that `fill` fills, with `patterns`.
fn filled(version: u16, fill: Vec<u8>, patterns: Vec<Node>) -> Drawing {
    read(&drawing(version, fill, patterns, vec![shape(V(version), 72.0, 36.0, AT)]), Limits::default()).unwrap()
}

#[test]
fn a_vector_pattern_reads_as_tiles_of_its_drawing_from_the_bottom_left_corner() {
    for version in VERSIONS {
        // The second layout, with the part and the id 2 bytes later, is one of versions from 13.
        for late in [false, true].into_iter().take(if version < 1300 { 1 } else { 2 }) {
            let d = filled(version, V(version).vector_pattern(1, TILE, PART, late), vec![synth::vpat(8, b""), synth::vpat(9, &square())]);
            assert!(d.warnings.is_empty(), "{version} {late}: {:?}", d.warnings);
            let t = tiles(&d);
            near(t.part, [-36.0, -36.0, 36.0, 36.0]);
            near(corners(t), [100.0, 50.0, 136.0, 68.0]);
            let [Object::Shape(s)] = t.objects.as_slice() else { panic!("{:?}", t.objects) };
            assert_eq!(s.fill, Some(Color::Rgb([1.0, 0.0, 0.0])), "{version} {late}");
            // The square's corner lies at the center of the part, and so of the tile.
            let Pt { x, y } = t.matrix.apply(start(t));
            near([x, y], [118.0, 59.0]);
        }
    }
}

/// In a record of the later layout, the bytes where the other one has its id are the end of the
/// part and the start of the id.
#[test]
fn the_later_layout_does_not_take_the_drawing_two_fields_would_name() {
    let begin = cmx::begin_page(Some((2_540_000, 2_540_000)));
    let other = file(b'4', begin, &[cmx::square(&cmx::attrs(Some(3), None, false), 0, 0, 127_000)]);
    let [_, _, b, c] = PART[3].to_le_bytes();
    let [d, e, _, _] = TILE.picture.to_le_bytes();
    let patterns = vec![synth::vpat(u32::from_le_bytes([b, c, d, e]), &other), synth::vpat(9, &square())];
    let d = filled(1300, V(1300).vector_pattern(1, TILE, PART, true), patterns);
    let [Object::Shape(s)] = tiles(&d).objects.as_slice() else { panic!("{:?}", tiles(&d).objects) };
    assert_eq!(s.fill, Some(Color::Rgb([1.0, 0.0, 0.0])));
}

/// The later layout has 8 zero bytes after the tile's size. With flags among them, a record of the
/// first layout with a part of no size and bytes after it keeps its own id, also when the end of
/// the id and those bytes name another drawing.
#[test]
fn a_record_with_flags_after_the_size_keeps_the_id_of_the_first_layout() {
    let begin = cmx::begin_page(Some((2_540_000, 2_540_000)));
    let other = file(b'4', begin, &[cmx::square(&cmx::attrs(Some(3), None, false), 0, 0, 127_000)]);
    let mut fill = V(1300).vector_pattern(1, Tile { size: [50, 100], flags: 4, ..TILE }, PART, false);
    // The id, the head of the outer record, the type and the head of the record tagged 1600.
    let first = 4 + 8 + 2 + 8;
    fill[first..first + 16].fill(0);
    fill.extend([7, 0]);
    // The outer record's length takes in the two bytes.
    fill[8] += 2;
    let [_, _, a, b] = TILE.picture.to_le_bytes();
    let patterns = vec![synth::vpat(u32::from_le_bytes([a, b, 7, 0]), &other), synth::vpat(9, &square())];
    let d = filled(1300, fill, patterns);
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    let t = tiles(&d);
    near(t.part, [-36.0, -36.0, 36.0, 36.0]);
    let [Object::Shape(s)] = t.objects.as_slice() else { panic!("{:?}", t.objects) };
    assert_eq!(s.fill, Some(Color::Rgb([1.0, 0.0, 0.0])));
}

/// The first page of this pattern is one that only the recovery after stray bytes reads. At a limit
/// that leaves it out, the tiles do not show the short page after it.
#[test]
fn a_first_page_left_out_at_a_limit_does_not_give_its_place_to_the_next() {
    let page = |fill: u16, objects: usize| {
        let mut instructions = vec![cmx::begin_page(Some((2_540_000, 2_540_000))), cmx::begin_layer("Art", None)];
        instructions.extend(vec![cmx::square(&cmx::attrs(Some(fill), None, false), 0, 0, 127_000); objects]);
        instructions.extend([cmx::end_layer(), cmx::end_page()]);
        cmx::page(&instructions)
    };
    // Letters spelling `page` whose length runs past the file, then the two pages.
    let mut pages = b"page".to_vec();
    pages.extend(0xFFFF_FF00u32.to_le_bytes());
    pages.extend(page(1, 25));
    pages.extend(page(3, 1));
    let mut children = vec![cmx::cont(b'4', 1e-7), pages];
    children.extend(cmx::tables());
    let v = V(700);
    let patterns = vec![synth::vpat(9, &cmx::riff(&children)), synth::vpat(10, &square())];
    // The second shape shows a short pattern of its own.
    let fills = vec![v.vector_pattern(1, TILE, PART, false), v.vector_pattern(2, Tile { picture: 10, ..TILE }, PART, false)];
    let points = v.points(&[(0.0, 0.0, 0), (10.0, 0.0, 0x40), (10.0, 10.0, 0x40), (0.0, 0.0, 0x48)]);
    let second = synth::object(v, 3, &[(20, 2u32.to_le_bytes().to_vec()), (30, points)], Some(AT));
    let bytes = drawing_of(700, fills, patterns, vec![shape(v, 72.0, 36.0, AT), second]);
    let shown = |d: &Drawing| -> Vec<Option<(usize, Option<Color>)>> {
        let tiles = |o: &Object| {
            let Object::Shape(s) = o else { panic!("{o:?}") };
            let t = s.vector_tiles.as_ref()?;
            let Some(Object::Shape(s)) = t.objects.first() else { panic!("{:?}", t.objects) };
            Some((t.objects.len(), s.fill.clone()))
        };
        d.pages[0].layers[0].objects.iter().map(tiles).collect()
    };
    let red = Some(Color::Rgb([1.0, 0.0, 0.0]));
    let whole = Some((25, red.clone()));
    assert_eq!(shown(&read(&bytes, Limits::default()).unwrap()), [whole.clone(), Some((1, red))]);
    let mut left_out = 0;
    for chunks in 1..250 {
        let Ok(d) = read(&bytes, Limits { chunks, ..Limits::default() }) else { continue };
        let shown = shown(&d);
        assert!(shown[0].is_none() || shown[0] == whole, "{chunks}: {shown:?}");
        // A limit left it out, also where that stopped the search for the page: it is not damage.
        // The letters before the page are, and the limit can leave out the second pattern alone.
        let expected: &[Warning] = match (&shown[0], &shown[1]) {
            (None, _) => &[Warning::TooDeep],
            (Some(_), Some(_)) => &[Warning::Damaged],
            (Some(_), None) => &[Warning::Damaged, Warning::TooDeep],
        };
        assert_eq!(d.warnings, expected, "{chunks}");
        // The pattern stopped at the limit has taken what was left, so the second one is not read.
        if shown[0].is_none() && d.warnings == [Warning::TooDeep] {
            assert_eq!(shown[1], None, "{chunks}");
            left_out += 1;
        }
    }
    assert!(left_out > 0);
}

/// The instructions of a page with `objects` squares of `fill`.
fn squares(fill: u16, objects: usize) -> Vec<Vec<u8>> {
    let mut instructions = vec![cmx::begin_page(Some((2_540_000, 2_540_000))), cmx::begin_layer("Art", None)];
    instructions.extend(vec![cmx::square(&cmx::attrs(Some(fill), None, false), 0, 0, 127_000); objects]);
    instructions.extend([cmx::end_layer(), cmx::end_page()]);
    instructions
}

/// Letters spelling `page` in a chunk that is passed over, whose length takes in the color table
/// after that chunk, are not a page the reader resumes at. So the limits do not tell how many
/// chunks the page after them needs, however long the page they would be is.
#[test]
fn a_page_a_recovery_would_not_take_does_not_leave_out_the_first_page_at_a_limit() {
    let v = V(700);
    let fewest = |objects: usize| {
        let mut tables = cmx::tables();
        let colors = tables.remove(0);
        assert_eq!(colors.get(..4), Some(b"rclr".as_slice()));
        let mut body = squares(1, objects).concat();
        body.resize(body.len().next_multiple_of(2), 0);
        let length = u32::try_from(body.len() + colors.len()).unwrap();
        let letters = [b"page".as_slice(), &length.to_le_bytes(), &body].concat();
        let mut children = vec![cmx::cont(b'4', 1e-7), [&[0u8, 0][..], &cmx::chunk(b"junk", &letters), &colors].concat()];
        children.extend(tables);
        children.push(cmx::page(&squares(3, 1)));
        let bytes = drawing(700, v.vector_pattern(1, TILE, PART, false), vec![synth::vpat(9, &cmx::riff(&children))], vec![shape(v, 72.0, 36.0, AT)]);
        let shows = |chunks: usize| {
            let d = read(&bytes, Limits { chunks, ..Limits::default() });
            d.is_ok_and(|d| only(&d).vector_tiles.as_ref().is_some_and(|t| t.objects.len() == 1))
        };
        (1..500).find(|&chunks| shows(chunks)).unwrap()
    };
    assert_eq!(fewest(1), fewest(100));
}

/// A page past the depth limit is not read, also when the search for it stops at the chunk limit:
/// what is left goes to the next pattern, however many objects that page holds.
#[test]
fn a_page_past_the_depth_limit_takes_no_chunks_from_the_next_pattern() {
    const LISTS: usize = 20;
    let v = V(700);
    let fewest = |objects: usize| {
        let stray = [&[0u8, 0][..], &cmx::chunk(b"junk", &cmx::page(&squares(1, objects)))].concat();
        let mut children = vec![cmx::cont(b'4', 1e-7), (0..LISTS).fold(stray, |inner, _| cmx::list(b"pgs ", &[inner]))];
        children.extend(cmx::tables());
        let patterns = vec![synth::vpat(9, &cmx::riff(&children)), synth::vpat(10, &square())];
        let fills = vec![v.vector_pattern(1, TILE, PART, false), v.vector_pattern(2, Tile { picture: 10, ..TILE }, PART, false)];
        let points = v.points(&[(0.0, 0.0, 0), (10.0, 0.0, 0x40), (10.0, 10.0, 0x40), (0.0, 0.0, 0x48)]);
        let second = synth::object(v, 3, &[(20, 2u32.to_le_bytes().to_vec()), (30, points)], Some(AT));
        let bytes = drawing_of(700, fills, patterns, vec![shape(v, 72.0, 36.0, AT), second]);
        let shows = |chunks: usize| {
            let Ok(d) = read(&bytes, Limits { depth: LISTS - 1, chunks, ..Limits::default() }) else { return false };
            let [Object::Shape(first), Object::Shape(second)] = d.pages[0].layers[0].objects.as_slice() else { panic!("{:?}", d.pages) };
            assert!(first.vector_tiles.is_none(), "{chunks}");
            second.vector_tiles.is_some()
        };
        (1..500).find(|&chunks| shows(chunks)).unwrap()
    };
    assert_eq!(fewest(1), fewest(100));
}

/// The first page of this pattern lies in lists nested deeper than anything else in the file. At a
/// depth limit that leaves it out, the tiles do not show the page after it. A list as deep that
/// holds no page does not take the pattern away.
#[test]
fn a_first_page_past_the_depth_limit_does_not_give_its_place_to_the_next() {
    const LISTS: usize = 40;
    let page = |fill: u16| {
        let square = cmx::square(&cmx::attrs(Some(fill), None, false), 0, 0, 127_000);
        let begin = cmx::begin_page(Some((2_540_000, 2_540_000)));
        cmx::page(&[begin, cmx::begin_layer("Art", None), square, cmx::end_layer(), cmx::end_page()])
    };
    let nested = |inner: Vec<u8>| (0..LISTS).fold(inner, |inner, _| cmx::list(b"pgs ", &[inner]));
    let v = V(700);
    let cont = cmx::cont(b'4', 1e-7);
    let read_parts = |header: &[Vec<u8>], pages: &[Vec<u8>], limits: Limits| {
        let mut children = [header, pages].concat();
        children.extend(cmx::tables());
        let patterns = vec![synth::vpat(9, &cmx::riff(&children))];
        let bytes = drawing(700, v.vector_pattern(1, TILE, PART, false), patterns, vec![shape(v, 72.0, 36.0, AT)]);
        read(&bytes, limits).ok().map(|d| {
            let color = only(&d).vector_tiles.as_ref().map(|t| {
                let [Object::Shape(s)] = t.objects.as_slice() else { panic!("{:?}", t.objects) };
                s.fill.clone()
            });
            (color, d.warnings)
        })
    };
    let read_with = |pages: &[Vec<u8>], limits: Limits| read_parts(std::slice::from_ref(&cont), pages, limits);
    let read_at = |pages: &[Vec<u8>], depth: usize| read_with(pages, Limits { depth, ..Limits::default() }).unwrap();
    let red = Some(Some(Color::Rgb([1.0, 0.0, 0.0])));
    // The limit counts the lists of the pattern's own file.
    let two = [nested(page(1)), page(3)];
    assert_eq!(read_at(&two, LISTS), (red.clone(), vec![]));
    assert_eq!(read_at(&two, LISTS - 1), (None, vec![Warning::TooDeep]));
    // Also when no other page follows.
    assert_eq!(read_at(&two[..1], LISTS - 1), (None, vec![Warning::TooDeep]));
    // A first page that only the recovery after stray bytes reads, inside a chunk passed over.
    let stray = [&[0u8, 0][..], &cmx::chunk(b"junk", &page(1))].concat();
    let two = [nested(stray.clone()), page(3)];
    assert_eq!(read_at(&two, LISTS), (red.clone(), vec![Warning::Damaged]));
    assert_eq!(read_at(&two, LISTS - 1), (None, vec![Warning::TooDeep]));
    // Once such a page is found, the lists after it take the same of the limits whatever they hold.
    let fewest = |chunks_in_list: usize| {
        let pages = [stray.clone(), nested(cmx::chunk(b"DISP", &[0; 4]).repeat(chunks_in_list))];
        let shows = |chunks: usize| {
            let read = read_with(&pages, Limits { depth: LISTS - 1, chunks, ..Limits::default() });
            read.is_some_and(|(color, _)| color == red)
        };
        (1..500).find(|&chunks| shows(chunks)).unwrap()
    };
    assert_eq!(fewest(1), fewest(100));
    // The first page is within the limit; a list without a page, or one after it, is not. The
    // letters `page` inside another chunk are no page.
    let other = nested(cmx::chunk(b"DISP", b"\0\0\0\0page\0\0\0\0"));
    assert_eq!(read_at(&[other, page(1)], LISTS - 1), (red.clone(), vec![Warning::TooDeep]));
    assert_eq!(read_at(&[page(1), nested(page(3))], LISTS - 1), (red.clone(), vec![Warning::TooDeep]));
    // A header past the limit stops the pattern at the limit too, whether or not its page lies as
    // deep. A file without a header is damaged, also when a list without one is past the limit.
    let headed = |header: &[Vec<u8>], page: Vec<u8>, depth: usize| read_parts(header, &[page], Limits { depth, ..Limits::default() }).unwrap();
    let deep = [nested(cont.clone())];
    for page in [nested(page(1)), page(1)] {
        assert_eq!(headed(&deep, page.clone(), LISTS), (red.clone(), vec![]));
        assert_eq!(headed(&deep, page, LISTS - 1), (None, vec![Warning::TooDeep]));
    }
    assert_eq!(headed(&[], page(1), LISTS), (None, vec![Warning::Damaged]));
    let other = nested(cmx::chunk(b"DISP", b"\0\0\0\0cont\0\0\0\0"));
    assert_eq!(headed(&[other], page(1), LISTS - 1), (None, vec![Warning::Damaged]));
}

/// Only the first page of a pattern's drawing is shown: the objects of the ones after it do not
/// count toward the limits.
#[test]
fn later_pages_of_a_patterns_drawing_are_not_read() {
    let red = cmx::square(&cmx::attrs(Some(1), None, false), 0, 0, 127_000);
    let page = |objects: usize| {
        let mut instructions = vec![cmx::begin_page(Some((2_540_000, 2_540_000))), cmx::begin_layer("Art", None)];
        instructions.extend(vec![red.clone(); objects]);
        instructions.extend([cmx::end_layer(), cmx::end_page()]);
        cmx::page(&instructions)
    };
    let mut children = vec![cmx::cont(b'4', 1e-7), page(1), page(50)];
    children.extend(cmx::tables());
    let v = V(700);
    let two = vec![shape(v, 72.0, 36.0, AT), shape(v, 10.0, 10.0, AT)];
    let bytes = drawing(700, v.vector_pattern(1, TILE, PART, false), vec![synth::vpat(9, &cmx::riff(&children))], two);
    let d = read(&bytes, Limits { objects: 3, ..Limits::default() }).unwrap();
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    let objects = &d.pages[0].layers[0].objects;
    assert_eq!(objects.len(), 2);
    assert!(objects.iter().all(|o| matches!(o, Object::Shape(s) if s.vector_tiles.as_ref().is_some_and(|t| t.objects.len() == 1))));
}

#[test]
fn the_corners_of_the_part_may_come_in_either_order() {
    let [left, top, right, bottom] = PART;
    let d = filled(1200, V(1200).vector_pattern(1, TILE, [right, bottom, left, top], false), vec![synth::vpat(9, &square())]);
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    near(tiles(&d).part, [-36.0, -36.0, 36.0, 36.0]);
}

/// A page without a size of its own is centered on its bounds when a `.cmx` file is read alone. The
/// part a tile shows counts in the coordinates of the file, so the drawing keeps them.
#[test]
fn a_pattern_on_a_page_sized_to_its_bounds_keeps_the_files_coordinates() {
    let bounds = [0, 127_000, 127_000, 0];
    let [left, top, right, bottom] = bounds;
    let pattern = file(b'4', cmx::begin_page_in_bounds(left, top, right, bottom), &[cmx::square(&cmx::attrs(Some(1), None, false), 0, 0, 127_000)]);
    let d = filled(700, V(700).vector_pattern(1, TILE, bounds, false), vec![synth::vpat(9, &pattern)]);
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    let t = tiles(&d);
    let Pt { x, y } = start(t);
    near([x, y], [0.0, 0.0]);
    near(t.matrix.0, [1.0, 0.0, 0.0, 0.5, 100.0, 50.0]);
}

#[test]
fn a_tile_may_be_a_share_of_the_shape() {
    let t = Tile { size: [50, 100], flags: 4, ..TILE };
    let d = filled(700, V(700).vector_pattern(1, t, PART, false), vec![synth::vpat(9, &square())]);
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    near(corners(tiles(&d)), [100.0, 50.0, 136.0, 86.0]);
}

/// The matrix of a linked group moves and doubles the shape in it, and its tiles start at the
/// corner of the box it has then, in their own size.
#[test]
fn tiles_start_at_the_corner_a_linked_groups_matrix_gives_the_shape() {
    let v = V(1200);
    let linked = |matrix| synth::linked_group(v, 15, Some(matrix), None, vec![shape(v, 72.0, 36.0, AT)]);
    let fill = v.vector_pattern(1, TILE, PART, false);
    let object = linked([2.0, 0.0, 0.0, 2.0, 100.0, -30.0]);
    let d = read(&drawing(1200, fill.clone(), vec![synth::vpat(9, &square())], vec![object]), Limits::default()).unwrap();
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    near(corners(tiles(&d)), [300.0, 70.0, 336.0, 88.0]);
    // Past what an f64 holds, the tiles have no place.
    let object = linked([f64::MAX, 0.0, 0.0, 1.0, 0.0, 0.0]);
    let d = read(&drawing(1200, fill, vec![synth::vpat(9, &square())], vec![object]), Limits::default()).unwrap();
    assert_eq!(d.warnings, vec![Warning::UnsupportedFills]);
    assert!(only(&d).vector_tiles.is_none());
}

#[test]
fn tiles_that_start_elsewhere_are_staggered_or_have_a_matrix_read_plain_with_a_warning() {
    let v = V(700);
    let plain = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    for (t, matrix, warnings) in [
        (TILE, plain, vec![]),
        (TILE, [0.5, 0.0, 0.0, 0.0, 0.5, 0.0], vec![Warning::UnsupportedFills]),
        (TILE, [1.0, 0.0, 0.0, 0.0, 1.0, -200_000.0], vec![Warning::UnsupportedFills]),
        (Tile { start: [50, 0], ..TILE }, plain, vec![Warning::UnsupportedFills]),
        (Tile { stagger: 50, ..TILE }, plain, vec![Warning::UnsupportedFills]),
    ] {
        let object = with_fill_matrix(shape(v, 72.0, 36.0, AT), matrix);
        let bytes = drawing(700, v.vector_pattern(1, t, PART, false), vec![synth::vpat(9, &square())], vec![object]);
        let d = read(&bytes, Limits::default()).unwrap();
        assert_eq!(d.warnings, warnings, "{t:?} {matrix:?}");
        near(corners(tiles(&d)), [100.0, 50.0, 136.0, 68.0]);
    }
}

#[test]
fn a_pattern_that_cannot_be_read_leaves_the_shape_unfilled_with_a_warning() {
    let begin = || cmx::begin_page(Some((2_540_000, 2_540_000)));
    let nothing = file(b'4', begin(), &[]);
    let narrow = file(b'2', begin(), &[]);
    let pageless = cmx::riff(&[cmx::cont(b'4', 1e-7)]);
    for version in VERSIONS {
        let v = V(version);
        let fill = || v.vector_pattern(1, TILE, PART, false);
        for (what, fill, patterns, warnings) in [
            ("no such chunk", fill(), vec![synth::vpat(8, &square())], vec![Warning::UnsupportedFills]),
            ("16-bit coordinates", fill(), vec![synth::vpat(9, &narrow)], vec![Warning::UnsupportedFills]),
            ("no drawing", fill(), vec![synth::vpat(9, b"")], vec![Warning::Damaged]),
            ("no page", fill(), vec![synth::vpat(9, &pageless)], vec![Warning::Damaged]),
            ("no part", v.vector_pattern(1, TILE, [0; 4], false), vec![synth::vpat(9, &square())], vec![Warning::UnsupportedFills]),
            ("no size", v.vector_pattern(1, Tile { size: [0, 5], ..TILE }, PART, false), vec![synth::vpat(9, &square())], vec![Warning::Damaged]),
            // An empty drawing paints nothing, and nothing is lost.
            ("an empty drawing", fill(), vec![synth::vpat(9, &nothing)], vec![]),
        ] {
            let d = filled(version, fill, patterns);
            assert_eq!(d.warnings, warnings, "{version}: {what}");
            let s = only(&d);
            assert!(s.fill.is_none() && s.tiles.is_none() && s.vector_tiles.is_none(), "{version}: {what}");
        }
        // A record cut anywhere after its fill type is damage.
        for cut in [1, 20, 30] {
            let mut short = fill();
            short.truncate(short.len() - cut);
            assert_eq!(filled(version, short, vec![synth::vpat(9, &square())]).warnings, vec![Warning::Damaged], "{version}: {cut}");
        }
    }
}

/// The bytes after a record that is too short for its id are not that id.
#[test]
fn an_id_past_the_length_of_the_record_is_damage() {
    for late in [false, true] {
        let mut fill = V(1300).vector_pattern(1, TILE, PART, late);
        // The id, the head of the outer record, the type, the record tagged 1600 and the inner tag.
        let length = 4 + 8 + 2 + 24 + 4;
        assert_eq!(fill[length], 36);
        fill[length] = 32;
        assert_eq!(filled(1300, fill, vec![synth::vpat(9, &square())]).warnings, vec![Warning::Damaged], "{late}");
    }
}

/// A pattern that is not shown takes nothing from the limits.
#[test]
fn a_pattern_without_a_part_to_show_leaves_the_limits_to_the_drawing() {
    let v = V(700);
    let two = vec![shape(v, 72.0, 36.0, AT), shape(v, 10.0, 10.0, AT)];
    let bytes = drawing(700, v.vector_pattern(1, TILE, [0; 4], false), vec![synth::vpat(9, &square())], two);
    let d = read(&bytes, Limits { objects: 2, ..Limits::default() }).unwrap();
    assert_eq!(d.warnings, vec![Warning::UnsupportedFills]);
    assert_eq!(d.pages[0].layers[0].objects.len(), 2);
}

#[test]
fn what_a_patterns_drawing_loses_is_named() {
    let pattern = file(
        b'4',
        cmx::begin_page(Some((2_540_000, 2_540_000))),
        &[cmx::square(&cmx::attrs_fill_type(2), 0, 0, 127_000), cmx::square(&cmx::attrs(Some(1), None, false), 0, 0, 127_000)],
    );
    let d = filled(700, V(700).vector_pattern(1, TILE, PART, false), vec![synth::vpat(9, &pattern)]);
    assert_eq!(d.warnings, vec![Warning::UnsupportedFills]);
    // Front to back: the square drawn last comes first.
    let fills: Vec<_> = tiles(&d).objects.iter().map(|o| if let Object::Shape(s) = o { s.fill.clone() } else { None }).collect();
    assert_eq!(fills, vec![Some(Color::Rgb([1.0, 0.0, 0.0])), None]);
}

/// A pattern's drawing that holds a text object, an image and an ellipse, which are not read, and
/// the red square when `shown`.
fn lossy(shown: bool) -> Vec<u8> {
    let unread = |code: i16| cmx::instr(code, &cmx::fields(&[cmx::field(1, &[0; 8])]));
    let mut objects = vec![unread(20), unread(69), unread(66)];
    objects.extend(shown.then(|| cmx::square(&cmx::attrs(Some(1), None, false), 0, 0, 127_000)));
    file(b'4', cmx::begin_page(Some((2_540_000, 2_540_000))), &objects)
}

/// What [`lossy`] loses.
const LOST: LeftOut = LeftOut { text: 1, bitmaps: 1, linked_groups: 0, other: 1, emptied_clips: 0 };

#[test]
fn objects_left_out_of_a_patterns_drawing_count_once() {
    let v = V(700);
    for shown in [true, false] {
        let two = vec![shape(v, 72.0, 36.0, AT), shape(v, 10.0, 10.0, AT)];
        let bytes = drawing(700, v.vector_pattern(1, TILE, PART, false), vec![synth::vpat(9, &lossy(shown))], two);
        let d = read(&bytes, Limits::default()).unwrap();
        assert_eq!(d.warnings, vec![Warning::UnsupportedObjects], "{shown}");
        assert_eq!(d.left_out, LOST, "{shown}");
        let tiled = |o: &&Object| matches!(o, Object::Shape(s) if s.vector_tiles.is_some());
        assert_eq!(d.pages[0].layers[0].objects.iter().filter(tiled).count(), if shown { 2 } else { 0 });
    }
}

/// A linked group can place a shape so far out that its tiles are left out. The losses of the
/// pattern count when another shape keeps the tiles, whichever comes first, and not without one.
#[test]
fn losses_of_a_pattern_count_only_when_a_linked_groups_place_keeps_its_tiles() {
    let v = V(1200);
    let linked = |x: f64| synth::linked_group(v, 15, Some([x, 0.0, 0.0, 1.0, 0.0, 0.0]), None, vec![shape(v, 72.0, 36.0, AT)]);
    let read = |patterns: &[u8], objects: Vec<Node>| {
        read(&drawing(1200, v.vector_pattern(1, TILE, PART, false), vec![synth::vpat(9, patterns)], objects), Limits::default()).unwrap()
    };
    let (far, near) = (linked(f64::MAX), linked(1.0));
    let d = read(&lossy(true), vec![far.clone()]);
    assert!(!any_tiled(&d.pages[0].layers[0].objects));
    assert_eq!(d.left_out, LeftOut::default());
    for objects in [vec![near.clone()], vec![near.clone(), near.clone()], vec![far.clone(), near.clone()], vec![near.clone(), far.clone()]] {
        let d = read(&lossy(true), objects);
        assert!(any_tiled(&d.pages[0].layers[0].objects));
        assert_eq!(d.left_out, LOST);
    }
    assert_eq!(read(&lossy(true), vec![far.clone(), shape(v, 72.0, 36.0, AT)]).left_out, LOST);
    // A drawing of which nothing is left gives no tiles to place.
    assert_eq!(read(&lossy(false), vec![far]).left_out, LOST);
}

/// Whether a shape among `objects`, in groups and clips too, shows vector tiles.
fn any_tiled(objects: &[Object]) -> bool {
    objects.iter().any(|o| match o {
        Object::Shape(s) => s.vector_tiles.is_some(),
        Object::Group { objects, .. } => any_tiled(objects),
        Object::Clip { container, objects } => container.vector_tiles.is_some() || any_tiled(objects),
        _ => false,
    })
}

/// A pattern's drawing left out whole at the chunk limit counts none of its objects by kind, as
/// other content left out at a limit, wherever in the drawing the limit is met.
#[test]
fn a_patterns_drawing_left_out_at_the_chunk_limit_counts_none_of_its_objects() {
    let v = V(700);
    let bytes = drawing(700, v.vector_pattern(1, TILE, PART, false), vec![synth::vpat(9, &lossy(true))], vec![shape(v, 72.0, 36.0, AT)]);
    let (mut cut, mut whole) = (0, 0);
    for chunks in 1..200 {
        let Ok(d) = read(&bytes, Limits { chunks, ..Limits::default() }) else { continue };
        if any_tiled(&d.pages[0].layers[0].objects) {
            assert_eq!((d.left_out, d.warnings), (LOST, vec![Warning::UnsupportedObjects]), "{chunks}");
            whole += 1;
        } else {
            assert_eq!((d.left_out, d.warnings), (LeftOut::default(), vec![Warning::TooDeep]), "{chunks}");
            cut += 1;
        }
    }
    assert!(cut > 0 && whole > 0);
}

/// A pattern takes chunks between a blend and a text that both need the link table. At every limit
/// the text follows its path, or not, as in a read without the blends.
#[test]
fn a_blend_before_a_pattern_does_not_change_which_text_follows_its_path() {
    let v = V(1500);
    let end = |number, x| synth::numbered(shape(v, 72.0, 36.0, [1.0, 0.0, 0.0, 1.0, x, 0.0]), number);
    let plain = |number, x| synth::numbered(synth::object(v, 1, &[(30, v.rect(9.0, 9.0, 0.0))], Some([1.0, 0.0, 0.0, 1.0, x, 0.0])), number);
    let blend = synth::blend(v, 7, &[(3000, synth::BlendSettings::even(4).record())]);
    let paras = vec![synth::TxPara::plain(0x99, "along")];
    let text = synth::text_object(v, 4, &[], None, &synth::TxText { frame: 1, artistic: true, on_path: true, frame_34: false, paras });
    let text = synth::numbered(synth::on_path(v, text, 0.0, 0.0), 4);
    let line = synth::object(v, 3, &[(30, v.points(&[(0.0, 0.0, 0x00), (50.0, 0.0, 0x40), (50.0, 80.0, 0x40)]))], Some(AT));
    let blended = vec![plain(1, 0.0), blend, plain(2, 20.0)];
    let followed = vec![synth::numbered(line, 5), text];
    let file = |objects: Vec<Node>| {
        let doc = vec![
            list(b"filt", vec![chunk(b"fild", v.vector_pattern(1, TILE, PART, false))]),
            list(b"vect", vec![synth::vpat(9, &square())]),
            synth::link_table(&[[0x10, 7, 1, 2], [0x40, 4, 5, 0]]),
        ];
        synth::file_of(1500, vec![list(b"doc ", doc), synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "Art", objects)])])
    };
    let on_path = |d: &Drawing| d.pages[0].layers[0].objects.iter().any(|o| matches!(o, Object::Text(t) if t.on_path.is_some()));
    // A blend after the pattern uses the links that the text before it read.
    let bytes = file([followed.clone(), vec![end(3, 200.0)], blended.clone()].concat());
    let mut read_links = 0;
    for chunks in 1..300 {
        let Ok(d) = read_with_blends(&bytes, Limits { chunks, ..Limits::default() }) else { continue };
        assert_eq!(d.blends.len() == 1, on_path(&d.drawing), "{chunks}");
        read_links += d.blends.len();
    }
    assert!(read_links > 0);

    let bytes = file([blended, vec![end(3, 200.0)], followed].concat());
    let (mut straight, mut along) = (0, 0);
    for chunks in 1..300 {
        let limits = Limits { chunks, ..Limits::default() };
        let Ok(d) = read(&bytes, limits) else { continue };
        let with_blends = read_with_blends(&bytes, limits).unwrap();
        assert_eq!(with_blends.drawing.pages, d.pages, "{chunks}");
        if with_blends.blends.len() == 1 {
            *(if on_path(&d) { &mut along } else { &mut straight }) += 1;
        }
    }
    assert!(straight > 0 && along > 0, "{straight} {along}");
}

/// The last shape of a clipped group shows the pattern and clips a group of its own. At every
/// limit, also one met while looking for the matrix of its fill, the pattern's losses count only
/// when a shape that is kept shows the pattern.
#[test]
fn a_limit_met_at_a_pattern_in_nested_clips_leaves_no_counts_behind() {
    let v = V(1100);
    let points = || v.points(&[(0.0, 0.0, 0), (40.0, 0.0, 0x40), (40.0, 40.0, 0x40), (0.0, 0.0, 0x48)]);
    let fill = (20, 1u32.to_le_bytes().to_vec());
    let inner = synth::object(v, 3, &[fill, (30, points()), synth::container(0x78)], Some(AT));
    let outer = synth::object(v, 3, &[(30, points()), synth::container(0x77)], Some(AT));
    let clips = synth::clpt(vec![(0x77, vec![inner]), (0x78, vec![synth::object(v, 3, &[(30, points())], Some(AT))])]);
    let bytes = drawing(1100, v.vector_pattern(1, TILE, PART, false), vec![synth::vpat(9, &lossy(true)), clips], vec![outer]);
    let (mut without, mut with) = (0, 0);
    for clipped_chunks in 1..60 {
        let d = read(&bytes, Limits { clipped_chunks, ..Limits::default() }).unwrap();
        let shown = any_tiled(&d.pages[0].layers[0].objects);
        let counts = LeftOut { emptied_clips: 0, ..d.left_out };
        assert_eq!(counts, if shown { LOST } else { LeftOut::default() }, "{clipped_chunks}");
        if shown {
            with += 1;
        } else {
            without += 1;
        }
    }
    assert!(without > 0 && with > 0);
}

/// A clipped group cut off at its limit takes the counts of a pattern first shown in it along, and
/// a shape outside it that shows the pattern brings them back, on either side of the container.
#[test]
fn a_group_cut_off_at_the_limit_leaves_a_patterns_counts_to_the_next_shape() {
    let v = V(1100);
    let mut contents = vec![shape(v, 72.0, 36.0, AT)];
    contents.extend((0..50).map(|_| list(b"grp ", vec![])));
    let patterns = vec![synth::vpat(9, &lossy(true)), synth::clpt(vec![(0x77, contents)])];
    let points = v.points(&[(0.0, 0.0, 0), (40.0, 0.0, 0x40), (40.0, 40.0, 0x40), (0.0, 0.0, 0x48)]);
    let container = synth::object(v, 3, &[(30, points), synth::container(0x77)], Some(AT));
    let plain = shape(v, 10.0, 10.0, AT);
    let left_out = |objects, clipped_chunks| {
        let bytes = drawing(1100, v.vector_pattern(1, TILE, PART, false), patterns.clone(), objects);
        read(&bytes, Limits { clipped_chunks, ..Limits::default() }).unwrap().left_out
    };
    let whole = Limits::default().clipped_chunks;
    assert_eq!(left_out(vec![container.clone()], whole), LOST);
    let cut = LeftOut { emptied_clips: 1, ..LeftOut::default() };
    assert_eq!(left_out(vec![container.clone()], 40), cut);
    for objects in [vec![container.clone(), plain.clone()], vec![plain, container]] {
        assert_eq!(left_out(objects, 40), LeftOut { emptied_clips: 1, ..LOST });
    }
}

#[test]
fn shapes_share_one_drawing_that_counts_once_toward_the_limits() {
    let v = V(1300);
    let two = vec![shape(v, 72.0, 36.0, AT), shape(v, 10.0, 10.0, AT)];
    let bytes = drawing(1300, v.vector_pattern(1, TILE, PART, false), vec![synth::vpat(9, &square())], two);
    // Two shapes and the pattern's square.
    let d = read(&bytes, Limits { objects: 3, ..Limits::default() }).unwrap();
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    let [Object::Shape(a), Object::Shape(b)] = d.pages[0].layers[0].objects.as_slice() else { panic!("{:?}", d.pages) };
    assert!(Arc::ptr_eq(&a.vector_tiles.as_ref().unwrap().objects, &b.vector_tiles.as_ref().unwrap().objects));
}

#[test]
fn a_drawing_past_the_limits_is_left_out_and_the_shape_stays() {
    let bytes = drawing(700, V(700).vector_pattern(1, TILE, PART, false), vec![synth::vpat(9, &square())], vec![shape(V(700), 72.0, 36.0, AT)]);
    let unread = |limits| {
        let d = read(&bytes, limits).unwrap();
        assert_eq!(d.warnings, vec![Warning::TooDeep]);
        assert!(only(&d).vector_tiles.is_none());
    };
    unread(Limits { objects: 1, ..Limits::default() });
    // The shape has 5 points, and so has the pattern's square.
    unread(Limits { coordinates: 9, ..Limits::default() });
    // The fewest chunks the drawing itself is read with leave none for the pattern's file.
    let chunks = (1..200).find(|&chunks| read(&bytes, Limits { chunks, ..Limits::default() }).is_ok()).unwrap();
    unread(Limits { chunks, ..Limits::default() });
}

#[test]
fn a_bitmap_object_does_not_take_vector_tiles() {
    let v = V(1300);
    let stored = Bitmap { model: 1, bpp: 24, width: 1, height: 2, palette: vec![], rows: vec![vec![1, 2, 3], vec![4, 5, 6]] };
    let object = synth::bitmap_object_with(v, 7, (0.0, 2.0), (1.0, 0.0), None, &[(20, 1u32.to_le_bytes().to_vec())]);
    let patterns = vec![synth::bmp(v, 7, &stored, None), synth::vpat(9, &square())];
    let d = read(&drawing(1300, v.vector_pattern(1, TILE, PART, false), patterns, vec![object]), Limits::default()).unwrap();
    assert_eq!(d.warnings, vec![Warning::UnsupportedFills]);
    assert!(matches!(&d.pages[0].layers[0].objects[..], [Object::Image(i)] if i.fill.is_none()));
}

#[test]
fn the_writers_do_not_drop_vector_tiles_in_silence() {
    let d = filled(1300, V(1300).vector_pattern(1, TILE, PART, false), vec![synth::vpat(9, &square())]);
    assert_ne!(tiles(&d).matrix, Matrix::IDENTITY);
    assert_eq!(write(&d, Limits::default()), Err(WriteError::Unwritable("pattern and texture fills")));
    assert!(write_cmx(&d, Limits::default()).unwrap().left_out);
}

proptest! {
    #[test]
    fn never_panics_on_mutated_vector_tiles(version in prop::sample::select(VERSIONS.to_vec()), late: bool, edits in prop::collection::vec((any::<usize>(), any::<u8>()), 1..24)) {
        let fill = V(version).vector_pattern(1, TILE, PART, late && version >= 1300);
        let mut b = drawing(version, fill, vec![synth::vpat(9, &square())], vec![shape(V(version), 72.0, 36.0, AT)]);
        let n = b.len();
        for (at, x) in edits {
            b[at % n] = x;
        }
        let _ = read(&b, Limits::default());
    }
}
