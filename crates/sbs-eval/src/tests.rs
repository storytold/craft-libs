//! Evaluation of small SBS documents made here, node by node, and of hostile ones.

use super::*;

/// A parameter element: `kind` is the constant tag suffix (`Float1`, `Float4`, `Int1`, `Bool`, `String`).
fn param(name: &str, kind: &str, v: &str) -> String {
    format!(r#"<parameter><name v="{name}"/><relativeTo v="0"/><paramValue><constantValue{kind} v="{v}"/></paramValue></parameter>"#)
}

fn connections(links: &[(&str, &str)]) -> String {
    let mut s = String::from("<connections>");
    for (slot, from) in links {
        s += &format!(r#"<connection><identifier v="{slot}"/><connRef v="{from}"/><connRefOutput v="{from}0"/></connection>"#);
    }
    s + "</connections>"
}

fn filter(uid: &str, name: &str, params: &[String], links: &[(&str, &str)]) -> String {
    format!(
        r#"<compNode><uid v="{uid}"/>{}<compImplementation><compFilter><filter v="{name}"/><parameters>{}</parameters></compFilter></compImplementation></compNode>"#,
        connections(links),
        params.concat()
    )
}

fn output(uid: &str, from: &str, output_uid: &str) -> String {
    format!(
        r#"<compNode><uid v="{uid}"/>{}<compImplementation><compOutputBridge><output v="{output_uid}"/></compOutputBridge></compImplementation></compNode>"#,
        connections(&[("inputNodeOutput", from)])
    )
}

/// A package with one graph of `nodes`, outputs `(uid, usage)`, `2^log2` pixels a side, and
/// `extra` beside the graph (resource groups).
fn package(log2: u32, outputs: &[(&str, &str)], nodes: &[String], extra: &str) -> Vec<u8> {
    let mut outs = String::from("<graphOutputs>");
    for (uid, usage) in outputs {
        outs += &format!(
            r#"<graphoutput><identifier v="{usage}"/><uid v="{uid}"/><usages><usage><components v="RGBA"/><name v="{usage}"/></usage></usages></graphoutput>"#
        );
    }
    outs += "</graphOutputs>";
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><package><identifier v="test"/><formatVersion v="1.1.0.202201"/><content><graph><identifier v="material"/><uid v="1"/><graphtype v="material"/><options><option><name v="defaultParentSize"/><value v="{log2}x{log2}"/></option></options>{outs}<compNodes>{}</compNodes></graph>{extra}</content></package>"#,
        nodes.concat()
    )
    .into_bytes()
}

fn resource_group(ident: &str, file: &str) -> String {
    format!(
        r#"<group><identifier v="Resources"/><content><resource><identifier v="{ident}"/><type v="bitmap"/><format v="png"/><filepath v=""/><source><externalcopy><filename v="{file}"/></externalcopy></source></resource></content></group>"#
    )
}

fn none() -> BTreeMap<String, Vec<u8>> {
    BTreeMap::new()
}

fn close(a: [f32; 4], b: [f32; 4], tol: f32) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() <= tol)
}

#[test]
fn a_uniform_colour_reaches_the_base_colour_at_the_graphs_size() {
    let doc = package(
        3,
        &[("90", "baseColor")],
        &[filter("10", "uniform", &[param("outputcolor", "Float4", "0.25 0.5 0.75 1")], &[]), output("11", "10", "90")],
        "",
    );
    let maps = evaluate(&doc, &none(), &Limits::default()).unwrap();
    let m = &maps[&Usage::BaseColor];
    assert_eq!((m.width, m.height, m.pixels.len()), (8, 8, 64), "defaultParentSize 3x3 is 8 pixels");
    assert!(m.pixels.iter().all(|p| close(*p, [0.25, 0.5, 0.75, 1.0], 1e-6)), "{:?}", m.pixels.first());
    // Grey uniform: the mean of the stored colour.
    let grey = package(
        2,
        &[("90", "roughness")],
        &[
            filter("10", "uniform", &[param("colorswitch", "Bool", "0"), param("outputcolor", "Float4", "0.3 0.6 0.9 1")], &[]),
            output("11", "10", "90"),
        ],
        "",
    );
    let r = &evaluate(&grey, &none(), &Limits::default()).unwrap()[&Usage::Roughness];
    assert!(close(r.pixels[0], [0.6, 0.6, 0.6, 1.0], 1e-5), "{:?}", r.pixels[0]);
}

