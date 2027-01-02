//! Live extrusions: their settings from the object's `trfd` and the linked group after it.

use craft_cdr::model::{BlendLayer, Blended, Color, Extrusion, Geometry, LeftOut, Object, Pt};
use craft_cdr::synth::{self, ExtrudeSettings, Node, V, chunk, list};
use craft_cdr::{Limits, Warning, read, read_with_blends, read_with_effects, read_with_effects_from};

use crate::ranges::ranged;

/// A version 27 file with the link table `links` and `objects` on its page.
fn file(links: &[[u32; 3]], objects: Vec<Node>) -> Vec<u8> {
    let v = V(2700);
    let fills = vec![chunk(b"fild", v.fill(1, &synth::color(5, [0, 0, 255, 0])))];
    let mut doc = vec![synth::mcfg(v, 612.0, 792.0), list(b"filt", fills)];
    if !links.is_empty() {
        doc.push(synth::link_table(links));
    }
    synth::file_of(2700, vec![list(b"doc ", doc), synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", objects)])])
}

fn with_effects(links: &[[u32; 3]], objects: Vec<Node>) -> Blended {
    let file = file(links, objects);
    let effects = read_with_effects(&file, Limits::default()).unwrap();
    assert_eq!(ranged(&file, Limits::default(), read_with_effects_from).unwrap(), effects);
    effects
}

/// A filled square numbered `number` whose `trfd` holds the matrices before an extrusion, the
/// extrusion `record` and the matrices after it, in that order.
fn extruded_square(v: V, number: u32, before: &[[f64; 6]], record: &[u8], after: &[[f64; 6]]) -> Node {
    let args = [(20, 1u32.to_le_bytes().to_vec()), (30, v.rect(20.0, 20.0, 0.0))];
    synth::numbered(synth::object_with_trfd(v, 1, &args, Some(v.trfd_extrusion(before, record, after))), number)
}

/// `node` with its `trfd` chunk replaced by `trfd`.
fn with_trfd(node: Node, trfd: Vec<u8>) -> Node {
    match node {
        Node::Chunk(id, _) if &id == b"trfd" => Node::Chunk(id, trfd),
        Node::List(form, kids) => Node::List(form, kids.into_iter().map(|k| with_trfd(k, trfd.clone())).collect()),
        other => other,
    }
}

/// `trfd`, from a synthetic extrusion with one matrix before the entry, with that matrix entry cut
/// to its header and eight matrix bytes.
fn with_short_matrix_before(trfd: Vec<u8>) -> Vec<u8> {
    let word = |at: usize| u32::from_le_bytes(trfd[at..at + 4].try_into().unwrap()) as usize;
    let (count, offsets_at) = (word(4), word(8));
    assert_eq!(count, 2);
    let (first, second, end) = (word(offsets_at), word(offsets_at + 4), word(offsets_at + 8));
    let short = first + 24;
    let cut = second - short;
    let mut out = trfd[..short].to_vec();
    out.extend_from_slice(&trfd[second..]);
    out[offsets_at + 4..offsets_at + 8].copy_from_slice(&(short as u32).to_le_bytes());
    out[offsets_at + 8..offsets_at + 12].copy_from_slice(&((end - cut) as u32).to_le_bytes());
    let len = out.len() as u32;
    out[..4].copy_from_slice(&len.to_le_bytes());
    out
}

/// A version 27 file with `link` as its link table chunk and `objects` on its page.
fn file_with_link_chunk(link: Node, objects: Vec<Node>) -> Vec<u8> {
    let v = V(2700);
    let doc = vec![synth::mcfg(v, 612.0, 792.0), list(b"filt", vec![chunk(b"fild", v.fill(1, &synth::color(5, [0, 0, 255, 0])))]), link];
    synth::file_of(2700, vec![list(b"doc ", doc), synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", objects)])])
}

const PLAIN: [f64; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

fn only(d: &Blended) -> &Extrusion {
    let [extrusion] = d.extrusions.as_slice() else { panic!("{d:?}") };
    extrusion
}

fn width(o: &Object) -> i64 {
    let Object::Shape(s) = o else { panic!("{o:?}") };
    let Geometry::Rect { w, .. } = s.geometry else { panic!("{s:?}") };
    w.round() as i64
}

fn near(a: Pt, b: [f64; 2]) {
    assert!((a.x - b[0]).abs() < 0.001 && (a.y - b[1]).abs() < 0.001, "{a:?} is not {b:?}");
}

/// The record's settings give the extrusion of the object before its linked group, with the
/// vanishing point in the object's own space: the matrices before the entry place it there and
/// those after the entry carry it with the object.
#[test]
fn an_extrusion_gives_its_settings_and_its_object() {
    let v = V(2700);
    let black = synth::color(2, [0, 0, 0, 100]);
    let settings = ExtrudeSettings::single([60.0, -30.0], black);
    let before = [[1.0, 0.0, 0.0, 1.0, 40.0, 10.0]];
    let after = [[1.0, 0.0, 0.0, 1.0, 20.0, 5.0]];
    let d = with_effects(&[[0x30, 7, 1]], vec![extruded_square(v, 1, &before, &settings.record(), &after), synth::extrusion(v, 7)]);
    let x = only(&d);
    assert_eq!((x.layer, x.object, &x.parents[..]), (BlendLayer::Page { page: 0, layer: 0 }, 0, &[][..]));
    assert_eq!(width(x.extruded(&d.drawing).unwrap()), 20);
    near(x.vanishing, [20.0, -40.0]);
    assert_eq!(x.depth, 0.2);
    assert_eq!((&x.color, &x.shade), (&Some(Color::Cmyk([0.0, 0.0, 0.0, 1.0])), &None));
    assert_eq!((d.drawing.warnings, d.drawing.left_out), (vec![], LeftOut::default()));
}

/// Faces with the shaded flags take the second colour at the object and the third at the far face,
/// and the far face's stored size gives the share of the way to the vanishing point.
#[test]
fn shaded_faces_give_their_two_colours() {
    let v = V(2700);
    let near_color = synth::color(3, [51, 204, 0, 51]);
    let far_color = synth::color(2, [0, 0, 0, 100]);
    let mut settings = ExtrudeSettings::shaded([100.0, 20.0], near_color, far_color);
    settings.far = 65;
    let d = with_effects(&[[0x30, 7, 1]], vec![extruded_square(v, 1, &[PLAIN], &settings.record(), &[]), synth::extrusion(v, 7)]);
    let x = only(&d);
    near(x.vanishing, [100.0, 20.0]);
    assert_eq!(x.depth, 0.35);
    assert_eq!(x.color, None);
    assert_eq!(x.shade, Some([Color::Cmyk([0.2, 0.8, 0.0, 0.2]), Color::Cmyk([0.0, 0.0, 0.0, 1.0])]));
}

/// The other reads count the extrusion as a linked group that they leave out.
#[test]
fn the_other_reads_leave_an_extrusion_out() {
    let v = V(2700);
    let settings = ExtrudeSettings::single([60.0, -30.0], synth::color(2, [0, 0, 0, 100]));
    let objects = || vec![extruded_square(v, 1, &[PLAIN], &settings.record(), &[]), synth::extrusion(v, 7)];
    let bytes = file(&[[0x30, 7, 1]], objects());
    let blends = read_with_blends(&bytes, Limits::default()).unwrap();
    assert!(blends.extrusions.is_empty());
    let plain = read(&bytes, Limits::default()).unwrap();
    assert_eq!((&plain.warnings, plain.left_out.linked_groups), (&vec![Warning::UnsupportedObjects], 1));
    assert_eq!(blends.drawing, plain);
}

/// A record that is not laid out as read, a version before 16 and a linked group with a matrix
/// leave the extrusion out, counted and with the warning.
#[test]
fn an_extrusion_that_is_not_read_is_left_out() {
    let v = V(2700);
    let single = ExtrudeSettings::single([60.0, -30.0], synth::color(2, [0, 0, 0, 100]));
    let mut wrong_tag = single.record();
    wrong_tag[..4].copy_from_slice(&1299u32.to_le_bytes());
    let mut short_len = single.record();
    short_len[4..8].copy_from_slice(&97u32.to_le_bytes());
    let mut no_far = single.record();
    no_far[80..82].copy_from_slice(&0u16.to_le_bytes());
    let mut all_far = single.record();
    all_far[80..82].copy_from_slice(&100u16.to_le_bytes());
    let cut = |n: usize| single.record()[..n].to_vec();
    for (what, record) in [
        ("another tag", wrong_tag),
        ("a short length", short_len),
        ("no far face", no_far),
        ("all far face", all_far),
        ("cut to 80 bytes", cut(80)),
        ("cut to 82 bytes", cut(82)),
        ("cut before its declared end", cut(290)),
    ] {
        let d = with_effects(&[[0x30, 7, 1]], vec![extruded_square(v, 1, &[PLAIN], &record, &[]), synth::extrusion(v, 7)]);
        assert!(d.extrusions.is_empty(), "{what}");
        assert_eq!((&d.drawing.warnings, d.drawing.left_out.linked_groups), (&vec![Warning::UnsupportedObjects], 1), "{what}");
    }
    // Before version 16 the entry is not read.
    let old = V(1500);
    let bytes = synth::file_of(
        1500,
        vec![
            list(
                b"doc ",
                vec![
                    synth::mcfg(old, 612.0, 792.0),
                    list(b"filt", vec![chunk(b"fild", old.fill(1, &synth::color(5, [0, 0, 255, 0])))]),
                    synth::link_table(&[[0x30, 7, 1]]),
                ],
            ),
            synth::page(
                false,
                vec![synth::layer(
                    old,
                    [0, 0, 0, 0x98],
                    "L",
                    vec![extruded_square(old, 1, &[PLAIN], &single.record(), &[]), synth::extrusion(old, 7)],
                )],
            ),
        ],
    );
    let d = read_with_effects(&bytes, Limits::default()).unwrap();
    assert!(d.extrusions.is_empty());
    assert_eq!((&d.drawing.warnings, d.drawing.left_out.linked_groups), (&vec![Warning::UnsupportedObjects], 1));
    // A matrix that moves the point past what a number holds leaves the extrusion out.
    let d = with_effects(
        &[[0x30, 7, 1]],
        vec![extruded_square(v, 1, &[[1e-308, 0.0, 0.0, 1e308, 0.0, 0.0]], &single.record(), &[]), synth::extrusion(v, 7)],
    );
    assert!(d.extrusions.is_empty());
    assert_eq!((&d.drawing.warnings, d.drawing.left_out.linked_groups), (&vec![Warning::UnsupportedObjects], 1));
    // A short matrix entry before the extrusion entry is rejected, not skipped.
    let args = [(20, 1u32.to_le_bytes().to_vec()), (30, v.rect(20.0, 20.0, 0.0))];
    let trfd = with_short_matrix_before(v.trfd_extrusion(&[PLAIN], &single.record(), &[]));
    let object = synth::numbered(synth::object_with_trfd(v, 1, &args, Some(trfd)), 1);
    let d = with_effects(&[[0x30, 7, 1]], vec![object, synth::extrusion(v, 7)]);
    assert!(d.extrusions.is_empty());
    assert_eq!(
        (d.drawing.warnings.contains(&Warning::Damaged), d.drawing.warnings.contains(&Warning::UnsupportedObjects), d.drawing.left_out.linked_groups),
        (true, true, 1)
    );
}

/// Paragraph text moves the scale of its matrix into its frame after reading its `trfd`. The
/// vanishing point stays at the same place on the page in the space of the final matrix.
#[test]
fn a_paragraph_texts_extrusion_follows_its_unstretched_frame() {
    let v = V(2700);
    let t = synth::Tx16Text::plain("one", false);
    let matrix = [2.0, 0.0, 0.0, 2.0, 10.0, -20.0];
    let text = synth::text_object16(v, 6, &[(20, 1u32.to_le_bytes().to_vec()), synth::frame_arg(v, 100.0, 50.0)], Some(matrix), &t);
    let record = ExtrudeSettings::single([100.0, 20.0], synth::color(2, [0, 0, 0, 100])).record();
    let object = synth::numbered(with_trfd(text, v.trfd_extrusion(&[matrix], &record, &[])), 1);
    let d = with_effects(&[[0x30, 7, 1]], vec![object, synth::extrusion(v, 7)]);
    let x = only(&d);
    let Some(Object::Text(text)) = x.extruded(&d.drawing) else { panic!("not text") };
    assert_eq!(text.frame.map(|(w, h)| (w.round() as i64, h.round() as i64)), Some((200, 100)));
    near(text.matrix.apply(x.vanishing), [100.0, 20.0]);
}

/// A short extrusion link leaves the table whole for blends, so a blend without an entry still
/// joins its adjoining objects, and keeps an extrusion without a usable link from falling back to
/// the object before it.
#[test]
fn a_short_extrusion_link_leaves_blends_joined_and_hides_an_extrusion() {
    let v = V(2700);
    let table = || chunk(b"lnkt", [24u32, 1, 12, 20, 24, 0x30].iter().flat_map(|word| word.to_le_bytes()).collect());
    let square = || synth::object(v, 1, &[(20, 1u32.to_le_bytes().to_vec()), (30, v.rect(10.0, 10.0, 0.0))], Some(PLAIN));
    let blend = synth::blend(v, 7, &[(3000, synth::BlendSettings::even(2).record())]);
    let bytes = file_with_link_chunk(table(), vec![square(), blend, square()]);
    let d = read_with_blends(&bytes, Limits::default()).unwrap();
    assert_eq!(d.blends.len(), 1);
    assert_eq!((d.drawing.warnings, d.drawing.left_out), (vec![], LeftOut::default()));
    let record = ExtrudeSettings::single([60.0, -30.0], synth::color(2, [0, 0, 0, 100])).record();
    let bytes = file_with_link_chunk(table(), vec![extruded_square(v, 1, &[PLAIN], &record, &[]), synth::extrusion(v, 7)]);
    let d = read_with_effects(&bytes, Limits::default()).unwrap();
    assert!(d.extrusions.is_empty());
    assert_eq!((&d.drawing.warnings, d.drawing.left_out.linked_groups), (&vec![Warning::UnsupportedObjects], 1));
}

/// Without a link the extrusion is of the object just before it; an object left out between them
/// hides which one it is, and a link names it across the gap.
#[test]
fn an_extrusion_without_a_link_needs_its_object_just_before_it() {
    let v = V(2700);
    let record = ExtrudeSettings::single([60.0, -30.0], synth::color(2, [0, 0, 0, 100])).record();
    let extrusion = || synth::extrusion(v, 7);
    let unread = || synth::object(v, 0x31, &[(30, vec![0; 8])], None);
    let d = with_effects(&[], vec![extruded_square(v, 1, &[PLAIN], &record, &[]), extrusion()]);
    assert_eq!(only(&d).object, 0);
    let d = with_effects(&[], vec![extruded_square(v, 1, &[PLAIN], &record, &[]), unread(), extrusion()]);
    assert!(d.extrusions.is_empty());
    let d = with_effects(&[[0x30, 7, 1]], vec![extruded_square(v, 1, &[PLAIN], &record, &[]), unread(), extrusion()]);
    assert_eq!(only(&d).object, 0);
    let d = with_effects(&[], vec![extrusion(), extruded_square(v, 1, &[PLAIN], &record, &[])]);
    assert!(d.extrusions.is_empty());
}

/// An extrusion in a group is found through it, with the group's place around its object.
#[test]
fn an_extrusion_in_a_group_is_found_through_it() {
    let v = V(2700);
    let record = ExtrudeSettings::single([60.0, -30.0], synth::color(2, [0, 0, 0, 100])).record();
    let group = list(b"grp ", vec![chunk(b"flgs", vec![0, 0, 0, 0x10]), extruded_square(v, 1, &[PLAIN], &record, &[]), synth::extrusion(v, 7)]);
    let d = with_effects(&[[0x30, 7, 1]], vec![group]);
    let x = only(&d);
    assert_eq!((x.layer, x.object, &x.parents[..]), (BlendLayer::Page { page: 0, layer: 0 }, 0, &[0][..]));
    assert_eq!(width(x.extruded(&d.drawing).unwrap()), 20);
}

/// Where a linked group's matrix places the object, the extrusion is left out.
#[test]
fn an_extrusion_that_a_linked_groups_matrix_moves_is_left_out() {
    let v = V(2700);
    let record = ExtrudeSettings::single([60.0, -30.0], synth::color(2, [0, 0, 0, 100])).record();
    for (matrix, read) in [(None, 1usize), (Some([2.0, 0.0, 0.0, 2.0, 0.0, 0.0]), 0)] {
        let around = synth::linked_group(v, 28, matrix, None, vec![extruded_square(v, 1, &[PLAIN], &record, &[]), synth::extrusion(v, 7)]);
        let d = with_effects(&[[0x30, 7, 1]], vec![around]);
        assert_eq!((d.extrusions.len(), d.drawing.left_out.linked_groups), (read, 1 - read), "{matrix:?}");
    }
}

/// The extrusion linked group's own matrix repeats the matrices after the entry in the files seen;
/// the reader applies those from the object's `trfd` and does not apply the group's matrix again.
#[test]
fn an_extrusion_groups_own_matrix_is_not_applied_again() {
    let v = V(2700);
    let settings = ExtrudeSettings::single([60.0, -30.0], synth::color(2, [0, 0, 0, 100]));
    let before = [[1.0, 0.0, 0.0, 1.0, 40.0, 10.0]];
    let after = [[1.0, 0.0, 0.0, 1.0, 20.0, 5.0]];
    let object = extruded_square(v, 1, &before, &settings.record(), &after);
    let group = synth::numbered(synth::linked_group(v, 8, Some(after[0]), None, vec![]), 7);
    let d = with_effects(&[[0x30, 7, 1]], vec![object, group]);
    let x = only(&d);
    near(x.vanishing, [20.0, -40.0]);
    assert_eq!(x.depth, 0.2);
    assert_eq!((d.drawing.warnings, d.drawing.left_out), (vec![], LeftOut::default()));
}

/// A grid layer of a master page is not kept, and its extrusions are counted.
#[test]
fn extrusions_of_a_grid_layer_are_counted() {
    let v = V(2700);
    let record = ExtrudeSettings::single([60.0, -30.0], synth::color(2, [0, 0, 0, 100])).record();
    let objects = || vec![extruded_square(v, 1, &[PLAIN], &record, &[]), synth::extrusion(v, 7)];
    let layers = vec![synth::layer_of_type(v, [0, 0, 0, 0x98], 11, "Grid", objects()), synth::layer(v, [0, 0, 0, 0x98], "Master", objects())];
    let bytes = synth::file_of(
        2700,
        vec![
            list(
                b"doc ",
                vec![
                    synth::mcfg(v, 612.0, 792.0),
                    list(b"filt", vec![chunk(b"fild", v.fill(1, &synth::color(5, [0, 0, 255, 0])))]),
                    synth::link_table(&[[0x30, 7, 1]]),
                ],
            ),
            synth::page(true, layers),
            synth::page(false, vec![]),
        ],
    );
    let d = read_with_effects(&bytes, Limits::default()).unwrap();
    assert_eq!(only(&d).layer, BlendLayer::Master(0));
    assert_eq!(d.drawing.left_out, LeftOut { linked_groups: 1, ..LeftOut::default() });
}
