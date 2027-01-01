// Fixtures are hand-built synthetic bytes and pictures.
use std::sync::Arc;

use craft_metafile::{Cap, ClipPath, Font, HAlign, Item, Join, LineStyle, Picture, Seg, Text, Tile, VAlign};
use kurbo::{BezPath, PathEl, Point};

use super::*;

fn le(values: &[i32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn record(out: &mut Vec<u8>, kind: u32, fields: &[u8]) {
    out.extend_from_slice(&kind.to_le_bytes());
    out.extend_from_slice(&u32::try_from(8 + fields.len()).unwrap().to_le_bytes());
    out.extend_from_slice(fields);
}

/// An EMF with a 100 x 50 mm frame holding `body` records.
fn emf(body: &[u8]) -> Vec<u8> {
    let mut h = le(&[0, 0, 999, 499, 0, 0, 9_999, 4_999]);
    h.extend_from_slice(b" EMF");
    h.extend_from_slice(&0x0001_0000u32.to_le_bytes());
    let total = 108 + body.len() + 20;
    h.extend_from_slice(&u32::try_from(total).unwrap().to_le_bytes());
    h.extend_from_slice(&5u32.to_le_bytes());
    h.extend_from_slice(&[8, 0, 0, 0]);
    h.extend_from_slice(&[0; 12]);
    for v in [1000u32, 1000, 100, 100, 0, 0, 0, 100_000, 100_000] {
        h.extend_from_slice(&v.to_le_bytes());
    }
    let mut out = Vec::new();
    record(&mut out, 1, &h);
    out.extend_from_slice(body);
    record(&mut out, 0x0E, &le(&[0, 16, 20]));
    out
}

/// A red brush selected, then one rectangle.
fn filled_rectangle() -> Vec<u8> {
    let mut body = Vec::new();
    record(&mut body, 0x27, &le(&[1, 0, 0x0000_00FF, 0])); // CREATEBRUSHINDIRECT
    record(&mut body, 0x25, &le(&[1])); // SELECTOBJECT
    record(&mut body, 0x2B, &le(&[100, 100, 500, 300])); // RECTANGLE
    emf(&body)
}

fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<Seg> {
    vec![Seg::Move(x0, y0), Seg::Line(x1, y0), Seg::Line(x1, y1), Seg::Line(x0, y1), Seg::Close]
}

fn path(fill: Option<[u8; 4]>, stroke: Option<([u8; 4], f32)>) -> Item {
    Item::Path { segs: rect(10.0, 10.0, 60.0, 40.0), fill, stroke, line: LineStyle::default(), even_odd: false, region: None, clips: Vec::new() }
}

fn picture(items: Vec<Item>) -> Picture {
    Picture { width: 200.0, height: 100.0, items, ..Picture::default() }
}

fn convert_items(items: Vec<Item>) -> (Document, ObjRef, MetafilePdf) {
    let imported = convert_picture(&picture(items)).expect("picture converts");
    let mut doc = Document::new_empty();
    let root = imported.add_to(&mut doc);
    (doc, root, imported)
}

fn stream_of(doc: &Document, r: ObjRef) -> crate::cos::Stream {
    match &*doc.get(r) {
        Object::Stream(s) => s.clone(),
        other => panic!("not a stream: {other:?}"),
    }
}

fn content(doc: &Document, form: ObjRef) -> String {
    String::from_utf8_lossy(&stream_of(doc, form).decoded().expect("decodes")).into_owned()
}

/// The content after the form's opening graphics-state lines.
fn body(doc: &Document, form: ObjRef) -> String {
    let c = content(doc, form);
    let c = c.strip_prefix("/G1 gs\n").unwrap_or(&c);
    c.strip_prefix("0 Tc 0 Tw 100 Tz 0 Tr 0 Ts\n").unwrap_or(c).to_string()
}

fn sub_dict(doc: &Document, dict: &Dict, key: &[u8]) -> Dict {
    doc.resolve(dict.get(key).expect("key present")).as_dict().cloned().expect("a dictionary")
}

fn resources(doc: &Document, form: ObjRef, category: &[u8]) -> Vec<Object> {
    let res = sub_dict(doc, &stream_of(doc, form).dict, b"Resources");
    sub_dict(doc, &res, category).iter().map(|(_, v)| (*doc.resolve(v)).clone()).collect()
}

fn face(family: &str, weight: u16, italic: bool) -> Font {
    Font { family: family.into(), height: -10.0, weight, italic, ..Font::default() }
}

fn text(s: &str, font: Font, dx: Vec<f32>) -> Item {
    Item::Text(Box::new(Text {
        transform: [1.0, 0.0, 0.0, 1.0, 20.0, 30.0],
        text: s.into(),
        dx,
        font,
        color: [0, 0, 255, 255],
        background: None,
        h_align: HAlign::Left,
        v_align: VAlign::Baseline,
        clip: None,
        region: None,
        clips: Vec::new(),
    }))
}

#[test]
fn a_filled_rectangle_converts_at_its_frame_size_and_flips_into_pdf_space() {
    let imported = convert(&filled_rectangle()).expect("converts");
    let (w, h) = imported.size_pt();
    assert!((w - 283.46).abs() < 1.0 && (h - 141.73).abs() < 1.0, "{w} x {h}");
    assert!(imported.notes().is_empty(), "{}", imported.notes().summary());
    let mut doc = Document::new_empty();
    let root = imported.add_to(&mut doc);
    let d = stream_of(&doc, root).dict;
    assert_eq!(d.name(b"Subtype"), Some(&b"Form"[..]));
    let matrix: Vec<f64> = d.get(b"Matrix").and_then(Object::as_array).expect("matrix").iter().filter_map(Object::as_f64).collect();
    assert_eq!(matrix[..4], [1.0, 0.0, 0.0, -1.0]);
    assert!((matrix[5] - h).abs() < 1e-9, "the flip is about the picture height");
    let c = content(&doc, root);
    assert!(c.contains("1 0 0 rg") && c.contains("\nB*\n"), "red fill and the default black pen: {c}");
}

#[test]
fn no_truncation_panics_and_the_file_header_alone_is_refused() {
    let bytes = filled_rectangle();
    for n in 0..bytes.len() {
        let _ = convert(&bytes[..n]);
    }
    assert!(convert(&bytes[..40]).is_err());
}

#[test]
fn a_file_cut_before_its_end_record_is_added_in_part_and_says_so() {
    let whole = filled_rectangle();
    assert!(convert(&whole).expect("converts").notes().is_empty());
    // The 20-byte end-of-file record is the last record: without it the file stops after its shape.
    let cut = &whole[..whole.len() - 20];
    let imported = convert(cut).expect("a cut file still converts what it holds");
    assert!(imported.notes().cut_short, "{:?}", imported.notes());
    assert!(imported.notes().summary().contains("cut short"), "{}", imported.notes().summary());
}

#[test]
fn bytes_that_are_not_a_metafile_or_are_too_big_are_refused() {
    assert!(matches!(convert(b"%PDF-1.7 not a metafile at all"), Err(MetafileError::Metafile(_))));
    assert!(matches!(convert(&[]), Err(MetafileError::Metafile(_))));
    assert_eq!(convert(&vec![0u8; MAX_INPUT_BYTES + 1]).unwrap_err(), MetafileError::TooLarge { limit: MAX_INPUT_BYTES });
}

#[test]
fn a_picture_without_a_usable_size_is_refused() {
    for (w, h) in [(0.0, 10.0), (10.0, -1.0), (f32::NAN, 10.0), (2.0e6, 10.0)] {
        let pic = Picture { width: w, height: h, ..Picture::default() };
        assert!(matches!(convert_picture(&pic), Err(MetafileError::BadSize(..))), "{w} x {h}");
    }
}

#[test]
fn a_stroke_carries_width_cap_join_miter_and_dashes() {
    let line = LineStyle { cap: Cap::Square, join: Join::Miter, miter_limit: 4.0, dash: vec![6.0, 2.0] };
    let item = Item::Path {
        segs: rect(10.0, 10.0, 60.0, 40.0),
        fill: None,
        stroke: Some(([0, 128, 0, 255], 3.0)),
        line,
        even_odd: false,
        region: None,
        clips: vec![],
    };
    let (doc, root, _) = convert_items(vec![item]);
    let c = content(&doc, root);
    for want in ["0 0.50196 0 RG", "3 w", "2 J", "0 j", "4 M", "[6 2 ] 0 d", "\nS\n"] {
        assert!(c.contains(want), "{want} missing from {c}");
    }
    assert!(!c.contains("\nf\n"), "no fill: {c}");
}

#[test]
fn a_round_cap_and_join_and_a_bevel_are_written_as_their_pdf_codes() {
    let line = LineStyle { cap: Cap::Round, join: Join::Round, miter_limit: 10.0, dash: vec![] };
    let item = Item::Path {
        segs: rect(10.0, 10.0, 60.0, 40.0),
        fill: None,
        stroke: Some(([0, 0, 0, 255], 1.0)),
        line,
        even_odd: false,
        region: None,
        clips: vec![],
    };
    let (doc, root, _) = convert_items(vec![item]);
    let c = content(&doc, root);
    assert!(c.contains("1 J") && c.contains("1 j"), "{c}");
    let line = LineStyle { cap: Cap::Flat, join: Join::Bevel, miter_limit: 10.0, dash: vec![] };
    let item = Item::Path {
        segs: rect(10.0, 10.0, 60.0, 40.0),
        fill: None,
        stroke: Some(([0, 0, 0, 255], 1.0)),
        line,
        even_odd: false,
        region: None,
        clips: vec![],
    };
    let (doc, root, _) = convert_items(vec![item]);
    let c = content(&doc, root);
    assert!(c.contains("0 J") && c.contains("2 j"), "{c}");
}

#[test]
fn a_hairline_pen_is_the_thinnest_line_and_unusable_dashes_are_left_out() {
    let line = LineStyle { dash: vec![0.0, 0.0], ..LineStyle::default() };
    let item = Item::Path {
        segs: rect(0.0, 0.0, 5.0, 5.0),
        fill: None,
        stroke: Some(([0, 0, 0, 255], 0.0)),
        line,
        even_odd: false,
        region: None,
        clips: vec![],
    };
    let (doc, root, _) = convert_items(vec![item]);
    let c = content(&doc, root);
    assert!(c.contains("0 w") && !c.contains(" d\n"), "{c}");
}

#[test]
fn fill_and_stroke_of_one_alpha_paint_together_and_two_alphas_paint_apart() {
    let (doc, root, _) = convert_items(vec![path(Some([255, 0, 0, 255]), Some(([0, 0, 255, 255], 2.0)))]);
    let c = body(&doc, root);
    assert!(c.contains("\nB\n") && !c.contains("gs"), "{c}");

    let (doc, root, _) = convert_items(vec![path(Some([255, 0, 0, 128]), Some(([0, 0, 255, 255], 2.0)))]);
    let c = body(&doc, root);
    assert!(c.contains("\nf\n") && c.contains("\nS\n") && !c.contains("\nB\n"), "{c}");
    let gs = resources(&doc, root, b"ExtGState");
    assert_eq!(gs.len(), 2, "the opening state and the translucent fill's");
    let alpha = gs[1].as_dict().and_then(|d| d.get(b"ca")).and_then(Object::as_f64).expect("ca");
    assert!((alpha - 128.0 / 255.0).abs() < 1e-3, "{alpha}");
    // The fill's state is closed before the opaque stroke starts, so the stroke is not translucent.
    let (gs_at, q_close, stroke) = (c.find(" gs").expect("gs"), c.find("\nf\nQ\n").expect("fill then Q"), c.find("\nS\n").expect("S"));
    assert!(gs_at < q_close && q_close < stroke, "{c}");
}

#[test]
fn a_fully_transparent_item_draws_nothing() {
    let (doc, root, _) = convert_items(vec![path(Some([255, 0, 0, 0]), Some(([0, 0, 255, 0], 2.0)))]);
    assert!(body(&doc, root).trim().is_empty());
}

#[test]
fn an_even_odd_fill_uses_the_even_odd_operator() {
    let item = Item::Path {
        segs: rect(0.0, 0.0, 5.0, 5.0),
        fill: Some([1, 2, 3, 255]),
        stroke: None,
        line: LineStyle::default(),
        even_odd: true,
        region: None,
        clips: vec![],
    };
    let (doc, root, _) = convert_items(vec![item]);
    assert!(content(&doc, root).contains("\nf*\n"));
}

#[test]
fn a_clip_region_and_clip_paths_limit_the_item_inside_a_saved_state() {
    let clip = Arc::new(ClipPath { segs: rect(0.0, 0.0, 30.0, 30.0), even_odd: true });
    let item = Item::Path {
        segs: rect(10.0, 10.0, 60.0, 40.0),
        fill: Some([9, 9, 9, 255]),
        stroke: None,
        line: LineStyle::default(),
        even_odd: false,
        region: Some(vec![[5.0, 5.0, 150.0, 90.0]]),
        clips: vec![clip],
    };
    let (doc, root, _) = convert_items(vec![item]);
    let c = body(&doc, root);
    assert!(c.starts_with("q\n"), "{c}");
    assert!(c.trim_end().ends_with("Q"), "{c}");
    assert_eq!(c.matches("W\nn\n").count(), 1, "the region clips non-zero: {c}");
    assert_eq!(c.matches("W*\nn\n").count(), 1, "the clip path keeps its even-odd rule: {c}");
}

fn bitmap(width: u32, height: u32, rgba: Vec<u8>) -> Item {
    Item::Bitmap { rect: [10.0, 20.0, 40.0, 30.0], transform: [40.0, 0.0, 0.0, 30.0, 10.0, 20.0], width, height, rgba, region: None, clips: vec![] }
}

#[test]
fn an_opaque_bitmap_is_an_rgb_image_drawn_in_its_place() {
    let (doc, root, imported) = convert_items(vec![bitmap(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255])]);
    assert!(imported.notes().is_empty());
    // The unit square runs y down for the bitmap and y up for an image: [a b -c -d c+e d+f].
    assert!(content(&doc, root).contains("40 0 0 -30 10 50 cm\n/X1 Do"), "{}", content(&doc, root));
    let Object::Stream(image) = &resources(&doc, root, b"XObject")[0] else { panic!("an image stream") };
    assert_eq!(image.dict.name(b"ColorSpace"), Some(&b"DeviceRGB"[..]));
    assert!(image.dict.get(b"SMask").is_none());
    assert_eq!(image.decoded().expect("decodes"), vec![255, 0, 0, 0, 255, 0]);
}

#[test]
fn a_bitmap_with_alpha_gets_a_soft_mask() {
    let (doc, root, _) = convert_items(vec![bitmap(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 40])]);
    let Object::Stream(image) = &resources(&doc, root, b"XObject")[0] else { panic!("an image stream") };
    let mask = doc.resolve(image.dict.get(b"SMask").expect("soft mask"));
    let Object::Stream(mask) = &*mask else { panic!("a mask stream") };
    assert_eq!(mask.dict.name(b"ColorSpace"), Some(&b"DeviceGray"[..]));
    assert_eq!(mask.decoded().expect("decodes"), vec![255, 40]);
}