#[test]
fn a_bitmap_through_inverting_levels_gives_its_inverse() {
    // A 4 × 4 grey ramp, stored as a 16-bit PNG in the archive's resources.
    let ramp: Vec<[f32; 4]> = (0..16).map(|i| i as f32 / 15.0).map(|v| [v, v, v, 1.0]).collect();
    let png = craft_material_graph::png::encode(4, 4, &ramp, 16);
    let mut res = BTreeMap::new();
    res.insert("resources/ramp.png".to_string(), png);
    let doc = package(
        2,
        &[("90", "roughness")],
        &[
            filter("10", "bitmap", &[param("bitmapresourcepath", "String", "pkg:///Resources/asset_1?dependency=1")], &[]),
            filter("20", "levels", &[param("leveloutlow", "Float1", "1"), param("levelouthigh", "Float1", "0")], &[("input1", "10")]),
            output("30", "20", "90"),
        ],
        &resource_group("asset_1", "resources/ramp.png"),
    );
    let m = &evaluate(&doc, &res, &Limits::default()).unwrap()[&Usage::Roughness];
    for (i, p) in m.pixels.iter().enumerate() {
        let want = 1.0 - i as f32 / 15.0;
        assert!((p[0] - want).abs() < 2e-3, "pixel {i}: {p:?} want {want}");
    }
}

#[test]
fn a_multiply_blend_multiplies_and_a_flat_height_makes_an_upright_normal() {
    let doc = package(
        2,
        &[("90", "baseColor"), ("91", "normal")],
        &[
            filter("10", "uniform", &[param("outputcolor", "Float4", "0.5 0.5 0.5 1")], &[]),
            filter("11", "uniform", &[param("outputcolor", "Float4", "0.4 0.2 0.8 1")], &[]),
            filter("12", "blend", &[param("blendingmode", "Int1", "3")], &[("source", "10"), ("destination", "11")]),
            filter("13", "uniform", &[param("colorswitch", "Bool", "0"), param("outputcolor", "Float1", "0.5")], &[]),
            filter("14", "normal", &[param("intensity", "Float1", "4")], &[("input1", "13")]),
            output("20", "12", "90"),
            output("21", "14", "91"),
        ],
        "",
    );
    let maps = evaluate(&doc, &none(), &Limits::default()).unwrap();
    assert!(close(maps[&Usage::BaseColor].pixels[0], [0.2, 0.1, 0.4, 1.0], 1e-4), "{:?}", maps[&Usage::BaseColor].pixels[0]);
    let n = maps[&Usage::Normal].pixels[5];
    assert!(close([n[0], n[1], n[2], 0.0], [0.5, 0.5, 1.0, 0.0], 1e-4), "a flat height points straight out: {n:?}");
}

#[test]
fn an_archive_round_trips_and_garbage_is_reported() {
    let doc = package(
        1,
        &[("90", "metallic")],
        &[filter("10", "uniform", &[param("outputcolor", "Float4", "1 1 1 1")], &[]), output("11", "10", "90")],
        "",
    );
    let archive = craft_mcmat::write(&doc, std::iter::empty()).unwrap();
    let maps = evaluate_archive(&archive, &Limits::default()).unwrap();
    assert_eq!(maps.keys().copied().collect::<Vec<_>>(), vec![Usage::Metallic]);
    assert!(matches!(evaluate_archive(b"not a zip", &Limits::default()), Err(Error::Archive(_))));
}

