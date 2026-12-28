//! Blends: the objects they run between, their settings and their path.

use std::sync::Arc;

use craft_cdr::model::{BlendColors, BlendLayer, BlendSteps, Blended, Drawing, Flags, Geometry, LeftOut, Object};
use craft_cdr::synth::{self, BlendSettings, Node, V, chunk, list};
use craft_cdr::{Limits, Warning, read, read_with_blends, read_with_blends_from};

use crate::ranges::ranged;

/// A file whose link table holds `links`, whose `LIST clpt` holds `clips` and whose page holds
/// `objects`.
fn file(version: u16, links: &[[u32; 5]], clips: Vec<(u32, Vec<Node>)>, objects: Vec<Node>) -> Vec<u8> {
    file_with_link_table(version, (!links.is_empty()).then(|| synth::link_table(links)), clips, objects)
}

fn file_with_link_table(version: u16, links: Option<Node>, clips: Vec<(u32, Vec<Node>)>, objects: Vec<Node>) -> Vec<u8> {
    let v = V(version);
    let mut doc =
        vec![synth::mcfg(v, 612.0, 792.0), list(b"filt", vec![chunk(b"fild", v.fill(1, &synth::color(5, [0, 0, 255, 0])))]), synth::clpt(clips)];
    doc.extend(links);
    let page = synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", objects)]);
    synth::file_of(version, vec![list(b"doc ", doc), page])
}

fn read_file(version: u16, links: &[[u32; 5]], objects: Vec<Node>) -> Blended {
    let file = file(version, links, Vec::new(), objects);
    let blended = read_with_blends(&file, Limits::default()).unwrap();
    assert_eq!(ranged(&file, Limits::default(), read_with_blends_from).unwrap(), blended);
    blended
}

/// A filled square of `w` points numbered `number`, at (`w`, 0).
fn square(v: V, number: u32, w: f64) -> Node {
    square_with(v, number, w, &[])
}

fn square_with(v: V, number: u32, w: f64, extra: &[(u32, Vec<u8>)]) -> Node {
    let mut args = vec![(20, 1u32.to_le_bytes().to_vec()), (30, v.rect(w, w, 0.0))];
    args.extend(extra.iter().cloned());
    synth::numbered(synth::object(v, 1, &args, Some([1.0, 0.0, 0.0, 1.0, w, 0.0])), number)
}

/// An object of a type the reader does not know.
fn unread(v: V) -> Node {
    synth::object(v, 0x31, &[(30, vec![0; 8])], None)
}

fn blend(v: V, number: u32, settings: BlendSettings) -> Node {
    synth::blend(v, number, &[(3000, settings.record())])
}

/// The width of a square.
fn width(o: &Object) -> i64 {
    let Object::Shape(s) = o else { panic!("{o:?}") };
    let Geometry::Rect { w, .. } = s.geometry else { panic!("{s:?}") };
    w.round() as i64
}

/// The objects of the only layer.
fn art(d: &Drawing) -> &[Object] {
    &d.pages[0].layers[0].objects
}

/// The widths of the squares a blend runs between, and its steps.
fn blended(d: &Blended, index: usize) -> (Vec<i64>, &[BlendSteps]) {
    let chain = &d.blends[index];
    (chain.objects(&d.drawing).unwrap().iter().map(width).collect(), &chain.steps)
}

/// The steps of a drawing that holds one blend.
fn only_steps(d: &Blended) -> &BlendSteps {
    let [chain] = d.blends.as_slice() else { panic!("{:?}", d.blends) };
    let [steps] = chain.steps.as_slice() else { panic!("{chain:?}") };
    steps
}

/// A drawing whose blend is left out keeps its squares, a count and the warning.
fn assert_left_out(d: &Blended, widths: &[i64], what: &str) {
    assert!(d.blends.is_empty(), "{what}");
    assert_eq!(art(&d.drawing).iter().map(width).collect::<Vec<_>>(), widths, "{what}");
    assert_eq!(d.drawing.left_out.linked_groups, 1, "{what}");
    assert_eq!(d.drawing.warnings, vec![Warning::UnsupportedObjects], "{what}");
}

/// A blend joins the object before it and the one after it, in file order, with or without an
/// entry in the link table, which may name them either way around.
#[test]
fn a_blend_joins_the_objects_around_it() {
    let tables: [&[[u32; 5]]; 3] = [&[], &[[0x10, 7, 1, 2, 0]], &[[0x40, 3, 4, 0, 0], [0x10, 7, 2, 1, 0]]];
    for version in [900, 1300, 1600, 2500] {
        let v = V(version);
        for links in tables {
            let objects = vec![square(v, 1, 10.0), blend(v, 7, BlendSettings::even(20)), square(v, 2, 30.0), square(v, 3, 50.0)];
            let d = read_file(version, links, objects);
            let [_, _, last] = art(&d.drawing) else { panic!("{version}: {:?}", art(&d.drawing)) };
            assert_eq!(blended(&d, 0), (vec![10, 30], &[BlendSteps::new(20)][..]), "{version} {links:?}");
            assert_eq!(width(last), 50, "{version}");
            assert_eq!((d.drawing.warnings, d.drawing.left_out), (vec![], LeftOut::default()), "{version}");
        }
    }
}