#[test]
fn a_bitmap_whose_pixels_do_not_match_its_size_is_dropped_and_counted() {
    let (doc, root, imported) = convert_items(vec![bitmap(4, 4, vec![0; 8])]);
    assert!(body(&doc, root).trim().is_empty());
    assert_eq!(imported.notes().dropped_items, 1);
    assert!(imported.notes().summary().contains("not carried"), "{}", imported.notes().summary());
}

fn pattern(tile: &Arc<Tile>) -> Item {
    Item::Pattern { segs: rect(10.0, 10.0, 90.0, 60.0), even_odd: false, tile: Arc::clone(tile), region: None, clips: vec![] }
}

#[test]
fn a_brush_tile_becomes_one_tiling_pattern_shared_by_the_items_that_use_it() {
    let tile = Arc::new(Tile {
        width: 2,
        height: 2,
        rgba: vec![0, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 255],
        cell: [4.0, 4.0],
        origin: [0.0, 0.0],
        sampled: false,
    });
    let (doc, root, _) = convert_items(vec![pattern(&tile), pattern(&tile)]);
    let c = content(&doc, root);
    assert_eq!(c.matches("/Pattern cs").count(), 2, "{c}");
    assert_eq!(c.matches("/P1 scn").count(), 2, "one pattern, used twice: {c}");
    let patterns = resources(&doc, root, b"Pattern");
    assert_eq!(patterns.len(), 1);
    let Object::Stream(p) = &patterns[0] else { panic!("a pattern stream") };
    assert_eq!(p.dict.get(b"PatternType").and_then(Object::as_f64), Some(1.0));
    assert_eq!(p.dict.get(b"XStep").and_then(Object::as_f64), Some(2.0));
    let m: Vec<f64> = p.dict.get(b"Matrix").and_then(Object::as_array).expect("matrix").iter().filter_map(Object::as_f64).collect();
    assert_eq!(m, vec![4.0, 0.0, 0.0, 4.0, 0.0, 0.0], "tile pixels to points");
}

