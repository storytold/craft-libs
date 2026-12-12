//! Original synthetic tests for stroke styles, without using Affinity software, third-party parser
//! code or external assets.

use craft_affinity::{
    Document, Limits,
    model::Kind,
    paint::Stroke,
    synth::{self, F, Method, tag},
};

/// `Patn`: an array of f64 dash and gap lengths, in stroke widths.
fn pattern(lengths: &[f64]) -> F {
    let mut raw = vec![0x8a];
    raw.extend(tag(b"Patn").0.to_le_bytes());
    raw.extend((lengths.len() as u32).to_le_bytes());
    raw.extend(lengths.iter().flat_map(|l| l.to_le_bytes()));
    F::Raw(raw)
}

/// A rectangle stroked 2 px wide with `lengths` as its pattern and, given a style byte, an
/// 11-byte `Data` (miter limit, cap, join, style).
fn stroke(style: Option<u8>, lengths: &[f64]) -> Option<Stroke> {
    let mut line = vec![(tag(b"Wght"), F::F64(2.0)), (tag(b"Patn"), pattern(lengths))];
    if let Some(style) = style {
        let mut data = 4.0f64.to_le_bytes().to_vec();
        data.extend([0, 0, style]);
        line.push((tag(b"Data"), F::Struct(data)));
    }
    let pen = F::Obj(
        tag(b"FilS"),
        vec![(
            tag(b"Colr"),
            F::Obj(tag(b"RGBA"), vec![(tag(b"_col"), F::Struct([0.0f32, 0.0, 0.0, 1.0].iter().flat_map(|v| v.to_le_bytes()).collect()))]),
        )],
    );
    let node = F::Def(
        100,
        vec![tag(b"ShpN")],
        vec![
            (tag(b"ShpB"), F::F64s(vec![0.0, 0.0, 10.0, 20.0])),
            (tag(b"Shpe"), F::Def(101, vec![tag(b"ShRR")], vec![])),
            (tag(b"PFil"), pen),
            (tag(b"LSty"), F::Obj(tag(b"LSty"), line)),
        ],
    );
    let data = synth::stream(&[
        (tag(b"Defs"), F::Shared(vec![node])),
        (
            tag(b"DocR"),
            F::Def(
                1,
                vec![tag(b"DocN")],
                vec![(
                    tag(b"Chld"),
                    F::Shared(vec![F::Def(
                        2,
                        vec![tag(b"Sprd")],
                        vec![(tag(b"SprB"), F::F64s(vec![0.0, 0.0, 400.0, 300.0])), (tag(b"Chld"), F::Shared(vec![F::Ref(100)]))],
                    )]),
                )],
            ),
        ),
    ]);
    let bytes = synth::container(&[("doc.dat", &data, Method::Zlib)], None);
    let document: Document = craft_affinity::read(&bytes, Limits::default()).unwrap();
    match &document.spreads[0].nodes[0].kind {
        Kind::Shape { strokes, .. } => strokes.first().cloned(),
        other => panic!("expected shape, got {other:?}"),
    }
}

/// Style byte 10 decides whether the pattern dashes: a solid (1) or brush (3) stroke that still
/// carries a pattern draws solid, a dashed (2) one dashes, and with no style byte a non-empty
/// pattern dashes.
#[test]
fn only_dashed_style_draws_the_dash_pattern() {
    let lengths = [2.0, 2.0, 0.0, 0.0, 0.0, 0.0];
    for (style, dashed) in [(Some(1), false), (Some(3), false), (Some(2), true), (None, true)] {
        let stroke = stroke(style, &lengths).unwrap_or_else(|| panic!("style {style:?}: no stroke"));
        assert_eq!(stroke.dash.is_some(), dashed, "style {style:?}: {:?}", stroke.dash);
    }
}