#[test]
fn a_link_table_that_is_not_whole_leaves_out_a_blend_it_does_not_name() {
    let v = V(1600);
    let table = |words: &[u32]| chunk(b"lnkt", words.iter().flat_map(|word| word.to_le_bytes()).collect());
    let cases = [
        ("no links", synth::link_table::<5>(&[]), true),
        ("another link", synth::link_table(&[[0x40, 3, 4, 0, 0]]), true),
        ("a short header", table(&[8, 1]), false),
        ("a table past the end", table(&[12, 1, 40]), false),
        ("no offsets", table(&[12, 1, 12]), false),
        ("an entry without its second object", table(&[32, 1, 12, 20, 32, 0x10, 7, 1]), false),
        // Two links stated, and an offset for the one that names the blend.
        ("the blend among the links read", table(&[32, 2, 12, 16, 0x10, 7, 1, 2]), true),
    ];
    for (what, links, joined) in cases {
        let objects = vec![square(v, 1, 10.0), blend(v, 7, BlendSettings::even(4)), square(v, 2, 30.0)];
        let bytes = file_with_link_table(v.0, Some(links), Vec::new(), objects);
        let d = read_with_blends(&bytes, Limits::default()).unwrap();
        if !joined {
            assert_left_out(&d, &[10, 30], what);
            continue;
        }
        assert_eq!(blended(&d, 0).0, [10, 30], "{what}");
        assert_eq!(only_steps(&d), &BlendSteps::new(4), "{what}");
        assert_eq!((d.drawing.warnings, d.drawing.left_out), (vec![], LeftOut::default()), "{what}");
    }
}

/// The blends read a link table in a data stream of its own without the bytes the drawing may
/// inflate, up to as many bytes again.
#[test]
fn a_link_table_takes_no_inflated_bytes_from_the_drawing() {
    let v = V(1700);
    for (links, joined) in [(1, true), (2000, false)] {
        let mut links = vec![[0xd0, 3, 4, 0, 0]; links];
        links[0] = [0x10, 7, 1, 2, 0];
        let objects = vec![square(v, 1, 10.0), blend(v, 7, BlendSettings::even(4)), square(v, 2, 30.0)];
        let body = [
            chunk(b"vrsn", v.0.to_le_bytes().to_vec()),
            list(b"doc ", vec![list(b"filt", vec![chunk(b"fild", v.fill(1, &synth::color(5, [0, 0, 255, 0])))])]),
            list(b"lnks", vec![synth::link_table(&links)]),
            synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", objects)]),
        ];
        let members = synth::package16_members(v.0, &body, true, &[]);
        let inflated = members.iter().filter(|m| m.name != "content/data/lnks.dat").map(|m| m.data.len()).sum();
        let (bytes, limits) = (synth::zip(&members, b""), Limits { inflated, ..Limits::default() });
        let plain = read(&bytes, limits).unwrap();
        assert_eq!(plain.warnings, [Warning::UnsupportedObjects]);
        let d = read_with_blends(&bytes, limits).unwrap();
        assert_eq!(d.drawing.pages, plain.pages);
        if joined {
            assert_eq!(blended(&d, 0).0, [10, 30]);
            assert_eq!(d.drawing.warnings, []);
        } else {
            assert!(d.blends.is_empty());
            assert_eq!(d.drawing.left_out, plain.left_out);
            assert!(d.drawing.warnings.contains(&Warning::TooDeep), "{:?}", d.drawing.warnings);
        }
    }
}

/// The link table that only the blends need may inflate to `blend_bytes`, whatever one member may hold.
#[test]
fn blends_past_their_own_inflated_bytes_are_left_out() {
    let v = V(1700);
    let body = [
        chunk(b"vrsn", v.0.to_le_bytes().to_vec()),
        list(b"doc ", vec![list(b"filt", vec![chunk(b"fild", v.fill(1, &synth::color(5, [0, 0, 255, 0])))])]),
        list(b"lnks", vec![synth::link_table(&[[0x10, 7, 1, 2, 0]])]),
        synth::page(
            false,
            vec![synth::layer(v, [0, 0, 0, 0x98], "L", vec![square(v, 1, 10.0), blend(v, 7, BlendSettings::even(4)), square(v, 2, 30.0)])],
        ),
    ];
    let members = synth::package16_members(v.0, &body, true, &[]);
    let links = members.iter().find(|m| m.name == "content/data/lnks.dat").unwrap().data.len();
    let bytes = synth::zip(&members, b"");
    let plain = read(&bytes, Limits::default()).unwrap();
    for (blend_bytes, joined) in [(links, true), (links - 1, false)] {
        let limits = Limits { blend_bytes, ..Limits::default() };
        assert_eq!(read(&bytes, limits).unwrap(), plain);
        let d = read_with_blends(&bytes, limits).unwrap();
        assert_eq!(d.drawing.pages, plain.pages);
        assert_eq!(d.blends.len(), usize::from(joined), "{blend_bytes}");
        assert_eq!(d.drawing.warnings.contains(&Warning::TooDeep), !joined, "{:?}", d.drawing.warnings);
    }
}