#[test]
fn a_sampled_tile_is_placed_once_inside_its_path_and_not_tiled() {
    let tile =
        Arc::new(Tile { width: 2, height: 1, rgba: vec![255, 0, 0, 255, 0, 0, 255, 255], cell: [5.0, 5.0], origin: [10.0, 10.0], sampled: true });
    let (doc, root, _) = convert_items(vec![pattern(&tile)]);
    let c = content(&doc, root);
    assert!(!c.contains("scn") && !c.contains("/Pattern cs"), "{c}");
    assert_eq!(c.matches(" Do").count(), 1, "{c}");
    assert!(c.contains("h\nW\nn\n"), "clipped to the path: {c}");
    let images = resources(&doc, root, b"XObject");
    assert_eq!(images.len(), 1);
    let Object::Stream(i) = &images[0] else { panic!("an image stream") };
    assert_eq!(i.dict.get(b"Interpolate"), Some(&Object::Bool(true)));
}

#[test]
fn a_sampled_tile_used_by_two_shapes_writes_its_image_once() {
    let tile =
        Arc::new(Tile { width: 2, height: 1, rgba: vec![255, 0, 0, 255, 0, 0, 255, 128], cell: [5.0, 5.0], origin: [10.0, 10.0], sampled: true });
    let (doc, root, _) = convert_items(vec![pattern(&tile), pattern(&tile)]);
    let c = content(&doc, root);
    assert_eq!(c.matches(" Do").count(), 2, "both shapes still draw: {c}");
    assert_eq!(c.matches("h\nW\nn\n").count(), 2, "each inside its own path: {c}");
    assert_eq!(resources(&doc, root, b"XObject").len(), 1, "one image for the one tile");
}