#[test]
fn hostile_documents_are_refused_with_a_reason_and_never_panic() {
    let lim = Limits::default();
    let one = |nodes: &[String]| package(2, &[("90", "baseColor")], nodes, "");
    let unsupported = |r: Result<BTreeMap<Usage, Map>, Error>| matches!(r, Err(Error::Unsupported { .. }));
    // Not XML, not a package, no graph.
    assert!(matches!(evaluate(b"\x00\x01garbage", &none(), &lim), Err(Error::Document(_))));
    assert!(matches!(evaluate(br#"<?xml version="1.0"?><package><content/></package>"#, &none(), &lim), Err(Error::NoGraph)));
    // A filter not read yet, a library instance and a function-driven parameter name themselves.
    assert!(unsupported(evaluate(&one(&[filter("10", "fxmaps", &[], &[]), output("11", "10", "90")]), &none(), &lim)));
    let instance = r#"<compNode><uid v="10"/><compImplementation><compInstance><path v="pkg:///Dependencies/g1/noise?dependency=1"/></compInstance></compImplementation></compNode>"#;
    assert!(unsupported(evaluate(&one(&[instance.to_string(), output("11", "10", "90")]), &none(), &lim)));
    let dynamic = r#"<parameter><name v="intensity"/><paramValue><dynamicValue/></paramValue></parameter>"#.to_string();
    assert!(unsupported(evaluate(&one(&[filter("10", "blur", &[dynamic], &[]), output("11", "10", "90")]), &none(), &lim)));
    // Links that loop are refused by the evaluator, not followed for ever.
    let cycle = one(&[filter("10", "levels", &[], &[("input1", "20")]), filter("20", "levels", &[], &[("input1", "10")]), output("30", "20", "90")]);
    assert!(matches!(evaluate(&cycle, &none(), &lim), Err(Error::Evaluation(_))));
    // A link to a node that does not exist, a shared uid, a bitmap with a missing or non-PNG picture.
    assert!(matches!(
        evaluate(&one(&[filter("10", "levels", &[], &[("input1", "77")]), output("11", "10", "90")]), &none(), &lim),
        Err(Error::BadNode { .. })
    ));
    assert!(matches!(
        evaluate(&one(&[filter("10", "levels", &[], &[]), filter("10", "levels", &[], &[])]), &none(), &lim),
        Err(Error::BadNode { .. })
    ));
    let bitmap = [filter("10", "bitmap", &[param("bitmapresourcepath", "String", "pkg:///Resources/asset_1")], &[]), output("11", "10", "90")];
    let with_group = package(2, &[("90", "baseColor")], &bitmap, &resource_group("asset_1", "resources/a.png"));
    assert!(matches!(evaluate(&with_group, &none(), &lim), Err(Error::BadNode { .. })), "the archive lacks the file");
    let mut jpeg = BTreeMap::new();
    jpeg.insert("resources/a.png".to_string(), vec![0xff, 0xd8, 0xff, 0xe0]);
    assert!(unsupported(evaluate(&with_group, &jpeg, &lim)));
    // A transformation that flattens the picture, and an unknown blending mode.
    let flat = filter("10", "transformation", &[param("matrix22", "Float4", "0 0 0 0")], &[]);
    assert!(matches!(evaluate(&one(&[flat, output("11", "10", "90")]), &none(), &lim), Err(Error::BadNode { .. })));
    let odd = filter("12", "blend", &[param("blendingmode", "Int1", "99")], &[("source", "10"), ("destination", "10")]);
    assert!(matches!(evaluate(&one(&[filter("10", "uniform", &[], &[]), odd, output("11", "12", "90")]), &none(), &lim), Err(Error::BadNode { .. })));
}

#[test]
fn limits_cap_the_nodes_the_size_and_the_resources() {
    let nodes: Vec<String> = (0..50).map(|i| filter(&format!("{}", 100 + i), "uniform", &[], &[])).chain([output("1", "100", "90")]).collect();
    let doc = package(2, &[("90", "baseColor")], &nodes, "");
    let small = Limits { max_nodes: 10, ..Limits::default() };
    assert!(matches!(evaluate(&doc, &none(), &small), Err(Error::TooManyNodes { limit: 10 })));
    assert!(evaluate(&doc, &none(), &Limits::default()).is_ok());
    // A graph asking for 8192 pixels a side is brought down to the limit before anything is made.
    let huge = package(13, &[("90", "baseColor")], &[filter("10", "uniform", &[], &[]), output("11", "10", "90")], "");
    let m = &evaluate(&huge, &none(), &Limits { max_side: 16, ..Limits::default() }).unwrap()[&Usage::BaseColor];
    assert_eq!((m.width, m.height), (16, 16));
    // Resources over their budget are refused before they are copied.
    let png = craft_material_graph::png::encode(2, 2, &[[0.5; 4]; 4], 8);
    let mut res = BTreeMap::new();
    res.insert("resources/a.png".to_string(), png);
    let bitmap = package(
        2,
        &[("90", "baseColor")],
        &[filter("10", "bitmap", &[param("bitmapresourcepath", "String", "pkg:///Resources/asset_1")], &[]), output("11", "10", "90")],
        &resource_group("asset_1", "resources/a.png"),
    );
    assert!(matches!(evaluate(&bitmap, &res, &Limits { max_resource_bytes: 8, ..Limits::default() }), Err(Error::ResourcesTooLarge(8))));
    assert!(evaluate(&bitmap, &res, &Limits::default()).is_ok());
}

#[test]
fn a_bitmap_is_bounded_by_the_size_its_header_states_before_it_is_decoded() {
    let bitmap = package(
        2,
        &[("90", "baseColor")],
        &[filter("10", "bitmap", &[param("bitmapresourcepath", "String", "pkg:///Resources/asset_1")], &[]), output("11", "10", "90")],
        &resource_group("asset_1", "resources/a.png"),
    );
    let with = |png: Vec<u8>| BTreeMap::from([("resources/a.png".to_string(), png)]);
    // 2 × 2 is 4 pixels: within a budget of 4, over a budget of 3.
    let small = with(craft_material_graph::png::encode(2, 2, &[[0.5; 4]; 4], 8));
    assert!(evaluate(&bitmap, &small, &Limits { max_bitmap_pixels: 4, ..Limits::default() }).is_ok());
    assert!(matches!(evaluate(&bitmap, &small, &Limits { max_bitmap_pixels: 3, ..Limits::default() }), Err(Error::BitmapsTooLarge(3))));
    // A few hundred bytes whose header claims 16384 × 16384 (4 GiB decoded) are refused from the
    // header alone; the decoder is never reached.
    let mut bomb = craft_material_graph::png::encode(2, 2, &[[0.5; 4]; 4], 8);
    bomb[16..20].copy_from_slice(&16384u32.to_be_bytes());
    bomb[20..24].copy_from_slice(&16384u32.to_be_bytes());
    assert!(bomb.len() < 1024);
    let limit = Limits::default().max_bitmap_pixels;
    assert!(matches!(evaluate(&bitmap, &with(bomb), &Limits::default()), Err(Error::BitmapsTooLarge(l)) if l == limit));
    // A signature without a header chunk is refused, not decoded.
    let headless = with(b"\x89PNG\r\n\x1a\n\0\0\0\x0dIEND".to_vec());
    assert!(matches!(evaluate(&bitmap, &headless, &Limits::default()), Err(Error::BadNode { .. })));
}

#[test]
fn more_parameters_than_are_read_are_refused_not_cut_short() {
    let one = |params: &[String]| package(2, &[("90", "baseColor")], &[filter("10", "uniform", params, &[]), output("11", "10", "90")], "");
    let constants: Vec<String> = (0..MAX_PER_NODE).map(|i| param(&format!("unused{i}"), "Float1", "0")).collect();
    // A full list is read as before.
    assert!(evaluate(&one(&constants), &none(), &Limits::default()).is_ok());
    // One more, a function-driven colour after the full list, is refused rather than skipped
    // (skipping it left the default black colour).
    let mut over = constants.clone();
    over.push(r#"<parameter><name v="outputcolor"/><paramValue><dynamicValue/></paramValue></parameter>"#.to_string());
    let err = evaluate(&one(&over), &none(), &Limits::default()).unwrap_err();
    assert!(matches!(&err, Error::BadNode { why, .. } if why.contains("parameters")), "{err}");
}

#[test]
fn over_cap_connections_and_outputs_are_refused_not_cut_short() {
    let links: Vec<(String, &str)> = (0..=MAX_PER_NODE).map(|i| (format!("input{i}"), "10")).collect();
    let links: Vec<(&str, &str)> = links.iter().map(|(s, f)| (s.as_str(), *f)).collect();
    let doc =
        package(2, &[("90", "baseColor")], &[filter("10", "uniform", &[], &[]), filter("20", "levels", &[], &links), output("30", "20", "90")], "");
    let err = evaluate(&doc, &none(), &Limits::default()).unwrap_err();
    assert!(matches!(&err, Error::BadNode { why, .. } if why.contains("connections")), "{err}");
    let uids: Vec<String> = (0..=MAX_PER_NODE).map(|i| format!("{}", 1000 + i)).collect();
    let outputs: Vec<(&str, &str)> = uids.iter().map(|u| (u.as_str(), "baseColor")).collect();
    let doc = package(2, &outputs, &[filter("10", "uniform", &[], &[]), output("11", "10", "1000")], "");
    let err = evaluate(&doc, &none(), &Limits::default()).unwrap_err();
    assert!(matches!(&err, Error::BadNode { why, .. } if why.contains("outputs")), "{err}");
}

#[test]
fn a_parameter_that_cannot_be_read_is_refused_not_defaulted() {
    let one = |p: &str| package(2, &[("90", "baseColor")], &[filter("10", "uniform", &[p.to_string()], &[]), output("11", "10", "90")], "");
    // A value type no constant reader knows, no value, no name.
    let odd = r#"<parameter><name v="outputcolor"/><paramValue><constantValueMystery v="1"/></paramValue></parameter>"#;
    assert!(matches!(evaluate(&one(odd), &none(), &Limits::default()), Err(Error::Unsupported { .. })));
    let empty = r#"<parameter><name v="outputcolor"/></parameter>"#;
    assert!(matches!(evaluate(&one(empty), &none(), &Limits::default()), Err(Error::BadNode { .. })));
    let nameless = r#"<parameter><paramValue><constantValueFloat4 v="1 1 1 1"/></paramValue></parameter>"#;
    assert!(matches!(evaluate(&one(nameless), &none(), &Limits::default()), Err(Error::BadNode { .. })));
}

#[test]
fn the_working_set_brings_the_size_down_or_refuses_the_graph() {
    // 3 nodes (+2) at 8 × 8 is 320 pixels: within 320 the size stays, under it the size halves.
    let doc = package(
        3,
        &[("90", "baseColor")],
        &[filter("10", "uniform", &[], &[]), filter("20", "levels", &[], &[("input1", "10")]), output("30", "20", "90")],
        "",
    );
    let at = |budget: u64| evaluate(&doc, &none(), &Limits { max_working_pixels: budget, ..Limits::default() });
    assert_eq!(at(320).unwrap()[&Usage::BaseColor].width, 8);
    assert_eq!(at(319).unwrap()[&Usage::BaseColor].width, 4);
    assert!(matches!(at(4), Err(Error::WorkingSetTooLarge(4))), "1 pixel a side is 5 pixels");
    // A bitmap's own size cannot be brought down: a graph holding too much of it is refused.
    let png = craft_material_graph::png::encode(4, 4, &[[0.5; 4]; 16], 8);
    let res = BTreeMap::from([("resources/a.png".to_string(), png)]);
    let bitmap = package(
        0,
        &[("90", "baseColor")],
        &[filter("10", "bitmap", &[param("bitmapresourcepath", "String", "pkg:///Resources/asset_1")], &[]), output("11", "10", "90")],
        &resource_group("asset_1", "resources/a.png"),
    );
    // 2 nodes (+2) × 16 pixels + 16 decoded.
    assert!(evaluate(&bitmap, &res, &Limits { max_working_pixels: 80, ..Limits::default() }).is_ok());
    assert!(matches!(evaluate(&bitmap, &res, &Limits { max_working_pixels: 79, ..Limits::default() }), Err(Error::WorkingSetTooLarge(79))));
}

#[test]
fn every_bitmap_node_counts_its_decode_and_resources_are_found_by_identifier() {
    let png = craft_material_graph::png::encode(2, 2, &[[0.5; 4]; 4], 8);
    let res = BTreeMap::from([("resources/a.png".to_string(), png)]);
    let bitmap = |uid: &str| filter(uid, "bitmap", &[param("bitmapresourcepath", "String", "pkg:///Resources/asset_1")], &[]);
    let doc = package(
        1,
        &[("90", "baseColor")],
        &[
            bitmap("10"),
            bitmap("11"),
            filter("12", "blend", &[param("blendingmode", "Int1", "0")], &[("source", "10"), ("destination", "11")]),
            output("13", "12", "90"),
        ],
        &resource_group("asset_1", "resources/a.png"),
    );
    // Two nodes decode the same 4-pixel picture: 8 pixels, though the picture is copied once.
    assert!(evaluate(&doc, &res, &Limits { max_bitmap_pixels: 8, ..Limits::default() }).is_ok());
    assert!(matches!(evaluate(&doc, &res, &Limits { max_bitmap_pixels: 7, ..Limits::default() }), Err(Error::BitmapsTooLarge(7))));
    let graph = build(&doc, &res, &Limits::default()).unwrap();
    assert_eq!(graph.resources.len(), 1);
}

thread_local! {
    /// How many times `png_size` walked a picture's chunks on this thread.
    pub(super) static PNG_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[test]
fn a_shared_picture_is_scanned_once_and_still_counted_per_node() {
    let png = craft_material_graph::png::encode(2, 2, &[[0.5; 4]; 4], 8);
    let res = BTreeMap::from([("resources/a.png".to_string(), png)]);
    let bitmap = |uid: &str| filter(uid, "bitmap", &[param("bitmapresourcepath", "String", "pkg:///Resources/asset_1")], &[]);
    let doc = package(
        1,
        &[("90", "baseColor")],
        &[
            bitmap("10"),
            bitmap("11"),
            bitmap("12"),
            filter("13", "blend", &[param("blendingmode", "Int1", "0")], &[("source", "10"), ("destination", "11")]),
            output("14", "13", "90"),
        ],
        &resource_group("asset_1", "resources/a.png"),
    );
    PNG_SCANS.with(|n| n.set(0));
    // Three nodes (one unused) decode the same 4-pixel picture: 12 pixels, from one header scan.
    assert!(build(&doc, &res, &Limits { max_bitmap_pixels: 12, ..Limits::default() }).is_ok());
    assert_eq!(PNG_SCANS.with(|n| n.get()), 1);
    assert!(matches!(build(&doc, &res, &Limits { max_bitmap_pixels: 11, ..Limits::default() }), Err(Error::BitmapsTooLarge(11))));
}

#[test]
fn a_second_header_chunk_is_refused_so_the_decoder_never_sees_another_size() {
    let bitmap = package(
        2,
        &[("90", "baseColor")],
        &[filter("10", "bitmap", &[param("bitmapresourcepath", "String", "pkg:///Resources/asset_1")], &[]), output("11", "10", "90")],
        &resource_group("asset_1", "resources/a.png"),
    );
    let png = craft_material_graph::png::encode(2, 2, &[[0.5; 4]; 4], 8);
    // A small first header, then a second claiming 16384 × 16384 before the image data.
    let mut ihdr = b"\0\0\0\x0dIHDR".to_vec();
    ihdr.extend_from_slice(&16384u32.to_be_bytes());
    ihdr.extend_from_slice(&16384u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    let mut two = png[..33].to_vec();
    two.extend_from_slice(&ihdr);
    two.extend_from_slice(&png[33..]);
    let res = BTreeMap::from([("resources/a.png".to_string(), two)]);
    assert!(matches!(evaluate(&bitmap, &res, &Limits::default()), Err(Error::BadNode { .. })));
    // The same picture with its one header still evaluates.
    let res = BTreeMap::from([("resources/a.png".to_string(), png)]);
    assert!(evaluate(&bitmap, &res, &Limits::default()).is_ok());
}

#[test]
fn a_colour_with_missing_or_unreadable_numbers_is_refused() {
    let one = |p: &str| package(2, &[("90", "baseColor")], &[filter("10", "uniform", &[p.to_string()], &[]), output("11", "10", "90")], "");
    let colour = |v: &str| format!(r#"<parameter><name v="outputcolor"/><paramValue><constantValueFloat4{v}/></paramValue></parameter>"#);
    let refused = |p: String| matches!(evaluate(&one(&p), &none(), &Limits::default()), Err(Error::BadNode { .. }));
    assert!(refused(colour("")), "no numbers");
    assert!(refused(colour(r#" v="1 invalid 0 1""#)), "an unreadable component");
    assert!(refused(colour(r#" v="1 NaN 0 1""#)), "a component that is not finite");
    assert!(refused(r#"<parameter><name v="blendingmode"/><paramValue><constantValueInt1 v="x"/></paramValue></parameter>"#.to_string()));
    let ok = evaluate(&one(&colour(r#" v="0.25 0.5 0.75 1""#)), &none(), &Limits::default()).unwrap();
    assert!(close(ok[&Usage::BaseColor].pixels[0], [0.25, 0.5, 0.75, 1.0], 1e-6));
}

#[test]
fn a_gradient_map_with_more_colours_than_are_taken_is_refused() {
    let gradient = |n: usize| {
        let cells: String = (0..n)
            .map(|i| {
                format!(
                    "<paramsArrayCell><parameters>{}{}</parameters></paramsArrayCell>",
                    param("position", "Float1", &format!("{}", i as f32 / n as f32)),
                    param("value", "Float4", "0.5 0.5 0.5 1")
                )
            })
            .collect();
        let node = format!(
            r#"<compNode><uid v="20"/>{}<compImplementation><compFilter><filter v="gradient"/><parameters/><paramsArrays><paramsArray><name v="gradientrgba"/><paramsArrayCells>{cells}</paramsArrayCells></paramsArray></paramsArrays></compFilter></compImplementation></compNode>"#,
            connections(&[("input1", "10")])
        );
        package(1, &[("90", "baseColor")], &[filter("10", "uniform", &[], &[]), node, output("30", "20", "90")], "")
    };
    assert!(evaluate(&gradient(64), &none(), &Limits::default()).is_ok());
    let err = evaluate(&gradient(65), &none(), &Limits::default()).unwrap_err();
    assert!(matches!(&err, Error::Unsupported { what } if what.contains("64")), "{err}");
}

#[test]
fn two_outputs_for_one_usage_are_refused_not_one_dropped() {
    let uniform = |uid: &str, c: &str| filter(uid, "uniform", &[param("outputcolor", "Float4", c)], &[]);
    let nodes = [uniform("10", "1 0 0 1"), uniform("11", "0 0 1 1"), output("20", "10", "90"), output("21", "11", "91")];
    let doc = package(1, &[("90", "baseColor"), ("91", "baseColor")], &nodes, "");
    let err = evaluate(&doc, &none(), &Limits::default()).unwrap_err();
    assert!(matches!(&err, Error::BadNode { why, .. } if why.contains("baseColor")), "{err}");
    // One graph output bridged twice is the same conflict.
    let twice = package(1, &[("90", "baseColor")], &[uniform("10", "1 0 0 1"), output("20", "10", "90"), output("21", "10", "90")], "");
    assert!(matches!(evaluate(&twice, &none(), &Limits::default()), Err(Error::BadNode { .. })));
    // A declared output no bridge uses takes nothing from the one that is used.
    let unused = package(1, &[("90", "baseColor"), ("91", "baseColor")], &[uniform("10", "1 0 0 1"), output("20", "10", "90")], "");
    assert!(close(evaluate(&unused, &none(), &Limits::default()).unwrap()[&Usage::BaseColor].pixels[0], [1.0, 0.0, 0.0, 1.0], 1e-6));
}