#[test]
fn only_a_blend_charges_link_entries_to_the_chunk_limit() {
    let v = V(1600);
    let mut links = [[0x40, 3, 4, 0, 0]; 64];
    links[0] = [0x10, 7, 1, 2, 0];
    let objects = || vec![square(v, 1, 10.0), square(v, 2, 30.0), square(v, 3, 50.0)];
    let limits = Limits { chunks: links.len(), ..Limits::default() };
    let plain = read(&file(1600, &links, Vec::new(), objects()), limits).unwrap();
    assert_eq!(plain, read_file(1600, &[], objects()).drawing);

    let mut with_blends = objects();
    with_blends.insert(2, blend(v, 8, BlendSettings::even(6)));
    with_blends.insert(1, blend(v, 7, BlendSettings::even(4)));
    let bytes = file(1600, &links, Vec::new(), with_blends);
    let full = read_with_blends(&bytes, Limits::default()).unwrap();
    assert_eq!(blended(&full, 0).0, [10, 30, 50]);

    let limited = read_with_blends(&bytes, limits).unwrap();
    assert!(limited.blends.is_empty());
    assert_eq!(art(&limited.drawing), art(&plain));
    let left_out = LeftOut { linked_groups: 2, ..LeftOut::default() };
    assert_eq!(limited.drawing.left_out, left_out);
    assert!(limited.drawing.warnings.contains(&Warning::TooDeep), "{:?}", limited.drawing.warnings);

    let ordinary = read(&bytes, limits).unwrap();
    assert_eq!(ordinary.pages, full.drawing.pages);
    assert_eq!(ordinary.left_out, left_out);
    assert_eq!(ordinary.warnings, [Warning::UnsupportedObjects]);
    assert_eq!(full.drawing.left_out, LeftOut::default());
    assert!(full.drawing.warnings.is_empty());
}

#[test]
fn versions_1_and_2_return_no_blend_chains() {
    for marker in *b"elm" {
        let bytes = synth::wl_sample(marker);
        let d = read_with_blends(&bytes, Limits::default()).unwrap();
        assert!(d.blends.is_empty());
        assert_eq!(d.drawing, read(&bytes, Limits::default()).unwrap());
    }
}

/// An object that ends one blend and starts the next is in one chain with both, and a group can
/// be an end.
#[test]
fn blends_that_share_an_object_are_one_chain() {
    let v = V(1600);
    let group = synth::numbered(list(b"grp ", vec![chunk(b"flgs", vec![0, 0, 0, 0x10]), square(v, 9, 90.0)]), 3);
    let objects = vec![square(v, 1, 10.0), blend(v, 7, BlendSettings::even(5)), square(v, 2, 30.0), blend(v, 8, BlendSettings::even(6)), group];
    let tables: [&[[u32; 5]]; 2] = [&[], &[[0x10, 7, 1, 2, 0], [0x10, 8, 2, 3, 0]]];
    for links in tables {
        let d = read_file(1600, links, objects.clone());
        let [chain] = d.blends.as_slice() else { panic!("{:?}", d.blends) };
        let objects = chain.objects(&d.drawing).unwrap();
        assert_eq!(objects, art(&d.drawing));
        assert!(matches!(objects, [Object::Shape(_), Object::Shape(_), Object::Group { .. }]), "{objects:?}");
        assert_eq!(chain.steps.iter().map(|s| s.count).collect::<Vec<_>>(), [5, 6]);
        assert!(d.drawing.warnings.is_empty(), "{:?}", d.drawing.warnings);
    }
}

#[test]
fn a_chain_crosses_nested_flattened_lists() {
    let v = V(1600);
    let square = |n: u32| square(v, n, f64::from(n) * 10.0);
    let blend = |n: u32| blend(v, n + 10, BlendSettings::even(4));
    let gobj = |objects| list(b"gobj", objects);
    let objects = vec![
        square(9),
        square(1),
        blend(1),
        gobj(vec![gobj(vec![square(2)]), gobj(vec![blend(2), square(3), blend(3)])]),
        square(4),
        gobj(vec![blend(4), square(5)]),
        blend(5),
        square(6),
    ];
    let links: Vec<[u32; 5]> = (1..6).map(|n| [0x10, n + 10, n, n + 1, 0]).collect();
    for links in [&[][..], links.as_slice()] {
        let d = read_file(v.0, links, objects.clone());
        let [chain] = d.blends.as_slice() else { panic!("{:?}", d.blends) };
        assert_eq!(chain.objects(&d.drawing).unwrap(), &art(&d.drawing)[1..]);
        assert_eq!(blended(&d, 0).0, [10, 20, 30, 40, 50, 60]);
        assert_eq!(d.drawing.left_out, LeftOut::default());
        assert!(d.drawing.warnings.is_empty(), "{:?}", d.drawing.warnings);
    }
}

/// From version 23 the record holds the rotation, the accelerations and how the colors run, all
/// from the back object to the front one.
#[test]
fn the_settings_of_a_blend_are_read_from_version_23() {
    let v = V(2500);
    let steps = |s: BlendSettings| {
        let d = read_file(2500, &[], vec![square(v, 1, 10.0), blend(v, 7, s), square(v, 2, 30.0)]);
        (only_steps(&d).clone(), d.drawing.warnings)
    };
    // Accelerations of a half toward the front and a whole toward the back.
    let factors = (1.3_f64.powf(12.5), 1.3_f64.powf(-25.0));
    let (s, warnings) = steps(BlendSettings { steps: 3, flags: 0x812, rotation: -45.0, colors: factors.0, objects: factors.1 });
    assert!((s.color_acceleration - 0.5).abs() < 1e-9 && (s.object_acceleration + 1.0).abs() < 1e-9, "{s:?}");
    assert_eq!((s.count, s.rotation, s.turn_in_place, s.sizes_follow, s.colors), (3, -45.0, false, true, BlendColors::HuesFalling));
    assert!(warnings.is_empty(), "{warnings:?}");
    let (s, _) = steps(BlendSettings { flags: 0x782, ..BlendSettings::even(3) });
    assert_eq!((s.turn_in_place, s.colors), (true, BlendColors::HuesRising));
    // A factor of 1 is even, and one of 0 was not set.
    for factor in [1.0, 0.0] {
        let (s, warnings) = steps(BlendSettings { colors: factor, objects: factor, ..BlendSettings::even(3) });
        assert_eq!((s, warnings), (BlendSteps::new(3), vec![]), "{factor}");
    }
}