#[test]
fn text_is_drawn_in_a_standard_14_face_chosen_from_the_font() {
    let items = vec![
        text("a", face("Arial", 400, false), vec![]),
        text("b", face("Times New Roman", 700, false), vec![]),
        text("c", face("Courier New", 400, true), vec![]),
        text("d", face("Verdana", 700, true), vec![]),
    ];
    let (doc, root, imported) = convert_items(items);
    let mut bases: Vec<String> = resources(&doc, root, b"Font")
        .iter()
        .filter_map(|f| f.as_dict().and_then(|d| d.name(b"BaseFont")).map(|n| String::from_utf8_lossy(n).into_owned()))
        .collect();
    bases.sort();
    assert_eq!(bases, ["Courier-Oblique", "Helvetica", "Helvetica-BoldOblique", "Times-Bold"]);
    assert_eq!(imported.notes().fonts_substituted, 4);
    assert!(imported.notes().summary().contains("approximated: 4 text strings in a substituted font"));
    assert!(content(&doc, root).contains("<61> Tj"), "{}", content(&doc, root));
}

#[test]
fn text_keeps_the_files_advances_and_flips_glyphs_upright() {
    // Helvetica: 'A' is 667 and 'B' 667 thousandths; the file puts them 12 apart at 10 per em.
    let (doc, root, _) = convert_items(vec![text("AB", face("Arial", 400, false), vec![12.0, 12.0])]);
    let c = content(&doc, root);
    assert!(c.contains("/F1 10 Tf\n1 0 0 -1 20 30 Tm"), "{c}");
    // natural 6.67 vs wanted 12: the next glyph moves right by 5.33 = 533 thousandths.
    assert!(c.contains("[<41>-533 <42>-533 ] TJ"), "{c}");
}

