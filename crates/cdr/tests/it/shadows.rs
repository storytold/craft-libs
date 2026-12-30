//! Drop shadows: live ones, and the picture that grades the transparency of a drawn one.

use craft_cdr::model::{
    Blend, BlendLayer, Blended, Color, DropShadow, Flags, Geometry, LeftOut, Object, OpacityPicture, Pixels, Pt, ShadowEdge, ShadowPerspective, Shape,
};
use craft_cdr::synth::{self, Bitmap, BlendSettings, Node, ShadowSettings, Tile, V, chunk, list};
use craft_cdr::synth_cmx as cmx;
use craft_cdr::{Limits, Warning, WriteError, read, read_with_blends, read_with_effects, read_with_effects_from, write, write_cmx};

use crate::ranges::ranged;

/// A file with the fills `fills`, the bitmaps `pictures`, the link table `links` and `objects` on
/// its page.
fn file<const N: usize>(version: u16, fills: Vec<Vec<u8>>, pictures: Vec<Node>, links: &[[u32; N]], objects: Vec<Node>) -> Vec<u8> {
    let v = V(version);
    let fills = std::iter::once(v.fill(1, &synth::color(5, [0, 0, 255, 0]))).chain(fills).map(|f| chunk(b"fild", f)).collect();
    let mut doc = vec![synth::mcfg(v, 612.0, 792.0), list(b"filt", fills), list(b"bmpt", pictures)];
    if !links.is_empty() {
        doc.push(synth::link_table(links));
    }
    synth::file_of(version, vec![list(b"doc ", doc), synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", objects)])])
}

fn with_effects(version: u16, links: &[[u32; 3]], objects: Vec<Node>) -> Blended {
    let file = file(version, vec![], vec![], links, objects);
    let effects = read_with_effects(&file, Limits::default()).unwrap();
    assert_eq!(ranged(&file, Limits::default(), read_with_effects_from).unwrap(), effects);
    effects
}

/// A filled square of `w` points numbered `number`, placed by `matrix`.
fn square(v: V, number: u32, w: f64, matrix: [f64; 6]) -> Node {
    let args = [(20, 1u32.to_le_bytes().to_vec()), (30, v.rect(w, w, 0.0))];
    synth::numbered(synth::object(v, 1, &args, Some(matrix)), number)
}

const PLAIN: [f64; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

fn only(d: &Blended) -> &DropShadow {
    let [shadow] = d.shadows.as_slice() else { panic!("{d:?}") };
    shadow
}

fn width(o: &Object) -> i64 {
    let Object::Shape(s) = o else { panic!("{o:?}") };
    let Geometry::Rect { w, .. } = s.geometry else { panic!("{s:?}") };
    w.round() as i64
}

fn near(a: Pt, b: [f64; 2]) {
    assert!((a.x - b[0]).abs() < 0.001 && (a.y - b[1]).abs() < 0.001, "{a:?} is not {b:?}");
}

/// Both layouts of the record give the settings, and the shadow is of the object before it or of the
/// one the link table names there. Its offset turns and scales with the object.
#[test]
fn a_live_shadow_gives_its_settings_and_its_object() {
    for (version, layout) in [(1300, 1300), (1500, 1300), (2300, 2200)] {
        let v = V(version);
        let settings = ShadowSettings::flat(layout, [6.0, -3.0]);
        let links: [&[[u32; 3]]; 2] = [&[], &[[0xe0, 7, 2]]];
        for links in links {
            let turned = square(v, 2, 30.0, [0.0, 0.5, -0.5, 0.0, 40.0, 10.0]);
            let d = with_effects(version, links, vec![square(v, 1, 10.0, PLAIN), turned, synth::drop_shadow(v, 7, settings.record())]);
            let s = only(&d);
            assert_eq!((s.layer, s.object, &s.parents[..]), (BlendLayer::Page { page: 0, layer: 0 }, 1, &[][..]), "{version}");
            assert_eq!(width(s.caster(&d.drawing).unwrap()), 30, "{version}");
            near(s.offset, [1.5, 3.0]);
            assert_eq!((s.opacity, s.feather, s.blend), (0.5, 15, Blend::Multiply), "{version}");
            assert_eq!((&s.color, s.perspective), (&Color::Cmyk([0.0, 0.0, 0.0, 1.0]), None), "{version}");
            assert_eq!((d.drawing.warnings, d.drawing.left_out), (vec![], LeftOut::default()), "{version}");
        }
    }
}

/// The other reads count the shadow, as they do every linked group that they leave out.
#[test]
fn the_other_reads_leave_a_live_shadow_out() {
    let v = V(1500);
    let shadow = synth::drop_shadow(v, 7, ShadowSettings::flat(1300, [6.0, 3.0]).record());
    let bytes = file(1500, vec![], vec![], &[[0xe0, 7, 1]], vec![square(v, 1, 10.0, PLAIN), shadow]);
    let blends = read_with_blends(&bytes, Limits::default()).unwrap();
    assert!(blends.shadows.is_empty());
    let plain = read(&bytes, Limits::default()).unwrap();
    assert_eq!((&plain.warnings, plain.left_out.linked_groups), (&vec![Warning::UnsupportedObjects], 1));
    assert_eq!(blends.drawing, plain);
}

#[test]
fn live_shadows_past_their_own_inflated_bytes_are_left_out() {
    let v = V(1700);
    let shadow = synth::drop_shadow(v, 7, ShadowSettings::flat(1300, [6.0, 3.0]).record());
    let body = [
        list(b"doc ", vec![list(b"filt", vec![chunk(b"fild", v.fill(1, &synth::color(5, [0, 0, 255, 0])))])]),
        list(b"lnks", vec![synth::link_table(&[[0xe0, 7, 1]])]),
        synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", vec![square(v, 1, 10.0, PLAIN), shadow])]),
    ];
    let members = synth::package16_members(v.0, &body, true, &[]);
    let links = members.iter().find(|m| m.name == "content/data/lnks.dat").unwrap().data.len();
    let bytes = synth::zip(&members, b"");
    let plain = read(&bytes, Limits::default()).unwrap();
    for (blend_bytes, kept) in [(links, true), (links - 1, false)] {
        let limits = Limits { blend_bytes, ..Limits::default() };
        let d = read_with_effects(&bytes, limits).unwrap();
        assert_eq!(d.drawing.pages, plain.pages);
        assert!(d.blends.is_empty());
        assert_eq!(d.shadows.len(), usize::from(kept), "{blend_bytes}");
        assert_eq!(d.drawing.warnings.contains(&Warning::TooDeep), !kept, "{:?}", d.drawing.warnings);
    }
}

/// A shadow that falls away names its edge, turn and reach. Its fade is not read, and it needs the
/// link table to tell it from an inner shadow, which is listed before its object.
#[test]
fn a_shadow_that_falls_away_gives_its_perspective() {
    let v = V(2700);
    for (code, edge) in [(1, ShadowEdge::Bottom), (3, ShadowEdge::Left), (4, ShadowEdge::Right)] {
        let settings = ShadowSettings { kind: 4, falls: (code, 228.0, 0.614), ..ShadowSettings::flat(2200, [0.0, 0.0]) };
        let objects = || vec![square(v, 1, 10.0, PLAIN), synth::drop_shadow(v, 7, settings.record()), square(v, 2, 20.0, PLAIN)];
        let d = with_effects(2700, &[[0xe0, 7, 1]], objects());
        assert_eq!(only(&d).perspective, Some(ShadowPerspective { edge, angle: 228.0, reach: 0.614 }));
        assert_eq!((&d.drawing.warnings, d.drawing.left_out), (&vec![Warning::UnsupportedObjects], LeftOut::default()));
        for links in [&[][..], &[[0xe0, 7, 2]]] {
            let d = with_effects(2700, links, objects());
            assert!(d.shadows.is_empty(), "{links:?}");
            assert_eq!(d.drawing.left_out.linked_groups, 1, "{links:?}");
        }
    }
}

/// A record that is not one of those read leaves the shadow out, counted and with the warning.
#[test]
fn a_shadow_that_is_not_read_is_left_out_with_a_warning() {
    let v = V(2300);
    let flat = ShadowSettings::flat(2200, [6.0, 3.0]);
    let cut = |n: usize| flat.record()[..n].to_vec();
    let cases = [
        ("an unknown kind", ShadowSettings { kind: 5, ..flat }.record()),
        ("a kind of the later layout", ShadowSettings { layout: 1300, kind: 4, ..flat }.record()),
        ("an unknown layout", ShadowSettings { layout: 2400, ..flat }.record()),
        ("more than opaque", ShadowSettings { opacity: 251, ..flat }.record()),
        ("an unknown edge", ShadowSettings { kind: 4, falls: (2, 0.0, 1.0), ..flat }.record()),
        ("a reach that is no number", ShadowSettings { kind: 4, falls: (1, 0.0, f64::NAN), ..flat }.record()),
        ("a record cut short", cut(60)),
        ("no record", vec![]),
    ];
    for (what, record) in cases {
        let d = with_effects(2300, &[[0xe0, 7, 1]], vec![square(v, 1, 10.0, PLAIN), synth::drop_shadow(v, 7, record)]);
        assert!(d.shadows.is_empty(), "{what}");
        assert_eq!((&d.drawing.warnings, d.drawing.left_out.linked_groups), (&vec![Warning::UnsupportedObjects], 1), "{what}");
    }
    // A merge mode that is not read is shown as normal.
    let d = with_effects(2300, &[], vec![square(v, 1, 10.0, PLAIN), synth::drop_shadow(v, 7, ShadowSettings { merge: 1, ..flat }.record())]);
    assert_eq!((only(&d).blend, d.drawing.warnings.clone()), (Blend::Normal, vec![Warning::UnsupportedObjects]));
}

/// Something left out between the shadow and the object before it hides which object casts it.
#[test]
fn a_shadow_without_a_link_needs_its_object_just_before_it() {
    let v = V(1500);
    let shadow = || synth::drop_shadow(v, 7, ShadowSettings::flat(1300, [6.0, 3.0]).record());
    let unread = || synth::object(v, 0x31, &[(30, vec![0; 8])], None);
    let d = with_effects(1500, &[], vec![square(v, 1, 10.0, PLAIN), unread(), shadow()]);
    assert!(d.shadows.is_empty());
    let d = with_effects(1500, &[[0xe0, 7, 1]], vec![square(v, 1, 10.0, PLAIN), unread(), shadow()]);
    assert_eq!(only(&d).object, 0);
    let d = with_effects(1500, &[], vec![shadow(), square(v, 1, 10.0, PLAIN)]);
    assert!(d.shadows.is_empty());
}

/// An object that was lost may be the one that casts a shadow the link table does not name, and a
/// matrix that was lost may turn the offset.
#[test]
fn a_shadow_beside_lost_chunks_needs_its_link_and_the_matrix_of_its_object() {
    let v = V(1500);
    let shadow = || synth::drop_shadow(v, 7, ShadowSettings::flat(1300, [6.0, 3.0]).record());
    // A list too short to say what it holds.
    let lost = || chunk(b"LIST", vec![0; 2]);
    for objects in [vec![square(v, 1, 10.0, PLAIN), lost(), shadow()], vec![lost(), square(v, 1, 10.0, PLAIN), shadow()]] {
        let d = with_effects(1500, &[], objects.clone());
        assert!(d.shadows.is_empty());
        assert_eq!(d.drawing.left_out.linked_groups, 1);
        assert_eq!(only(&with_effects(1500, &[[0xe0, 7, 1]], objects)).object, 0);
    }

    let args = [(20, 1u32.to_le_bytes().to_vec()), (30, v.rect(10.0, 10.0, 0.0))];
    let Node::List(form, mut kids) = synth::numbered(synth::object(v, 1, &args, None), 1) else { panic!("not a list") };
    let whole = list(&form, kids.clone());
    // The `lgob` list holds the matrix of an object.
    for kid in &mut kids {
        if let Node::List(_, own) = kid {
            own.push(lost());
        }
    }
    for (caster, shadows) in [(whole, 1), (list(&form, kids), 0)] {
        let d = with_effects(1500, &[[0xe0, 7, 1]], vec![caster, shadow()]);
        assert_eq!((d.shadows.len(), d.drawing.left_out.linked_groups), (shadows, 1 - shadows));
    }
}

/// A number that is cut short may be one that the link table gives another object.
#[test]
fn a_shadow_or_a_blend_with_a_number_cut_short_is_left_out() {
    let v = V(1500);
    let shadow = synth::drop_shadow(v, 7, ShadowSettings::flat(1300, [6.0, 3.0]).record());
    let blend = synth::blend(v, 7, &[(3000, BlendSettings::even(4).record())]);
    for (effect, links, what) in [(shadow, [[0xe0, 7, 2, 0]], "a shadow"), (blend, [[0x10, 7, 1, 3]], "a blend")] {
        let Node::List(form, mut kids) = effect else { panic!("not a list") };
        for kid in &mut kids {
            if matches!(&*kid, Node::Chunk(id, _) if id == b"spnd") {
                *kid = chunk(b"spnd", vec![7, 0]);
            }
        }
        let objects = vec![square(v, 1, 10.0, PLAIN), list(&form, kids), square(v, 2, 20.0, PLAIN)];
        let d = read_with_effects(&file(1500, vec![], vec![], &links, objects), Limits::default()).unwrap();
        assert_eq!((d.shadows.len(), d.blends.len(), d.drawing.left_out.linked_groups), (0, 0, 1), "{what}");
    }
}

/// The number of a blend counts also when the link table names no blend, or there is no table.
#[test]
fn a_blend_with_a_number_cut_short_is_left_out_without_a_link() {
    let v = V(1500);
    let blend = |number: Vec<u8>| {
        let Node::List(form, mut kids) = synth::blend(v, 7, &[(3000, BlendSettings::even(4).record())]) else { panic!("not a list") };
        let spnd = kids.iter_mut().find(|kid| matches!(kid, Node::Chunk(id, _) if id == b"spnd")).expect("a number");
        *spnd = chunk(b"spnd", number);
        list(&form, kids)
    };
    let tables: [&[[u32; 3]]; 2] = [&[], &[[0x40, 3, 4]]];
    for links in tables {
        for (number, blends) in [(vec![7, 0, 0, 0], 1), (vec![7, 0], 0)] {
            let objects = vec![square(v, 1, 10.0, PLAIN), blend(number), square(v, 2, 20.0, PLAIN)];
            let d = read_with_blends(&file(1500, vec![], vec![], links, objects), Limits::default()).unwrap();
            assert_eq!((d.blends.len(), d.drawing.left_out.linked_groups), (blends, 1 - blends), "{links:?}");
        }
    }
}

/// The part of the link table that was not read may name another object as the one that casts it.
#[test]
fn a_shadow_that_a_damaged_link_table_does_not_name_is_left_out() {
    let v = V(1500);
    let table = |words: &[u32]| chunk(b"lnkt", words.iter().flat_map(|word| word.to_le_bytes()).collect());
    // Two links stated, and an offset for the first of them.
    let cases =
        [("a short header", vec![8, 1], 0), ("another link", vec![28, 2, 12, 16, 0x40, 3, 4], 0), ("its link", vec![28, 2, 12, 16, 0xe0, 7, 1], 1)];
    for (what, words, shadows) in cases {
        let fill = chunk(b"fild", v.fill(1, &synth::color(5, [0, 0, 255, 0])));
        let doc = list(b"doc ", vec![synth::mcfg(v, 612.0, 792.0), list(b"filt", vec![fill]), table(&words)]);
        let objects = vec![square(v, 1, 10.0, PLAIN), synth::drop_shadow(v, 7, ShadowSettings::flat(1300, [6.0, 3.0]).record())];
        let page = synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", objects)]);
        let d = read_with_effects(&synth::file_of(1500, vec![doc, page]), Limits::default()).unwrap();
        assert_eq!((d.shadows.len(), d.drawing.left_out.linked_groups), (shadows, 1 - shadows), "{what}");
    }
}

/// A grid layer of a master page is not kept, and its shadows are counted.
#[test]
fn shadows_of_a_grid_layer_are_counted() {
    let v = V(1500);
    let objects = || vec![square(v, 1, 10.0, PLAIN), synth::drop_shadow(v, 7, ShadowSettings::flat(1300, [6.0, 3.0]).record())];
    let layers = vec![synth::layer_of_type(v, [0, 0, 0, 0x98], 11, "Grid", objects()), synth::layer(v, [0, 0, 0, 0x98], "Master", objects())];
    let bytes = synth::file_of(1500, vec![synth::page(true, layers), synth::page(false, vec![])]);
    let d = read_with_effects(&bytes, Limits::default()).unwrap();
    assert_eq!(only(&d).layer, BlendLayer::Master(0));
    assert_eq!(d.drawing.left_out, LeftOut { linked_groups: 1, ..LeftOut::default() });
}

/// Where a linked group's matrix places the object, the shadow's offset is not certain.
#[test]
fn a_shadow_that_a_linked_groups_matrix_moves_is_left_out() {
    let v = V(1500);
    let shadow = || synth::drop_shadow(v, 7, ShadowSettings::flat(1300, [6.0, 3.0]).record());
    let cases = |m| {
        let around = synth::linked_group(v, 28, m, None, vec![square(v, 1, 10.0, PLAIN), shadow()]);
        let before = synth::linked_group(v, 28, m, None, vec![square(v, 1, 10.0, PLAIN)]);
        [vec![around], vec![before, shadow()]]
    };
    for (matrix, read) in [(None, 1), (Some([0.5, 0.0, 0.0, 0.5, 9.0, 0.0]), 0)] {
        for objects in cases(matrix) {
            let d = with_effects(1500, &[], objects);
            assert_eq!((d.shadows.len(), d.drawing.left_out.linked_groups), (read, 1 - read), "{matrix:?}");
        }
    }
    let inner = synth::linked_group(v, 28, Some([0.5, 0.0, 0.0, 0.5, 0.0, 0.0]), None, vec![square(v, 1, 10.0, PLAIN), shadow()]);
    let outer = synth::linked_group(v, 28, Some([2.0, 0.0, 0.0, 2.0, 0.0, 0.0]), None, vec![inner]);
    let d = with_effects(1500, &[], vec![outer]);
    assert_eq!((d.shadows.len(), d.drawing.left_out.linked_groups), (0, 1));
}

#[test]
fn a_flat_shadow_warns_when_its_group_scales_it() {
    let v = V(1500);
    let settings = ShadowSettings::flat(1300, [6.0, 3.0]);
    for (scale, warnings) in [(0.5, vec![Warning::UnsupportedObjects]), (1.0, vec![])] {
        let own = vec![
            chunk(b"loda", v.loda(23, &[(3000, settings.record())])),
            list(b"trfl", vec![chunk(b"trfd", v.trfd(&[[scale, 0.0, 0.0, scale, 9.0, 4.0]]))]),
        ];
        let shadow = list(b"lnkg", vec![list(b"lgob", own)]);
        let d = with_effects(1500, &[], vec![square(v, 1, 10.0, PLAIN), shadow]);
        near(only(&d).offset, [6.0, 3.0]);
        assert_eq!((d.drawing.warnings, d.drawing.left_out), (warnings, LeftOut::default()));
    }
}

/// A shadow in a group is found through it, and a shadow between the objects of a blend leaves the
/// blend whole.
#[test]
fn shadows_are_found_in_groups_and_beside_blends() {
    let v = V(1500);
    let shadow = |n| synth::drop_shadow(v, n, ShadowSettings::flat(1300, [6.0, 3.0]).record());
    let hidden = synth::flagged(shadow(7), [0, 1, 0, 0x18]);
    let group = list(b"grp ", vec![square(v, 1, 10.0, PLAIN), square(v, 2, 20.0, PLAIN), hidden]);
    let blend = synth::blend(v, 9, &[(3000, BlendSettings::even(4).record())]);
    let d = with_effects(
        1500,
        &[],
        vec![square(v, 5, 50.0, PLAIN), group, shadow(8), square(v, 3, 30.0, PLAIN), shadow(6), blend, square(v, 4, 40.0, PLAIN)],
    );
    let [inside, around, front] = d.shadows.as_slice() else { panic!("{:?}", d.shadows) };
    assert_eq!((&inside.parents[..], inside.object, inside.flags), (&[1][..], 1, Flags { hidden: true, locked: false }));
    assert_eq!(width(inside.caster(&d.drawing).unwrap()), 20);
    assert!(matches!(around.caster(&d.drawing), Some(Object::Group { .. })));
    assert_eq!(width(front.caster(&d.drawing).unwrap()), 30);
    let [chain] = d.blends.as_slice() else { panic!("{:?}", d.blends) };
    assert_eq!(chain.objects(&d.drawing).unwrap().iter().map(width).collect::<Vec<_>>(), [30, 40]);
    assert_eq!(d.drawing.left_out, LeftOut::default());
}

#[test]
fn a_linked_blend_reads_across_a_shadow_left_out() {
    let v = V(1500);
    let settings = ShadowSettings { kind: 5, ..ShadowSettings::flat(1300, [6.0, 3.0]) };
    let blend = synth::blend(v, 9, &[(3000, BlendSettings::even(4).record())]);
    let objects = vec![square(v, 1, 10.0, PLAIN), blend, synth::drop_shadow(v, 7, settings.record()), square(v, 2, 20.0, PLAIN)];
    let linked = file(1500, vec![], vec![], &[[0x10, 9, 1, 2]], objects.clone());
    let d = read_with_effects(&linked, Limits::default()).unwrap();
    assert!(d.shadows.is_empty());
    let [chain] = d.blends.as_slice() else { panic!("{:?}", d.blends) };
    assert_eq!(chain.objects(&d.drawing).unwrap().iter().map(width).collect::<Vec<_>>(), [10, 20]);
    assert_eq!(d.drawing.left_out.linked_groups, 1);

    let d = with_effects(1500, &[], objects);
    assert!(d.blends.is_empty());
    assert_eq!(d.drawing.left_out.linked_groups, 2);
}

/// A shadow holds no object, so a blend beside it that the link table does not name joins the same
/// objects whether or not the read returns the shadow.
#[test]
fn a_blend_beside_a_shadow_reads_the_same_without_the_shadow() {
    let v = V(1500);
    let flat = ShadowSettings::flat(1300, [6.0, 3.0]);
    let blend = || synth::blend(v, 9, &[(3000, BlendSettings::even(4).record())]);
    let shadow = |s: ShadowSettings| synth::drop_shadow(v, 7, s.record());
    let (one, two) = (|| square(v, 1, 10.0, PLAIN), || square(v, 2, 20.0, PLAIN));
    let link: &[[u32; 3]] = &[[0xe0, 7, 1]];
    let unknown = ShadowSettings { kind: 5, ..flat };
    let cases = [
        ("a shadow after the blend", link, vec![one(), blend(), shadow(flat), two()], (1, 1)),
        ("a shadow before the blend", link, vec![one(), shadow(flat), blend(), two()], (1, 1)),
        ("a shadow without a link", &[], vec![one(), shadow(flat), blend(), two()], (1, 1)),
        ("a shadow whose object is not known", &[], vec![one(), blend(), shadow(flat), two()], (1, 0)),
        ("an unknown kind", link, vec![one(), blend(), shadow(unknown), two()], (0, 0)),
    ];
    for (what, links, objects, (joined, shadows)) in cases {
        let bytes = file(1500, vec![], vec![], links, objects);
        let effects = read_with_effects(&bytes, Limits::default()).unwrap();
        let blends = read_with_blends(&bytes, Limits::default()).unwrap();
        assert_eq!((effects.blends.len(), effects.shadows.len()), (joined, shadows), "{what}");
        assert_eq!(effects.drawing.left_out.linked_groups, 2 - joined - shadows, "{what}");
        assert_eq!(blends.blends, effects.blends, "{what}");
        assert!(blends.shadows.is_empty(), "{what}");
        assert_eq!(blends.drawing.left_out.linked_groups, 2 - joined, "{what}");
        assert_eq!(blends.drawing.warnings, [Warning::UnsupportedObjects], "{what}");
    }
}

/// The list of a blend whose settings cost more chunks to look up than the drawing walk.
fn costly_blend(v: V) -> Node {
    let mut own = vec![chunk(b"trfd", v.trfd(&[PLAIN]))];
    own.extend(vec![chunk(b"junk", vec![]); 96]);
    own.push(chunk(b"loda", v.loda(7, &[(3000, BlendSettings::even(4).record())])));
    list(b"lnkg", vec![list(b"lgob", own)])
}

/// A file of version 16 with the link table `links`, and a container that clips `clipped`.
fn clipped_file(links: &[[u32; 4]], clipped: Vec<Node>) -> Vec<u8> {
    let v = V(1600);
    let fill = chunk(b"fild", v.fill(1, &synth::color(5, [0, 0, 255, 0])));
    let mut doc = vec![synth::mcfg(v, 612.0, 792.0), list(b"filt", vec![fill]), synth::clpt(vec![(7, clipped)])];
    if !links.is_empty() {
        doc.push(synth::link_table(links));
    }
    let container = synth::object(v, 1, &[(30, v.rect(90.0, 90.0, 0.0)), synth::container(7)], None);
    let page = synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", vec![container])]);
    synth::file_of(1600, vec![list(b"doc ", doc), page])
}

/// The number of an object that a shadow looked up first costs its blend as much as without the
/// shadow.
#[test]
fn a_clipped_blend_and_shadow_of_one_object_read_at_the_same_chunk_limits() {
    let v = V(1600);
    let shadow = synth::drop_shadow(v, 8, ShadowSettings::flat(1300, [6.0, 3.0]).record());
    let objects = vec![square(v, 1, 10.0, PLAIN), shadow, synth::numbered(costly_blend(v), 9), square(v, 2, 20.0, PLAIN)];
    let bytes = clipped_file(&[[0xe0, 8, 1, 0], [0x10, 9, 1, 2]], objects);
    let (mut without, mut with) = (0, 0);
    for clipped_chunks in 0..=160 {
        let limits = Limits { clipped_chunks, ..Limits::default() };
        let blends = read_with_blends(&bytes, limits).unwrap().blends;
        let effects = read_with_effects(&bytes, limits).unwrap();
        assert_eq!(effects.blends, blends, "{clipped_chunks}");
        *(if blends.is_empty() { &mut without } else { &mut with }) += effects.shadows.len();
    }
    assert!(without > 0 && with > 0, "{without} {with}");
}

/// The link table that a shadow looked up first is checked again for the blend, once the drawing of
/// a vector pattern between them has taken from the chunk limit. A shadow after a blend that is
/// refused then is still read.
#[test]
fn a_blend_and_a_shadow_before_a_vector_pattern_read_at_the_same_chunk_limits() {
    let v = V(1500);
    let square_mark = cmx::square(&cmx::attrs(Some(1), None, false), 0, 0, 127_000);
    let mut children = vec![
        cmx::cont(b'4', 1e-7),
        cmx::page(&[cmx::begin_page(Some((2_540_000, 2_540_000))), cmx::begin_layer("Art", None), square_mark, cmx::end_layer(), cmx::end_page()]),
    ];
    children.extend(cmx::tables());
    let fills = vec![
        chunk(b"fild", v.fill(1, &synth::color(5, [0, 0, 255, 0]))),
        chunk(b"fild", v.vector_pattern(2, TILE, [-127_000, 127_000, 127_000, -127_000], false)),
    ];
    // Links of a kind that is not read make the table cost more than the drawing does.
    let mut links = vec![[0xe0, 8, 3, 0], [0x10, 9, 1, 2], [0xe0, 10, 5, 0]];
    links.extend([[0xd0, 20, 21, 0]; 61]);
    let shadow = |number| synth::drop_shadow(v, number, ShadowSettings::flat(1300, [6.0, 3.0]).record());
    let doc = vec![
        synth::mcfg(v, 612.0, 792.0),
        list(b"filt", fills),
        list(b"vect", vec![synth::vpat(9, &cmx::riff(&children))]),
        synth::link_table(&links),
    ];
    let patterned = synth::object(v, 1, &[(20, 2u32.to_le_bytes().to_vec()), (30, v.rect(30.0, 30.0, 0.0))], Some(PLAIN));
    let objects = vec![
        square(v, 3, 10.0, PLAIN),
        shadow(8),
        synth::numbered(patterned, 4),
        square(v, 1, 10.0, PLAIN),
        synth::blend(v, 9, &[(3000, BlendSettings::even(4).record())]),
        square(v, 2, 20.0, PLAIN),
        square(v, 5, 10.0, PLAIN),
        shadow(10),
    ];
    let bytes = synth::file_of(1500, vec![list(b"doc ", doc), synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", objects)])]);
    let (mut without, mut with) = (0, 0);
    for chunks in 0..=400 {
        let limits = Limits { chunks, ..Limits::default() };
        let (blends, effects) = match (read_with_blends(&bytes, limits), read_with_effects(&bytes, limits)) {
            (Ok(blends), Ok(effects)) => (blends.blends, effects),
            (blends, effects) => {
                assert_eq!(blends.err(), effects.err(), "{chunks}");
                continue;
            }
        };
        assert_eq!(effects.blends, blends, "{chunks}");
        assert!(matches!(effects.shadows.len(), 0 | 2), "{chunks}: {:?}", effects.shadows);
        *(if blends.is_empty() { &mut without } else { &mut with }) += effects.shadows.len();
    }
    assert!(without > 0 && with > 0, "{without} {with}");
}

#[test]
fn effects_read_a_clipped_blend_at_the_same_chunk_limit() {
    let v = V(1600);
    // Nothing is before the first one, so its settings are not looked up.
    let mut clipped = vec![costly_blend(v)];
    for n in 3..7 {
        clipped.push(square(v, n, 10.0, PLAIN));
        clipped.push(synth::drop_shadow(v, n + 10, ShadowSettings::flat(1300, [6.0, 3.0]).record()));
    }
    clipped.extend([square(v, 1, 10.0, PLAIN), costly_blend(v), square(v, 2, 20.0, PLAIN)]);
    let bytes = clipped_file(&[], clipped);
    let (limits, blends) = (0..=128)
        .find_map(|clipped_chunks| {
            let limits = Limits { clipped_chunks, ..Limits::default() };
            let d = read_with_blends(&bytes, limits).unwrap();
            (d.blends.len() == 1).then_some((limits, d.blends))
        })
        .expect("a blend in the clipped group");
    let d = read_with_effects(&bytes, limits).unwrap();
    assert_eq!(d.blends, blends, "{}", limits.clipped_chunks);
    assert_eq!(d.shadows.len(), 4);
}

const TILE: Tile = Tile { picture: 9, size: [70_556, 35_278], start: [0, 0], stagger: 0, flags: 4 };

/// A gray picture of 2 × 1 pixels, stored as a mask is.
fn gray(v: V) -> Node {
    synth::bmp(v, 9, &Bitmap { model: 99, bpp: 8, width: 2, height: 1, palette: vec![], rows: vec![vec![0, 255]] }, None)
}

/// A drawing of a rectangle of 20 × 10 points, moved and scaled to half, with `transparency`.
fn shaded(version: u16, pictures: Vec<Node>, transparency: (u32, Vec<u8>)) -> Vec<u8> {
    let v = V(version);
    let args = [(20, 1u32.to_le_bytes().to_vec()), (30, v.rect(20.0, 10.0, 0.0)), transparency];
    let rect = synth::object(v, 1, &args, Some([0.5, 0.0, 0.0, 0.5, 100.0, 50.0]));
    file::<3>(version, vec![v.bitmap_fill(2, TILE), v.tiles(3, TILE, None)], pictures, &[], vec![rect])
}

fn only_shape(d: &craft_cdr::Drawing) -> &Shape {
    let [Object::Shape(s)] = d.pages[0].layers[0].objects.as_slice() else { panic!("{:?}", d.pages) };
    s
}

/// The picture of a drawn shadow grades its shape between the two amounts, on the shape's own box.
/// The other reads show the shape opaque, with the warning.
#[test]
fn a_picture_grades_the_transparency_of_a_shape() {
    for version in [1300, 1600] {
        let v = V(version);
        let bytes = shaded(version, vec![gray(v)], synth::picture_transparency(50.0, 100.0, 9, 2));
        let d = read_with_effects(&bytes, Limits::default()).unwrap().drawing;
        assert!(d.warnings.is_empty(), "{version}: {:?}", d.warnings);
        let s = only_shape(&d);
        let OpacityPicture { raster, matrix, black, white, .. } = &**s.opacity_picture.as_ref().unwrap();
        assert_eq!((raster.width, raster.height, &raster.pixels), (2, 1, &Pixels::Gray(vec![0, 255])), "{version}");
        assert_eq!((*black, *white, s.opacity, s.blend), (0.0, 0.5, 1.0, Blend::Multiply), "{version}");
        let Geometry::Rect { w, h, .. } = s.geometry else { panic!("{s:?}") };
        let near = |p: Pt, x: f64, y: f64| {
            assert!((p.x - x).abs() < 0.01 && (p.y - y).abs() < 0.01, "{version}: {p:?} is not ({x}, {y})");
        };
        let top_left = matrix.apply(Pt { x: 0.0, y: 0.0 });
        let bottom_right = matrix.apply(Pt { x: f64::from(raster.width), y: f64::from(raster.height) });
        near(top_left, 0.0, h);
        near(bottom_right, w, 0.0);
        near(s.matrix.apply(top_left), 100.0, 55.0);
        near(s.matrix.apply(bottom_right), 110.0, 50.0);
        for d in [read(&bytes, Limits::default()).unwrap(), read_with_blends(&bytes, Limits::default()).unwrap().drawing] {
            let s = only_shape(&d);
            assert_eq!(
                (&d.warnings, s.opacity_picture.is_some(), s.opacity, s.blend),
                (&vec![Warning::Lenses], false, 1.0, Blend::Normal),
                "{version}"
            );
        }
    }
}

/// A picture the file does not hold, one in color and amounts out of range leave the shape opaque
/// with the warning.
#[test]
fn a_transparency_whose_picture_is_not_read_is_named() {
    let v = V(1600);
    let good = || synth::picture_transparency(50.0, 100.0, 9, 2);
    let red = synth::bmp(v, 9, &Bitmap { model: 1, bpp: 24, width: 1, height: 1, palette: vec![], rows: vec![vec![0, 0, 255]] }, None);
    let cases = [
        ("no picture", vec![], good()),
        ("a color picture", vec![red], good()),
        ("a uniform fill", vec![gray(v)], synth::picture_transparency(50.0, 100.0, 9, 1)),
        ("a uniform fill with black out of range", vec![gray(v)], synth::picture_transparency(50.0, 101.0, 9, 1)),
        ("a texture fill", vec![gray(v)], synth::picture_transparency(50.0, 100.0, 9, 3)),
        ("a fill the file does not hold", vec![gray(v)], synth::picture_transparency(50.0, 100.0, 9, 8)),
        ("more than clear", vec![gray(v)], synth::picture_transparency(50.0, 101.0, 9, 2)),
        ("a merge mode not read", vec![gray(v)], synth::picture_transparency(50.0, 100.0, 1, 2)),
    ];
    for (what, pictures, transparency) in cases {
        let d = read_with_effects(&shaded(1600, pictures, transparency), Limits::default()).unwrap().drawing;
        let s = only_shape(&d);
        assert!(s.opacity_picture.is_none() && s.opacity_mask.is_none(), "{what}");
        assert!(d.warnings.contains(&Warning::Lenses), "{what}: {:?}", d.warnings);
        assert_eq!((s.opacity, s.blend), (1.0, Blend::Normal), "{what}");
    }
}

/// The writers name the picture as something they do not write.
#[test]
fn the_writers_do_not_drop_a_picture_transparency_in_silence() {
    let bytes = shaded(1600, vec![gray(V(1600))], synth::picture_transparency(50.0, 100.0, 0, 2));
    let d = read_with_effects(&bytes, Limits::default()).unwrap().drawing;
    assert_eq!(write(&d, Limits::default()), Err(WriteError::Unwritable("graded transparency")));
    assert!(write_cmx(&d, Limits::default()).unwrap().left_out);
}

/// A color bitmap fill whose record holds the tile itself shows its picture.
#[test]
fn a_color_bitmap_fill_whose_record_holds_the_tile_reads_as_tiles() {
    let v = V(1600);
    let rect = synth::object(v, 1, &[(20, 2u32.to_le_bytes().to_vec()), (30, v.rect(20.0, 10.0, 0.0))], None);
    let d = read(&file::<3>(1600, vec![v.bitmap_fill(2, TILE)], vec![gray(v)], &[], vec![rect]), Limits::default()).unwrap();
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    assert_eq!(only_shape(&d).tiles.as_ref().unwrap().raster.pixels, Pixels::Gray(vec![0, 255]));
    // The tile's width and height also look like the header of a complete record.
    let narrow = Tile { size: [1300, 20], ..TILE };
    let rect = synth::object(v, 1, &[(20, 2u32.to_le_bytes().to_vec()), (30, v.rect(20.0, 10.0, 0.0))], None);
    let d = read(&file::<3>(1600, vec![v.bitmap_fill(2, narrow)], vec![gray(v)], &[], vec![rect]), Limits::default()).unwrap();
    assert!(only_shape(&d).tiles.is_some());
}

#[test]
fn a_direct_bitmap_record_with_an_overlong_length_is_damaged() {
    let v = V(1600);
    let mut fill = v.bitmap_fill(2, TILE);
    let tile_length_at = 4 + 8 + 2 + 8 + 16 + 4;
    fill.truncate(tile_length_at + 4 + 36);
    let outer_length = (fill.len() - 12) as u32;
    fill[8..12].copy_from_slice(&outer_length.to_le_bytes());
    fill[tile_length_at..tile_length_at + 4].copy_from_slice(&37u32.to_le_bytes());
    let rect = synth::object(v, 1, &[(20, 2u32.to_le_bytes().to_vec()), (30, v.rect(20.0, 10.0, 0.0))], None);
    let d = read(&file::<3>(1600, vec![fill], vec![gray(v)], &[], vec![rect]), Limits::default()).unwrap();
    assert_eq!(d.warnings, [Warning::Damaged]);
    assert!(only_shape(&d).tiles.is_none());
}