/// A blend with settings the reader does not know keeps its steps and the ones it knows, with the
/// warning.
#[test]
fn settings_that_are_not_read_give_a_warning() {
    let even = BlendSettings::even(4);
    let turned = BlendSettings { rotation: 90.0, ..even };
    let turned_steps = {
        let mut s = BlendSteps::new(4);
        s.rotation = 90.0;
        s
    };
    let cases = [
        // Versions before 23, whose fields no source gives.
        (1600, turned.record(), BlendSteps::new(4)),
        (1600, BlendSettings { flags: 0x782, ..even }.record(), BlendSteps::new(4)),
        (2500, BlendSettings { flags: 0x1780, ..turned }.record(), turned_steps.clone()),
        (2500, BlendSettings { colors: -1.0, ..turned }.record(), turned_steps.clone()),
        (2500, BlendSettings { objects: f64::NAN, ..turned }.record(), turned_steps),
        // A record that ends before its settings do.
        (2500, turned.record()[..71].to_vec(), BlendSteps::new(4)),
    ];
    for (i, (version, record, want)) in cases.into_iter().enumerate() {
        let v = V(version);
        let d = read_file(version, &[], vec![square(v, 1, 10.0), synth::blend(v, 7, &[(3000, record)]), square(v, 2, 30.0)]);
        assert_eq!(only_steps(&d), &want, "{i}");
        assert_eq!((d.drawing.warnings, d.drawing.left_out), (vec![Warning::UnsupportedObjects], LeftOut::default()), "{i}");
    }
}

#[test]
fn partial_legacy_blend_flags_keep_the_step_count_and_warn() {
    for version in [900, 2200] {
        let v = V(version);
        for len in 45..=47 {
            let mut record = BlendSettings { flags: 1, ..BlendSettings::even(4) }.record();
            record.truncate(len);
            let d = read_file(version, &[], vec![square(v, 1, 10.0), synth::blend(v, 7, &[(3000, record)]), square(v, 2, 30.0)]);
            assert_eq!(only_steps(&d), &BlendSteps::new(4), "{version} {len}");
            assert_eq!((d.drawing.warnings, d.drawing.left_out), (vec![Warning::UnsupportedObjects], LeftOut::default()), "{version} {len}");
        }
    }
}