#[test]
fn characters_winansi_cannot_hold_are_replaced_and_counted() {
    let (doc, root, imported) = convert_items(vec![text("a\u{4e2d}\u{20ac}\tb\u{1}", face("Arial", 400, false), vec![])]);
    // a, ?, euro (0x80), tab as space, b; the control character is dropped.
    assert!(content(&doc, root).contains("<613F802062> Tj"), "{}", content(&doc, root));
    assert_eq!(imported.notes().characters_replaced, 1);
}

#[test]
fn symbol_font_text_and_unusable_sizes_are_counted_not_drawn() {
    let symbol = Font { charset: craft_metafile::SYMBOL_CHARSET, ..face("Symbol", 400, false) };
    let broken = Font { height: f32::NAN, ..face("Arial", 400, false) };
    let (doc, root, imported) = convert_items(vec![text("abc", symbol, vec![]), text("abc", broken, vec![])]);
    assert!(body(&doc, root).trim().is_empty());
    assert_eq!(imported.notes().text_skipped, 2);
}

#[test]
fn alignment_moves_the_start_by_the_advance_and_the_baseline_by_the_face_ascender() {
    let at = |h: HAlign, v: VAlign| {
        let mut item = text("AB", face("Arial", 400, false), vec![10.0, 10.0]);
        if let Item::Text(t) = &mut item {
            t.h_align = h;
            t.v_align = v;
        }
        let (doc, root, _) = convert_items(vec![item]);
        let c = content(&doc, root);
        let tm = c.lines().find(|l| l.ends_with(" Tm")).expect("a Tm line").to_string();
        let n: Vec<f64> = tm.split_whitespace().filter_map(|t| t.parse().ok()).collect();
        (n[4], n[5])
    };
    assert_eq!(at(HAlign::Left, VAlign::Baseline), (20.0, 30.0));
    assert_eq!(at(HAlign::Center, VAlign::Baseline), (10.0, 30.0));
    assert_eq!(at(HAlign::Right, VAlign::Baseline), (0.0, 30.0));
    // Top of the cell: the baseline is the Windows cell ascent of Arial (0.905 em of 10) below the reference.
    assert_eq!(at(HAlign::Left, VAlign::Top), (20.0, 39.05));
    assert_eq!(at(HAlign::Left, VAlign::Bottom), (20.0, 27.88));
}

#[test]
fn a_positive_font_height_is_the_whole_character_cell() {
    let mut font = face("Arial", 400, false);
    font.height = 11.17; // Arial's cell is 0.905 + 0.212 = 1.117 em
    let (doc, root, _) = convert_items(vec![text("A", font, vec![])]);
    assert!(content(&doc, root).contains("/F1 10 Tf"), "{}", content(&doc, root));
}

#[test]
fn century_gothic_is_sans_and_monotype_faces_are_not_typewriter() {
    for (family, base) in
        [("Century Gothic", "Helvetica"), ("Century Schoolbook", "Times-Roman"), ("Monotype Corsiva", "Helvetica"), ("Lucida Console", "Courier")]
    {
        let (doc, root, _) = convert_items(vec![text("a", face(family, 400, false), vec![])]);
        let fonts = resources(&doc, root, b"Font");
        let got = fonts[0].as_dict().and_then(|d| d.name(b"BaseFont")).map(|n| String::from_utf8_lossy(n).into_owned());
        assert_eq!(got.as_deref(), Some(base), "{family}");
    }
}

#[test]
fn text_with_symbol_font_characters_is_skipped_whatever_the_charset() {
    let (doc, root, imported) = convert_items(vec![text("\u{F061}\u{F062}", face("Wingdings", 400, false), vec![])]);
    assert!(body(&doc, root).trim().is_empty(), "{}", content(&doc, root));
    assert_eq!(imported.notes().text_skipped, 1);
}

#[test]
fn a_control_character_keeps_the_advance_the_file_gives_it() {
    let (doc, root, _) = convert_items(vec![text("A\u{1}B", face("Arial", 400, false), vec![10.0, 10.0, 10.0])]);
    let c = content(&doc, root);
    assert!(c.contains("<41>") && c.contains("<20>") && c.contains("<42>"), "{c}");
}

#[test]
fn a_very_fine_logical_unit_keeps_its_text_scale() {
    let mut item = text("A", face("Arial", 400, false), vec![]);
    if let Item::Text(t) = &mut item {
        t.transform = [0.000004, 0.0, 0.0, 0.000004, 20.0, 30.0];
        t.font.height = -1000.0;
    }
    let (doc, root, _) = convert_items(vec![item]);
    let c = content(&doc, root);
    let tm = c.lines().find(|l| l.ends_with(" Tm")).expect("a Tm line").to_string();
    let n: Vec<f64> = tm.split_whitespace().filter_map(|t| t.parse().ok()).collect();
    assert!((n[0] - 0.000004).abs() < 1e-9 && (n[3] + 0.000004).abs() < 1e-9, "{tm}");
}

#[test]
fn items_under_one_clip_write_it_once() {
    let clip = Arc::new(ClipPath { segs: rect(0.0, 0.0, 30.0, 30.0), even_odd: false });
    let shape = |clip: &Arc<ClipPath>| Item::Path {
        segs: rect(10.0, 10.0, 60.0, 40.0),
        fill: Some([9, 9, 9, 255]),
        stroke: None,
        line: LineStyle::default(),
        even_odd: false,
        region: None,
        clips: vec![Arc::clone(clip)],
    };
    let other = Arc::new(ClipPath { segs: rect(0.0, 0.0, 30.0, 30.0), even_odd: false });
    let items = vec![shape(&clip), shape(&clip), shape(&clip), shape(&other), path(Some([1, 2, 3, 255]), None)];
    let (doc, root, _) = convert_items(items);
    let c = content(&doc, root);
    // Two distinct clip objects are written once each; the unclipped item closes the last.
    assert_eq!(c.matches("W\nn\n").count(), 2, "{c}");
    assert_eq!(c.matches("\nf\n").count(), 5, "{c}");
    assert_eq!(c.matches('q').count(), c.matches('Q').count(), "balanced: {c}");
}

#[test]
fn an_opaque_background_and_underline_are_drawn_behind_and_under_the_string() {
    let mut item = text("AB", face("Arial", 400, false), vec![10.0, 10.0]);
    if let Item::Text(t) = &mut item {
        t.background = Some([255, 255, 0, 255]);
        t.font.underline = true;
    }
    let (doc, root, _) = convert_items(vec![item]);
    let c = content(&doc, root);
    assert!(c.contains("1 1 0 rg"), "background colour: {c}");
    assert_eq!(c.matches(" re\nf\n").count(), 2, "the cell box and the underline: {c}");
    assert!(c.find("1 1 0 rg") < c.find("BT"), "behind the text: {c}");
}

#[test]
fn reader_counters_reach_the_notes() {
    let pic = Picture {
        width: 10.0,
        height: 10.0,
        skipped_records: 3,
        truncated: true,
        dropped_images: 1,
        ignored_clips: 2,
        unplayed_raster_ops: 4,
        ..Picture::default()
    };
    let imported = convert_picture(&pic).expect("converts");
    let n = imported.notes();
    assert_eq!((n.skipped_records, n.dropped_images, n.ignored_clips, n.unplayed_raster_ops), (3, 1, 2, 4));
    assert!(n.truncated && !n.is_empty());
    let s = n.summary();
    assert!(s.contains("3 unknown records") && s.contains("approximated: 4 raster operations"), "{s}");
}