/// A linked group of the blend type whose record is none of a blend joins nothing: one with a step
/// count no blend has, one without a record, one that is an object with a style and a number of its
/// own, and one of a version whose blends are not known. An empty style is a blend's.
#[test]
fn records_that_are_no_blend_are_left_out() {
    let style = |text: &str| (201, [[1u32.to_le_bytes(), (text.len() as u32).to_le_bytes()].concat(), text.bytes().collect()].concat());
    let number = (100, 5u32.to_le_bytes().to_vec());
    let record = |steps| (3000, BlendSettings::even(steps).record());
    let read_args = |version, args: &[(u32, Vec<u8>)]| {
        let v = V(version);
        read_file(version, &[], vec![square(v, 1, 10.0), synth::blend(v, 7, args), square(v, 2, 30.0)])
    };
    let cases = [
        (1600, vec![record(0)]),
        (1600, vec![record(1000)]),
        (1600, vec![(3000, vec![4])]),
        (1600, vec![]),
        (1600, vec![record(4), number.clone(), style(r#"{"fill":{"type":"1"}}"#)]),
        (800, vec![record(4)]),
    ];
    for (version, args) in cases {
        assert_left_out(&read_args(version, &args), &[10, 30], &format!("{version} {args:?}"));
    }
    for args in [vec![record(4), number, style("{}")], vec![record(999), style(r#"{"fill":{"type":"1"}}"#)]] {
        let d = read_args(1600, &args);
        assert_eq!(blended(&d, 0).0, [10, 30], "{args:?}");
        assert!(d.drawing.warnings.is_empty(), "{args:?}: {:?}", d.drawing.warnings);
    }
}

/// A blend without an object on one side, or whose objects are not the ones the link table names,
/// is left out and the objects stay as they are.
#[test]
fn a_blend_without_its_objects_is_left_out() {
    let v = V(1600);
    let b = || blend(v, 7, BlendSettings::even(4));
    let (one, two) = (|| square(v, 1, 10.0), || square(v, 2, 30.0));
    let grouped = |o| list(b"grp ", vec![chunk(b"flgs", vec![0, 0, 0, 0x10]), o]);
    let cases = [
        ("no first", vec![], vec![b(), two()], vec![30]),
        ("no second", vec![], vec![one(), b()], vec![10]),
        ("another second", vec![[0x10, 7, 1, 5, 0]], vec![one(), b(), two()], vec![10, 30]),
        ("another first", vec![[0x10, 7, 5, 2, 0]], vec![one(), b(), two()], vec![10, 30]),
    ];
    for (what, links, objects, widths) in cases {
        assert_left_out(&read_file(1600, &links, objects), &widths, what);
    }
    // The object next to it is not read, so the blend does not run to the one after that, unless
    // the link table names that one.
    for objects in [vec![one(), unread(v), b(), two()], vec![one(), b(), list(b"gobj", vec![unread(v)]), two()]] {
        let d = read_file(1600, &[], objects.clone());
        assert_eq!(art(&d.drawing).iter().map(width).collect::<Vec<_>>(), [10, 30]);
        assert_eq!(d.drawing.left_out, LeftOut { linked_groups: 1, other: 1, ..LeftOut::default() });
        let d = read_file(1600, &[[0x10, 7, 1, 2, 0]], objects);
        assert_eq!(blended(&d, 0).0, [10, 30]);
        assert_eq!(d.drawing.left_out, LeftOut { other: 1, ..LeftOut::default() });
    }
    // A blend at the end of a group does not reach the object after the group.
    let d = read_file(1600, &[], vec![grouped(list(b"gobj", vec![one(), b()])), two()]);
    assert!(matches!(art(&d.drawing), [Object::Group { .. }, Object::Shape(_)]), "{:?}", art(&d.drawing));
    assert_eq!(d.drawing.left_out, LeftOut { linked_groups: 1, ..LeftOut::default() });
    // The second of two blends in a row has the objects the first one lacks.
    let d = read_file(1600, &[], vec![one(), b(), b(), two()]);
    assert_eq!(blended(&d, 0).0, [10, 30]);
    assert_eq!(d.drawing.left_out, LeftOut { linked_groups: 1, ..LeftOut::default() });
}

/// Where an object lost to damage lay is not known, so a blend that the link table does not name has
/// no objects in the list that lost it.
#[test]
fn a_lost_object_breaks_blend_adjacency() {
    // A list too short to say what it holds.
    let lost = || chunk(b"LIST", vec![0; 2]);
    // A file whose chunks are in place, and one whose chunks are in data streams.
    for version in [1500, 1600] {
        let v = V(version);
        let b = || blend(v, 7, BlendSettings::even(4));
        let (one, two) = (|| square(v, 1, 10.0), || square(v, 2, 30.0));
        let cases = [
            vec![one(), lost(), b(), two()],
            vec![one(), b(), lost(), two()],
            vec![one(), list(b"gobj", vec![lost()]), b(), two()],
            vec![list(b"gobj", vec![lost(), one(), b(), two()])],
            vec![lost(), one(), list(b"gobj", vec![b(), two()])],
            vec![lost(), list(b"gobj", vec![one(), b()]), two()],
        ];
        for (i, objects) in cases.into_iter().enumerate() {
            let d = read_file(version, &[], objects.clone());
            assert!(d.blends.is_empty(), "{version} {i}");
            assert_eq!(d.drawing.left_out.linked_groups, 1, "{version} {i}");
            assert!(d.drawing.warnings.contains(&Warning::Damaged), "{version} {i}: {:?}", d.drawing.warnings);
            let d = read_file(version, &[[0x10, 7, 1, 2, 0]], objects);
            assert_eq!(blended(&d, 0).0, [10, 30], "{version} {i}");
        }
    }
    let v = V(1600);
    let b = || blend(v, 7, BlendSettings::even(4));
    let (one, two) = (|| square(v, 1, 10.0), || square(v, 2, 30.0));
    // A list that lost nothing says which of its objects are next to each other.
    let d = read_file(1600, &[], vec![lost(), list(b"gobj", vec![one(), b(), two()])]);
    assert_eq!(blended(&d, 0).0, [10, 30]);
    // In a group, and in a blend's own list, which then is no group without objects.
    let grouped = list(b"grp ", vec![chunk(b"flgs", vec![0, 0, 0, 0x10]), one(), b(), two(), lost()]);
    assert!(read_file(1600, &[], vec![grouped]).blends.is_empty());
    for inside in [lost(), list(b"gobj", vec![list(b"gobj", vec![lost()])])] {
        let Node::List(form, mut kids) = b() else { panic!("not a list") };
        kids.push(inside);
        let d = read_file(1600, &[[0x10, 7, 1, 2, 0]], vec![one(), list(&form, kids), two()]);
        assert!(d.blends.is_empty());
        assert_eq!(d.drawing.left_out.linked_groups, 1);
    }
}

/// The path of a blend may be in a data stream that the drawing has no bytes left to inflate.
#[test]
fn a_blend_reads_the_path_of_a_page_that_the_drawing_could_not() {
    let v = V(1700);
    let page = |objects| synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", objects)]);
    let body = [
        chunk(b"vrsn", v.0.to_le_bytes().to_vec()),
        list(b"doc ", vec![synth::link_table(&[[0x20, 7, 1, 2, 5]])]),
        page(vec![square(v, 1, 10.0), blend(v, 7, BlendSettings::even(4)), square(v, 2, 30.0)]),
        page(vec![square(v, 5, 200.0)]),
    ];
    let members = synth::package16_members(v.0, &body, true, &[]);
    // All but the last page.
    let inflated = members.iter().rev().skip(1).map(|m| m.data.len()).sum();
    let d = read_with_blends(&synth::zip(&members, b""), Limits { inflated, ..Limits::default() }).unwrap();
    assert!(d.drawing.pages[1].layers[0].objects.is_empty());
    let path = only_steps(&d).path.as_ref().unwrap();
    assert!(matches!(path.geometry, Geometry::Rect { w, .. } if w > 150.0), "{path:?}");
}

#[test]
fn an_empty_group_breaks_blend_adjacency() {
    let v = V(1600);
    let b = || blend(v, 7, BlendSettings::even(4));
    let mut guide = vec![0; 12];
    guide.extend(v.angle(90.0));
    guide.extend(v.coord(36.0));
    guide.extend(v.coord(0.0));
    let guide = synth::object(v, 0x16, &[(16000, guide)], None);
    for at in [1, 2] {
        let mut objects = vec![square(v, 1, 10.0), b(), square(v, 2, 30.0)];
        objects.insert(at, list(b"grp ", vec![guide.clone()]));
        let d = read_file(1600, &[], objects.clone());
        assert_left_out(&d, &[10, 30], &format!("group at {at}"));
        assert_eq!(d.drawing.pages[0].layers[0].guides.len(), 1);
        let d = read_file(1600, &[[0x10, 7, 1, 2, 0]], objects);
        assert_eq!(blended(&d, 0).0, [10, 30]);

        let mut objects = vec![square(v, 1, 10.0), b(), square(v, 2, 30.0)];
        objects.insert(at, list(b"gobj", vec![]));
        let d = read_file(1600, &[], objects);
        assert_eq!(blended(&d, 0).0, [10, 30]);
    }
}

/// A blend along a path carries that object's shape and place, and the object stays in the
/// drawing. Blends along one path share it.
#[test]
fn a_blend_follows_the_path_the_link_table_names() {
    let v = V(1600);
    let even = BlendSettings::even(4);
    let line = || square(v, 5, 200.0);
    let links = [[0x20, 7, 1, 2, 5], [0x20, 8, 3, 4, 5]];
    let objects = vec![square(v, 1, 10.0), blend(v, 7, even), square(v, 2, 30.0), square(v, 3, 40.0), blend(v, 8, even), square(v, 4, 50.0), line()];
    let d = read_file(1600, &links, objects);
    let [_, _, _, _, Object::Shape(own)] = art(&d.drawing) else { panic!("{:?}", art(&d.drawing)) };
    let [first, second] = d.blends.as_slice() else { panic!("{:?}", d.blends) };
    let first = first.steps[0].path.as_ref().unwrap();
    let second = second.steps[0].path.as_ref().unwrap();
    assert_eq!((&first.geometry, first.matrix), (&own.geometry, own.matrix));
    assert!(Arc::ptr_eq(first, second));
    // How the steps are spread along the path is not read.
    assert_eq!((d.drawing.warnings, d.drawing.left_out), (vec![Warning::UnsupportedObjects], LeftOut::default()));

    // A path that the file does not hold, and one that is no shape.
    for other in [square(v, 6, 200.0), synth::numbered(unread(v), 5)] {
        let d = read_file(1600, &links, vec![square(v, 1, 10.0), blend(v, 7, even), square(v, 2, 30.0), other]);
        assert_eq!(blended(&d, 0).1, [BlendSteps::new(4)]);
        assert_eq!(d.drawing.warnings, vec![Warning::UnsupportedObjects]);
    }
    // An object of a linked group is not the path, even when it is the first with the number.
    let inside = synth::linked_group(v, 15, None, None, vec![square(v, 5, 100.0)]);
    let d = read_file(1600, &links, vec![square(v, 1, 10.0), blend(v, 7, even), square(v, 2, 30.0), inside.clone(), line()]);
    let path = blended(&d, 0).1[0].path.as_ref().unwrap();
    assert!(matches!(path.geometry, Geometry::Rect { w, .. } if w > 150.0), "{path:?}");
    let d = read_file(1600, &links, vec![square(v, 1, 10.0), blend(v, 7, even), square(v, 2, 30.0), inside]);
    assert_eq!(blended(&d, 0).1, [BlendSteps::new(4)]);
    // A path object of a version that has none is left out, and counts once.
    let v = V(900);
    let other = synth::numbered(synth::object(v, 0x25, &[(30, vec![0; 8])], None), 5);
    let d = read_file(900, &links, vec![square(v, 1, 10.0), blend(v, 7, even), square(v, 2, 30.0), other]);
    assert!(blended(&d, 0).1[0].path.is_none());
    assert_eq!(d.drawing.left_out, LeftOut { other: 1, ..LeftOut::default() });
}

/// A path whose transform is past the depth limit has no place, so the blend has no path.
#[test]
fn a_blend_path_without_its_transform_is_left_out() {
    let v = V(1600);
    let objects = vec![square(v, 1, 10.0), blend(v, 7, BlendSettings::even(4)), square(v, 2, 30.0), square(v, 5, 200.0)];
    let bytes = file(1600, &[[0x20, 7, 1, 2, 5]], Vec::new(), objects);
    // A page, its `gobj` list, a layer, an object, its `lgob` list and the `trfl` list in it.
    for (depth, has_path) in [(6, true), (5, false)] {
        let d = read_with_blends(&bytes, Limits { depth, ..Limits::default() }).unwrap();
        assert_eq!(blended(&d, 0).0, [10, 30], "{depth}");
        assert_eq!(only_steps(&d).path.is_some(), has_path, "{depth}");
    }
}

/// The path of a blend in a clipped group may be in that group too.
#[test]
fn a_clipped_blend_follows_a_path_beside_it() {
    let v = V(1600);
    let clipped = vec![square(v, 1, 10.0), blend(v, 7, BlendSettings::even(4)), square(v, 2, 30.0), square(v, 5, 200.0)];
    let container = square_with(v, 3, 90.0, &[synth::container(0x77)]);
    let bytes = file(1600, &[[0x20, 7, 1, 2, 5]], vec![(0x77, clipped)], vec![square(v, 6, 80.0), container]);
    let d = read_with_blends(&bytes, Limits::default()).unwrap();
    let [Object::Shape(_), Object::Clip { objects, .. }] = art(&d.drawing) else { panic!("{:?}", art(&d.drawing)) };
    assert_eq!(d.blends[0].parents, [1]);
    let [_, _, Object::Shape(own)] = objects.as_slice() else { panic!("{objects:?}") };
    let path = only_steps(&d).path.as_ref().unwrap();
    let (widths, _) = blended(&d, 0);
    assert_eq!(widths, [10, 30]);
    assert_eq!((&path.geometry, path.matrix), (&own.geometry, own.matrix));
}

/// The points of a blend's path count apart from those of the curve itself, which takes no more of
/// the limit than without the blend. A path past the limit leaves the blend without one.
#[test]
fn a_blend_path_takes_no_points_from_the_curves() {
    let v = V(1600);
    let points = [(0.0, 0.0, 0x04), (50.0, 0.0, 0x44), (50.0, 50.0, 0x44)];
    let numbered_curve = |n| synth::numbered(synth::object(v, 3, &[(30, v.points(&points))], None), n);
    let curve = numbered_curve(5);
    let bytes =
        file(1600, &[[0x20, 7, 1, 2, 5]], Vec::new(), vec![square(v, 1, 10.0), blend(v, 7, BlendSettings::even(4)), square(v, 2, 30.0), curve]);
    let read_within = |coordinates| read_with_blends(&bytes, Limits { coordinates, ..Limits::default() }).unwrap();
    let d = read_within(points.len());
    assert_eq!(art(&d.drawing).len(), 3);
    assert!(only_steps(&d).path.is_some());
    assert_eq!(d.drawing.warnings, vec![Warning::UnsupportedObjects]);
    let d = read_within(points.len() - 1);
    assert!(d.drawing.warnings.contains(&Warning::TooDeep), "{:?}", d.drawing.warnings);
    assert_eq!(blended(&d, 0).1, [BlendSteps::new(4)]);

    // The path of a blend that is left out takes no points from the path of the next blend.
    let even = BlendSettings::even(4);
    let links = [[0x20, 7, 1, 9, 5], [0x20, 8, 3, 4, 6]];
    let mut objects = vec![square(v, 1, 10.0), blend(v, 7, even), square(v, 2, 30.0)];
    objects.extend([square(v, 3, 40.0), blend(v, 8, even), square(v, 4, 50.0), numbered_curve(5), numbered_curve(6)]);
    let d = read_with_blends(&file(1600, &links, Vec::new(), objects), Limits { coordinates: points.len(), ..Limits::default() }).unwrap();
    assert!(blended(&d, 0).1[0].path.is_some());
    assert_eq!(d.drawing.left_out.linked_groups, 1);

    // Nor does that of a blend whose layer is not kept.
    let links = [[0x20, 7, 1, 2, 5], [0x20, 8, 3, 4, 6]];
    let grid = vec![square(v, 1, 10.0), blend(v, 7, even), square(v, 2, 30.0), numbered_curve(5)];
    let kept = vec![square(v, 3, 40.0), blend(v, 8, even), square(v, 4, 50.0), numbered_curve(6)];
    let nodes = vec![
        list(b"doc ", vec![synth::link_table(&links)]),
        synth::page(true, vec![synth::layer_of_type(v, [0, 0, 0, 0x98], 11, "Grid", grid)]),
        synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", kept)]),
    ];
    let d = read_with_blends(&synth::file_of(1600, nodes), Limits { coordinates: points.len(), ..Limits::default() }).unwrap();
    assert!(only_steps(&d).path.is_some());
}

/// A linked group around a blend places its objects, and leaves it without the path, which it
/// does not place.
#[test]
fn a_blend_in_a_linked_group_is_placed_with_it() {
    let v = V(1600);
    let even = BlendSettings::even(4);
    let kids = vec![square(v, 1, 10.0), blend(v, 7, even), square(v, 2, 30.0)];
    let around = synth::linked_group(v, 28, Some([1.0, 0.0, 0.0, 1.0, 100.0, 0.0]), None, kids);
    let d = read_file(1600, &[[0x20, 7, 1, 2, 5]], vec![around, square(v, 5, 200.0)]);
    let [Object::Group { objects, .. }, Object::Shape(_)] = art(&d.drawing) else { panic!("{:?}", art(&d.drawing)) };
    let [chain] = d.blends.as_slice() else { panic!("{:?}", d.blends) };
    assert_eq!(chain.objects(&d.drawing).unwrap(), objects.as_slice());
    let x: Vec<i64> = objects.iter().map(|o| if let Object::Shape(s) = o { s.matrix.0[4].round() as i64 } else { 0 }).collect();
    assert_eq!(x, [110, 130]);
    assert!(chain.steps[0].path.is_none());
}

/// The steps take the flags of the blend's own group. A clipped group's flags are added to the
/// objects and the steps of a blend in it.
#[test]
fn hidden_blends_and_clipped_ones_keep_their_flags() {
    let v = V(1600);
    let hidden = Flags { hidden: true, locked: false };
    let kids = |b| vec![square(v, 1, 10.0), b, square(v, 2, 30.0)];
    let even = || blend(v, 7, BlendSettings::even(4));
    let d = read_file(1600, &[], kids(synth::flagged(even(), [0, 1, 0, 0x18])));
    assert_eq!(only_steps(&d).flags, hidden);
    assert!(matches!(&art(&d.drawing)[0], Object::Shape(s) if s.flags == Flags::default()));

    let container = square_with(v, 3, 90.0, &[synth::container(0x77)]);
    let mut clipped = kids(even());
    clipped.insert(0, chunk(b"flgs", vec![0, 1, 0, 0x10]));
    let bytes = file(1600, &[[0x10, 7, 1, 2, 0]], vec![(0x77, clipped)], vec![container]);
    let d = read_with_blends(&bytes, Limits::default()).unwrap();
    let [Object::Clip { objects, .. }] = art(&d.drawing) else { panic!("{:?}", art(&d.drawing)) };
    let [chain] = d.blends.as_slice() else { panic!("{:?}", d.blends) };
    assert_eq!(chain.objects(&d.drawing).unwrap(), objects.as_slice());
    assert_eq!(chain.steps[0].flags, hidden);
    assert!(objects.iter().all(|o| matches!(o, Object::Shape(s) if s.flags == hidden)), "{objects:?}");
    assert_eq!((d.drawing.warnings, d.drawing.left_out), (vec![], LeftOut::default()));
}

#[test]
fn chains_point_into_nested_groups() {
    let v = V(1600);
    let inside =
        list(b"grp ", vec![square(v, 2, 70.0), list(b"gobj", vec![square(v, 3, 10.0), blend(v, 7, BlendSettings::even(4)), square(v, 4, 30.0)])]);
    let outside = list(b"grp ", vec![square(v, 1, 60.0), inside]);
    let d = read_file(1600, &[], vec![square(v, 5, 90.0), outside]);
    let [chain] = d.blends.as_slice() else { panic!("{:?}", d.blends) };
    assert_eq!(chain.parents, [1, 1]);
    assert_eq!(chain.first, 1);
    assert_eq!(blended(&d, 0).0, [10, 30]);

    let mut missing = d.drawing.clone();
    let Object::Group { objects, .. } = &mut missing.pages[0].layers[0].objects[1] else { panic!() };
    let Object::Group { objects, .. } = &mut objects[1] else { panic!() };
    objects.pop();
    assert!(chain.objects(&missing).is_none());
    missing.pages[0].layers[0].objects.clear();
    assert!(chain.objects(&missing).is_none());
}

#[test]
fn chains_follow_retained_master_layers() {
    let v = V(1600);
    let kids = || vec![square(v, 1, 10.0), blend(v, 7, BlendSettings::even(4)), square(v, 2, 30.0)];
    let master = synth::page(
        true,
        vec![
            synth::layer(v, [0, 0, 0, 0x98], "Empty", vec![]),
            synth::layer_of_type(v, [0, 0, 0, 0x98], 11, "Grid", kids()),
            synth::layer(v, [0, 0, 0, 0x98], "Master", kids()),
        ],
    );
    // The fill that the squares name.
    let doc = list(b"doc ", vec![list(b"filt", vec![chunk(b"fild", v.fill(1, &synth::color(5, [0, 0, 255, 0])))])]);
    for (pages, location) in [
        (vec![doc.clone(), master.clone(), synth::page(false, vec![])], BlendLayer::Master(0)),
        (vec![doc, master], BlendLayer::Page { page: 0, layer: 0 }),
    ] {
        let bytes = synth::file_of(v.0, pages);
        let d = read_with_blends(&bytes, Limits::default()).unwrap();
        let [chain] = d.blends.as_slice() else { panic!("{:?}", d.blends) };
        assert_eq!(chain.layer, location);
        assert_eq!(blended(&d, 0).0, [10, 30]);
        // The blend of the grid layer, which is not kept.
        assert_eq!(d.drawing.left_out, LeftOut { linked_groups: 1, ..LeftOut::default() });
        assert_eq!(d.drawing.warnings, vec![Warning::UnsupportedObjects]);
    }
}

#[test]
fn a_chain_survives_a_group_dissolved_at_the_object_limit() {
    let v = V(1600);
    let group =
        list(b"grp ", vec![chunk(b"flgs", vec![0x10, 1, 0, 0x10]), square(v, 1, 10.0), blend(v, 7, BlendSettings::even(4)), square(v, 2, 30.0)]);
    let bytes = file(1600, &[], Vec::new(), vec![square(v, 3, 50.0), group]);
    let limits = Limits { objects: 3, ..Limits::default() };
    let d = read_with_blends(&bytes, limits).unwrap();
    let [chain] = d.blends.as_slice() else { panic!("{:?}", d.blends) };
    let objects = chain.objects(&d.drawing).unwrap();
    assert!(chain.parents.is_empty());
    assert_eq!(chain.first, 1);
    assert_eq!(objects, &art(&d.drawing)[1..]);
    assert_eq!(blended(&d, 0).0, [10, 30]);
    let flags = Flags { hidden: true, locked: true };
    assert!(objects.iter().all(|o| matches!(o, Object::Shape(s) if s.flags == flags)));
    assert_eq!(only_steps(&d).flags, flags);
    assert_eq!(d.drawing.left_out, LeftOut::default());
    assert!(d.drawing.warnings.contains(&Warning::TooDeep));
    assert_eq!(read(&bytes, limits).unwrap().pages, d.drawing.pages);
}

#[test]
fn the_objects_of_a_blend_need_only_lie_inside_the_linked_groups_box() {
    let v = V(1600);
    let square_at = |number, x| {
        let args = [(30, v.rect(100.0, 100.0, 0.0))];
        synth::numbered(synth::object(v, 1, &args, Some([1.0, 0.0, 0.0, 1.0, x, 0.0])), number)
    };
    let kids = vec![square_at(1, 450.0), blend(v, 7, BlendSettings::even(5)), square_at(2, 600.0)];
    let group = synth::linked_group(v, 28, Some([3.0, 0.0, 0.0, 1.0, -1000.0, 0.0]), Some([0.0, 100.0, 1000.0, 0.0]), kids);
    let bytes = file(1600, &[], Vec::new(), vec![group]);
    let d = read_with_blends(&bytes, Limits::default()).unwrap();
    let objects = d.blends[0].objects(&d.drawing).unwrap();
    let [Object::Shape(first), Object::Shape(last)] = objects else { panic!("{objects:?}") };
    assert_eq!([first.matrix.0[4].round(), last.matrix.0[4].round()], [450.0, 600.0]);
    assert_eq!(d.drawing.pages, read(&bytes, Limits::default()).unwrap().pages);
}