#[test]
fn at_most_64_dash_entries_are_written() {
    let dashed = |n: usize| {
        let line = LineStyle { dash: vec![1.0; n], ..LineStyle::default() };
        let item = Item::Path {
            segs: rect(0.0, 0.0, 5.0, 5.0),
            fill: None,
            stroke: Some(([0, 0, 0, 255], 1.0)),
            line,
            even_odd: false,
            region: None,
            clips: vec![],
        };
        let (doc, root, _) = convert_items(vec![item]);
        let c = content(&doc, root);
        let array = c.lines().find(|l| l.ends_with("] 0 d")).map(str::to_owned).expect("a dash array");
        array.trim_start_matches('[').trim_end_matches("] 0 d").split_whitespace().count()
    };
    assert_eq!(dashed(64), 64);
    assert_eq!(dashed(65), 64);
}

#[test]
fn a_bitmap_is_carried_up_to_the_pixel_cap_and_no_further() {
    let cap = u32::try_from(MAX_BITMAP_PIXELS).expect("the cap fits a side");
    assert_eq!(images::rgba_len(8192, 4096), Some(4 * 8192 * 4096));
    assert_eq!(images::rgba_len(cap, 1), Some(4 * 8192 * 4096));
    assert_eq!(images::rgba_len(cap + 1, 1), None);
    assert_eq!(images::rgba_len(8193, 4096), None);
    assert_eq!(images::rgba_len(u32::MAX, u32::MAX), None);
    assert_eq!(images::rgba_len(0, 5), None);
}

#[test]
#[allow(clippy::field_reassign_with_default)]
fn a_path_is_refused_as_soon_as_the_budget_is_spent() {
    let curves = BezPath::from_vec(
        std::iter::once(PathEl::MoveTo(Point::ORIGIN))
            .chain((0..1000).map(|_| PathEl::CurveTo(Point::new(1.0, 2.0), Point::new(3.0, 4.0), Point::new(5.0, 6.0))))
            .collect(),
    );
    let mut canvas = objects::Canvas::default();
    canvas.charged = MAX_CONTENT_BYTES - 100;
    assert_eq!(canvas.path(&curves), Err(MetafileError::TooComplex { limit: MAX_CONTENT_BYTES }));
    assert!(canvas.out.len() <= 200, "written before the refusal: {}", canvas.out.len());
    let mut roomy = objects::Canvas::default();
    roomy.path(&curves).unwrap();
}

#[test]
fn a_long_string_is_refused_before_it_is_laid_out() {
    let Item::Text(t) = text(&"a".repeat(10_000), face("Arial", 400, false), vec![]) else { panic!("a text item") };
    assert!(text::Layout::new(&t, 100).is_err_and(|e| e == MetafileError::TooComplex { limit: MAX_CONTENT_BYTES }));
    let Some((lay, 0)) = text::Layout::new(&t, 20_000).expect("fits") else { panic!("laid out") };
    assert_eq!(lay.codes.len(), 10_000);
    let Item::Text(spaced) = text(&"a".repeat(100), face("Arial", 400, false), vec![5.0; 100]) else { panic!("a text item") };
    assert!(text::Layout::new(&spaced, 599).is_err(), "an adjusted glyph writes at least 6 bytes");
    text::Layout::new(&spaced, 600).unwrap();
}

#[test]
fn adjusted_glyphs_stop_at_the_output_budget() {
    let Item::Text(t) = text(&"a".repeat(100), face("Arial", 400, false), vec![5.5; 100]) else { panic!("a text item") };
    let Some((lay, 0)) = text::Layout::new(&t, 600).expect("fits the least it can write") else { panic!("laid out") };
    let mut canvas = objects::Canvas::default();
    canvas.charged = MAX_CONTENT_BYTES - 300;
    assert_eq!(lay.write_adjusted(&mut canvas), Err(MetafileError::TooComplex { limit: MAX_CONTENT_BYTES }));
    assert!(canvas.out.len() < 340, "stopped within one glyph of the budget: {}", canvas.out.len());
    lay.write_adjusted(&mut objects::Canvas::default()).unwrap();
}

#[test]
fn the_output_budget_refuses_past_its_limit() {
    let mut table = objects::ObjectTable::default();
    table.charge(MAX_CONTENT_BYTES).unwrap();
    assert_eq!(table.charge(1), Err(MetafileError::TooComplex { limit: MAX_CONTENT_BYTES }));
}

#[test]
fn the_object_count_is_capped() {
    let mut table = objects::ObjectTable::default();
    for _ in 0..objects::MAX_OBJECTS {
        table.push(Object::Null).unwrap();
    }
    let err = table.push(Object::Null).unwrap_err();
    assert_eq!(err, MetafileError::TooManyObjects { limit: objects::MAX_OBJECTS });
    let msg = err.to_string();
    assert!(msg.contains("200000 PDF objects") && !msg.contains("bytes"), "{msg}");
}

#[test]
fn an_object_is_charged_at_its_serialized_size() {
    let mut table = objects::ObjectTable::default();
    let mut wide = Dict::new();
    wide.set(b"Big".to_vec(), Object::Array((0..1000).map(Object::Int).collect()));
    table.push(Object::Dict(wide.clone())).unwrap();
    assert!(table.used() > 3_000, "a dictionary of 1000 numbers was charged {}", table.used());
    let before = table.used();
    table.push(Object::Stream(crate::cos::Stream::from_raw(wide, Vec::new()))).unwrap();
    assert!(table.used() - before > 3_000, "a stream's dictionary was charged {}", table.used() - before);
}

#[test]
fn the_form_settles_the_inherited_graphics_state_before_its_first_item() {
    let (doc, root, _) = convert_items(vec![path(Some([255, 0, 0, 255]), None)]);
    let c = content(&doc, root);
    assert!(c.starts_with("/G1 gs\n"), "{c}");
    let gs = &resources(&doc, root, b"ExtGState")[0];
    let gs = gs.as_dict().expect("a dictionary");
    let mut shown = Vec::new();
    crate::cos::serialize(&Object::Dict(gs.clone()), &mut shown);
    let shown = String::from_utf8_lossy(&shown).into_owned();
    for want in ["/D [[] 0]", "/ML 10", "/OP false", "/op false"] {
        assert!(shown.contains(want), "{want} missing from {shown}");
    }
    for caller in [&b"CA"[..], b"ca", b"BM", b"SMask"] {
        assert!(gs.get(caller).is_none(), "the caller's opacity and blending reach the drawing: {shown}");
    }
}

#[test]
fn text_starts_from_the_default_text_state() {
    let (doc, root, _) = convert_items(vec![text("A", face("Arial", 400, false), vec![])]);
    let c = content(&doc, root);
    let state = c.find("0 Tc 0 Tw 100 Tz 0 Tr 0 Ts\n").expect("text state set");
    assert!(state < c.find("BT").expect("text shown"), "{c}");
    let (doc, root, _) = convert_items(vec![path(Some([0, 0, 0, 255]), None)]);
    assert!(!content(&doc, root).contains(" Tz"), "no text, no text state");
}

#[test]
fn a_font_width_scales_the_glyphs_and_their_natural_advances() {
    let wide = |dx: Vec<f32>, width: f32| {
        let mut item = text("AB", face("Courier New", 400, false), dx);
        if let Item::Text(t) = &mut item {
            t.font.width = width;
            t.h_align = HAlign::Center;
        }
        let (doc, root, _) = convert_items(vec![item]);
        content(&doc, root)
    };
    // Courier is 6 wide at 10 per em: a width of 12 doubles it, so the two glyphs span 24 and
    // centring starts 12 to the left.
    let c = wide(vec![], 12.0);
    assert!(c.contains("2 0 0 -1 8 30 Tm"), "{c}");
    assert!(wide(vec![], -12.0).contains("2 0 0 -1 8 30 Tm"), "a negative width is its magnitude");
    assert!(wide(vec![], 0.0).contains("1 0 0 -1 14 30 Tm"), "width 0 keeps the face");
    // An explicit advance of 9 stays 9: 4.5 before the scale, 1.5 short of the natural 6.
    assert!(wide(vec![9.0, 9.0], 12.0).contains("[<41>150 <42>150 ] TJ"));
}

#[test]
fn a_font_recording_its_own_average_width_is_not_stretched() {
    for (family, weight, italic, average) in [
        ("Arial", 400, false, 4.414),
        ("Arial", 700, false, 4.785),
        ("Times New Roman", 400, false, 4.009),
        ("Times New Roman", 700, false, 4.268),
        ("Times New Roman", 700, true, 4.121),
        ("Courier New", 700, false, 6.001),
    ] {
        let mut item = text("A", face(family, weight, italic), vec![]);
        if let Item::Text(t) = &mut item {
            t.font.width = average;
        }
        let (doc, root, _) = convert_items(vec![item]);
        let c = content(&doc, root);
        let tm = c.lines().find(|l| l.ends_with(" Tm")).expect("text matrix");
        let scale: f64 = tm.split(' ').next().and_then(|n| n.parse().ok()).expect("a number");
        assert!((scale - 1.0).abs() < 0.005, "{family} {weight} {italic}: {scale}");
    }
}

#[test]
fn a_tiny_font_size_is_not_written_as_zero() {
    let mut item = text("A", face("Arial", 400, false), vec![]);
    if let Item::Text(t) = &mut item {
        t.transform = [1.0e6, 0.0, 0.0, 1.0e6, 20.0, 30.0];
        t.font.height = -0.000004;
    }
    let (doc, root, _) = convert_items(vec![item]);
    assert!(content(&doc, root).contains("/F1 0.000004 Tf"));
}
