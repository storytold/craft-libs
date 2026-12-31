//! End-to-end: EPS programs in, PDF content out.

use super::*;

/// The page content stream of a converted EPS, inflated.
fn content(pdf: &[u8]) -> String {
    // The content stream is object 4, written right after the page.
    let at = pdf.windows(7).position(|w| w == b"4 0 obj").expect("content object");
    let rest = &pdf[at..];
    let s = rest.windows(6).position(|w| w == b"stream").unwrap() + 6;
    let s = s + if rest[s] == b'\r' { 2 } else { 1 };
    let e = rest.windows(9).position(|w| w == b"endstream").unwrap();
    let raw = miniz_oxide::inflate::decompress_to_vec_zlib(&rest[s..e])
        .unwrap_or_else(|_| miniz_oxide::inflate::decompress_to_vec_zlib(&rest[s..e - 1]).unwrap());
    String::from_utf8_lossy(&raw).into_owned()
}

fn eps(body: &str) -> Vec<u8> {
    format!("%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 10 20 110 70\n%%EndComments\n{body}\n%%EOF\n").into_bytes()
}

fn run(body: &str) -> (String, Converted) {
    let c = eps_to_pdf(&eps(body), Limits::default()).unwrap();
    (content(&c.pdf), c)
}

#[test]
fn eps_sections_and_deferred_bounding_boxes_use_craft_eps() {
    let ps = b"%!PS-Adobe-3.0 EPSF-3.0\n%%HiResBoundingBox: (atend)\n%%BoundingBox: (atend)\n%%EndComments\n%%Trailer\n%%BoundingBox: 0 0 100 50\n%%HiResBoundingBox: 0.5 1.5 90.5 40.5\n";
    let wrapped = craft_eps::wrap(ps, Some(b"tiff"), None).unwrap();
    assert!(is_eps(&wrapped));
    assert_eq!(postscript_section(&wrapped), ps);
    assert_eq!(bounding_box(ps), Some([0.5, 1.5, 90.5, 40.5]));
}

#[test]
fn bounding_box_keeps_the_historical_256k_header_scan() {
    let mut ps = b"%!PS-Adobe-3.0 EPSF-3.0\n".to_vec();
    ps.resize(ps.len() + (70 << 10), b' ');
    ps.extend_from_slice(b"\n%%BoundingBox: 0 0 20 10\n%%EndComments\n");
    assert_eq!(craft_eps::Comments::read(&ps).page_box(), None);
    assert_eq!(bounding_box(&ps), Some([0.0, 0.0, 20.0, 10.0]));
}

#[test]
fn damaged_dos_preview_does_not_hide_the_executable_postscript() {
    let ps = b"%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 10 10\n%%EndComments\n0 0 10 10 rectfill\n";
    let mut wrapped = craft_eps::wrap(ps, Some(b"tiff"), None).unwrap();
    wrapped[20..24].copy_from_slice(&u32::MAX.to_le_bytes());
    wrapped[24..28].copy_from_slice(&1u32.to_le_bytes());
    assert_eq!(postscript_section(&wrapped), ps);
    assert!(craft_eps::sections(&wrapped).is_err());
    assert!(eps_to_pdf(&wrapped, Limits::default()).is_ok());
}

#[test]
fn paths_fill_and_stroke_in_their_colours() {
    let (c, conv) = run("0 0 1 0 setcmykcolor 10 20 50 30 rectfill  1 0 0 setrgbcolor 2 setlinewidth newpath 10 20 moveto 100 60 lineto stroke");
    assert_eq!(conv.bbox, [10.0, 20.0, 110.0, 70.0]);
    // The bounding box's corner moves to the page origin.
    assert!(c.starts_with("1 0 0 1 -10 -20 cm"), "{c}");
    assert!(c.contains("0 0 1 0 k"), "CMYK stays CMYK: {c}");
    assert!(c.contains("10 20 m") && c.contains("f"), "{c}");
    assert!(c.contains("1 0 0 RG") && c.contains("2 w") && c.contains("S"), "{c}");
}

#[test]
fn procedures_loops_and_dictionaries_run() {
    let (c, _) = run("/sq { newpath moveto 10 0 rlineto 0 10 rlineto -10 0 rlineto closepath fill } bind def
         0 1 2 { 15 mul 10 add 30 sq } for
         /d 3 dict def d /n 7 put d /n get 7 eq { 0.5 setgray 60 20 5 5 rectfill } if
         { 1 0 div } stopped { 0.25 setgray 70 20 5 5 rectfill } if
         [ 1 2 3 ] { pop } forall  3 { } repeat  0 { 1 add dup 4 ge { exit } if } loop pop");
    assert_eq!(c.lines().filter(|l| *l == "f").count(), 5, "{c}");
    assert!(c.contains("0.5 g") && c.contains("0.25 g"), "{c}");
}

#[test]
fn integer_division_overflow_returns_zero() {
    let (c, _) = run("-9223372036854775808 -1 idiv 0 eq { 10 20 5 5 rectfill } if
                      -9223372036854775808 -1 mod 0 eq { 20 20 5 5 rectfill } if");
    assert_eq!(c.lines().filter(|line| *line == "f").count(), 2, "{c}");
}

#[test]
fn copy_past_operand_limit_is_a_noop() {
    let body = format!("10 20 5 5 rectfill {} 60000 copy 20 20 5 5 rectfill", "0 ".repeat(60_000));
    let compatible = eps_to_pdf(&eps(&body), Limits { stack_overflow_noop: true, ..Limits::default() }).unwrap();
    let compatible_content = content(&compatible.pdf);
    assert_eq!(compatible_content.lines().filter(|line| *line == "f").count(), 2, "{compatible_content}");

    let strict = eps_to_pdf(&eps(&body), Limits { keep_unpainted: true, ..Limits::default() }).unwrap();
    assert!(strict.warnings.iter().any(|warning| warning.contains("stackoverflow")), "{:?}", strict.warnings);
    assert_eq!(content(&strict.pdf).lines().filter(|line| *line == "f").count(), 1);
}

#[test]
fn transforms_curves_and_clips() {
    let (c, _) = run("gsave 60 45 translate 2 2 scale newpath 0 0 10 0 360 arc clip newpath -20 -20 40 40 rectfill grestore 10 20 5 5 rectfill");
    assert!(c.contains(" c"), "arcs become curves: {c}");
    assert!(c.contains("W") && c.contains("q") && c.contains("Q"), "clip in its own q: {c}");
    // The circle is centred at (60, 45) with radius 20 in device space.
    assert!(c.contains("80 45 m"), "{c}");
}

#[test]
fn huge_arc_checks_temporary_and_retained_memory_before_building_curves() {
    let limits = Limits { memory: 4096, keep_unpainted: true, ..Limits::default() };
    let converted = eps_to_pdf(&eps("10 20 5 5 rectfill newpath 0 0 1e16 0 360 arc"), limits).unwrap();
    assert!(converted.warnings.iter().any(|warning| warning == "out of memory"), "{:?}", converted.warnings);
    assert_eq!(content(&converted.pdf).lines().filter(|line| *line == "f").count(), 1);
}

/// The data of each sampled function (`/FunctionType 0`) in a converted EPS.
fn sampled_functions(pdf: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(i) = pdf[at..].windows(15).position(|w| w == b"/FunctionType 0") {
        let rest = &pdf[at + i..];
        let s = rest.windows(7).position(|w| w == b"stream\n").unwrap() + 7;
        let e = rest.windows(10).position(|w| w == b"\nendstream").unwrap();
        out.push(&rest[s..e]);
        at += i + e;
    }
    out
}

#[test]
fn separation_colours_use_their_tint_transform() {
    let (c, conv) = run("[/Separation (Spot) /DeviceCMYK { dup 0 exch 0 } ] setcolorspace 0.5 setcolor 10 20 10 10 rectfill");
    assert!(c.contains("/CS0 cs") && (c.contains("0.5 scn") || c.contains(".5 scn")), "the tint stays in the spot space: {c}");
    let pdf = String::from_utf8_lossy(&conv.pdf);
    assert!(pdf.contains("[/Separation /Spot /DeviceCMYK"), "{pdf}");
    // The alternate the tint transform gives at about half tint: half cyan, half yellow.
    let samples = sampled_functions(&conv.pdf);
    let half = samples.first().and_then(|s| s.chunks(4).nth(128)).expect("a sampled tint transform");
    assert!(half[0].abs_diff(128) <= 1 && half[1] == 0 && half[2].abs_diff(128) <= 1 && half[3] == 0, "{half:?}");
}

/// The plates of a converted EPS at 72 dpi (a pixel per point, row 0 at the top), and the ink
/// at a point of the EPS's default user space.
fn separate(body: &str) -> (craft_prepress::Plates, impl Fn(&craft_prepress::Plates, &str, f64, f64) -> u8 + use<>) {
    let c = eps_to_pdf(&eps(body), Limits::default()).unwrap();
    let plates = craft_prepress::plates(&c.pdf, 0, 72.0, &craft_prepress::Options::default()).unwrap();
    let [x0, _, _, y1] = c.bbox;
    let at = move |p: &craft_prepress::Plates, ink: &str, x: f64, y: f64| {
        let id = p.inks.lookup(ink).unwrap_or_else(|| panic!("no {ink} plate"));
        p.tint(id, (x - x0) as u32, (y1 - y) as u32).unwrap()
    };
    (plates, at)
}

#[test]
fn spot_inks_keep_their_plates_and_overprint_keeps_what_is_under_them() {
    // A cyan page; a Gold square overprinting it on the left, one knocking it out on the right.
    let (p, at) = separate(
        "1 0 0 0 setcmykcolor 10 20 100 50 rectfill
         [/Separation /Gold /DeviceCMYK { dup 0.3 mul exch 0 exch 0 } ] setcolorspace 1 setcolor
         true setoverprint 20 30 20 30 rectfill
         false setoverprint 70 30 20 30 rectfill",
    );
    let (left, right, page) = ((30.0, 45.0), (80.0, 45.0), (15.0, 25.0));
    assert!(at(&p, "Gold", left.0, left.1) > 250 && at(&p, "Gold", right.0, right.1) > 250, "both squares are on the Gold plate");
    assert_eq!(at(&p, "Gold", page.0, page.1), 0);
    assert!(at(&p, "Yellow", left.0, left.1) < 5, "the spot isn't separated as its CMYK alternate");
    assert!(at(&p, "Cyan", left.0, left.1) > 250, "the overprinting square leaves the cyan under it");
    assert!(at(&p, "Cyan", right.0, right.1) < 5, "the knockout square clears the cyan under it");
}

#[test]
fn devicen_colours_paint_each_colourant_plate() {
    let (p, at) = separate(
        "[/DeviceN [/Gold /Teal] /DeviceCMYK { pop 0 exch 0 0 } ] setcolorspace 0.5 1 setcolor
         20 30 20 30 rectfill",
    );
    let (gold, teal) = (at(&p, "Gold", 30.0, 45.0), at(&p, "Teal", 30.0, 45.0));
    assert!(gold > 0 && gold < teal && teal > 250, "Gold at half, Teal full: {gold} {teal}");
    assert!(at(&p, "Magenta", 30.0, 45.0) < 5, "the colourants aren't separated as their alternate");
}

#[test]
fn sampling_a_tint_transform_leaves_the_callers_operands() {
    // The transform returns three results for four: every sample would pop a caller operand.
    let (c, _) = run("0 1 299 { } for
         [/Separation /Gold /DeviceCMYK { pop 0 0 0 } ] setcolorspace 1 setcolor 10 20 10 10 rectfill
         count 299 ge { 0 0 1 0 setcmykcolor 60 20 5 5 rectfill } if");
    assert!(c.contains("0 0 1 0 k"), "only the paint itself takes an operand: {c}");
}

/// An uncoloured tiling pattern `S` whose cell is solid.
const SOLID_PATTERN: &str = "<< /PatternType 1 /PaintType 2 /TilingType 1 /BBox [0 0 4 4] /XStep 4 /YStep 4
     /PaintProc { pop 0 0 4 4 rectfill } >> matrix makepattern /S exch def";

#[test]
fn an_uncoloured_pattern_paints_in_each_spot_base_it_is_used_with() {
    let (p, at) = separate(&format!(
        "{SOLID_PATTERN}
         [/Pattern [/Separation /Gold /DeviceCMYK {{ dup dup dup }}]] setcolorspace 1 S setcolor 20 30 20 30 rectfill
         [/Pattern [/Separation /Teal /DeviceCMYK {{ dup dup dup }}]] setcolorspace 1 S setcolor 70 30 20 30 rectfill"
    ));
    assert!(at(&p, "Gold", 30.0, 45.0) > 250, "the first fill is Gold");
    assert!(at(&p, "Teal", 80.0, 45.0) > 250 && at(&p, "Gold", 80.0, 45.0) < 5, "the second is Teal, not the Gold cell again");
}

#[test]
fn an_uncoloured_pattern_keeps_spot_bases_apart_after_the_earlier_one_is_released() {
    // Each spot space is released (by a device space) before the next is made, so the next
    // can reuse the earlier one's memory, which allocators hand back at different rates: many
    // fills, each in a 10 by 10 square of the EPS, the inks taking turns. Each cell is its own.
    let inks = ["Gold", "Teal", "Plum"];
    let squares = (0..50).map(|i| (10.0 + 10.0 * (i % 10) as f64, 20.0 + 10.0 * (i / 10) as f64, inks[i % inks.len()]));
    let fills: String = squares
        .clone()
        .map(|(x, y, ink)| {
            format!(
                "[/Pattern [/Separation /{ink} /DeviceCMYK {{ dup dup dup }}]] setcolorspace 1 S setcolor
                 {} {} 8 8 rectfill /DeviceGray setcolorspace\n",
                x + 1.0,
                y + 1.0
            )
        })
        .collect();
    let (p, at) = separate(&format!("{SOLID_PATTERN}\n{fills}"));
    for (i, (x, y, ink)) in squares.enumerate() {
        let (x, y) = (x + 5.0, y + 5.0);
        assert!(at(&p, ink, x, y) > 250, "fill {i} is {ink}");
        for other in inks.iter().filter(|o| **o != ink) {
            assert!(at(&p, other, x, y) < 5, "fill {i} is {ink}, not another fill's {other} cell");
        }
    }
}

#[test]
fn a_pattern_cell_reused_under_another_overprint_state_follows_it() {
    // A cyan page; the same Gold pattern overprinting on the left and knocking out on the right.
    let (p, at) = separate(&format!(
        "1 0 0 0 setcmykcolor 10 20 100 50 rectfill {SOLID_PATTERN}
         [/Pattern [/Separation /Gold /DeviceCMYK {{ dup dup dup }}]] setcolorspace 1 S setcolor
         true setoverprint 20 30 20 30 rectfill false setoverprint 70 30 20 30 rectfill"
    ));
    assert!(at(&p, "Gold", 30.0, 45.0) > 250 && at(&p, "Gold", 80.0, 45.0) > 250, "both fills are Gold");
    assert!(at(&p, "Cyan", 30.0, 45.0) > 250, "the overprinting fill leaves the cyan under it");
    assert!(at(&p, "Cyan", 80.0, 45.0) < 5, "the knockout fill clears it");
}

#[test]
fn images_and_masks_become_xobjects() {
    let (c, conv) = run("gsave 10 20 translate 20 10 scale 2 1 8 [2 0 0 -1 0 1] <00ff> image grestore
                         gsave 40 20 translate 10 10 scale 0 0 1 setrgbcolor 8 1 true [8 0 0 -1 0 1] <f0> imagemask grestore
                         gsave 60 20 translate 10 10 scale 1 1 8 [1 0 0 -1 0 1] currentfile /ASCIIHexDecode filter false 3 colorimage
ff8000>
grestore");
    assert_eq!(c.matches("Do").count(), 3, "{c}");
    let pdf = String::from_utf8_lossy(&conv.pdf);
    assert!(pdf.contains("/ImageMask true") && pdf.contains("/DeviceRGB") && pdf.contains("/DeviceGray"), "{pdf}");
}

#[test]
fn type3_fonts_draw_their_glyphs() {
    let (c, _) = run("/T3 8 dict dup begin /FontType 3 def /FontMatrix [0.001 0 0 0.001 0 0] def /FontBBox [0 0 1000 1000] def
         /Encoding 256 array def 0 1 255 { Encoding exch /.notdef put } for Encoding 65 /A put
         /BuildChar { pop pop 600 0 0 0 500 500 setcachedevice 0 0 500 500 rectfill } def end def
         /T3 T3 definefont pop /T3 findfont 20 scalefont setfont 10 20 moveto (AA) show");
    // Two glyphs, the second 12 points (600 units at 20 pt) to the right.
    assert_eq!(c.lines().filter(|l| *l == "f").count(), 2, "{c}");
    assert!(!c.contains("/ActualText"), "Type 3 procedures are not synthetic text spans: {c}");
    assert!(c.contains("22 20 m"), "{c}");
}

#[test]
fn type3_glyph_paints_after_prior_outline_glyphs() {
    let ttf = tiny_ttf();
    let sfnts: String = ttf.chunks(64).map(|c| format!("<{}>\n", c.iter().map(|b| format!("{b:02x}")).collect::<String>())).collect();
    let (c, _) = run(&format!(
        "/T42 11 dict dup begin /FontType 42 def /FontMatrix [0.001 0 0 0.001 0 0] def /PaintType 0 def /FontBBox [0 0 1 1] def
         /Encoding 256 array def 0 1 255 {{ Encoding exch /.notdef put }} for Encoding 65 /A put
         /CharStrings 2 dict dup /.notdef 0 put dup /A 1 put def /sfnts [ {sfnts} ] def end /T42 exch definefont pop
         /T3 8 dict dup begin /FontType 3 def /FontMatrix [0.001 0 0 0.001 0 0] def /FontBBox [0 0 1000 700] def
         /Encoding 256 array def 0 1 255 {{ Encoding exch /.notdef put }} for Encoding 65 /A put
         /BuildChar {{ pop pop 1000 0 0 0 1000 700 setcachedevice 1 setgray 0 0 1000 700 rectfill }} def end /T3 exch definefont pop
         /T0 6 dict dup begin /FontType 0 def /FMapType 2 def /FontMatrix [1 0 0 1 0 0] def
         /FDepVector [ /T42 findfont /T3 findfont ] def end /T0 exch definefont pop
         /T0 findfont 20 scalefont setfont 10 10 moveto <00410141> show"
    ));
    let lines: Vec<&str> = c.lines().collect();
    let first_fill = lines.iter().position(|line| *line == "f").unwrap_or_else(|| panic!("outline fill missing: {c}"));
    let white_paint = lines.iter().position(|line| *line == "1 g").unwrap_or_else(|| panic!("Type 3 white paint missing: {c}"));
    let second_fill = lines
        .iter()
        .enumerate()
        .skip(white_paint + 1)
        .find(|(_, line)| **line == "f")
        .map(|(index, _)| index)
        .unwrap_or_else(|| panic!("Type 3 fill missing: {c}"));
    assert!(first_fill < white_paint && white_paint < second_fill, "glyph paints are out of order: {c}");
}

#[test]
fn type3_measurement_suppresses_nested_outline_painting() {
    let ttf = tiny_ttf();
    let sfnts: String = ttf.chunks(64).map(|c| format!("<{}>\n", c.iter().map(|b| format!("{b:02x}")).collect::<String>())).collect();
    let (c, _) = run(&format!(
        "/T42 11 dict dup begin /FontType 42 def /FontMatrix [0.001 0 0 0.001 0 0] def /PaintType 0 def /FontBBox [0 0 1 1] def
         /Encoding 256 array def 0 1 255 {{ Encoding exch /.notdef put }} for Encoding 65 /A put
         /CharStrings 2 dict dup /.notdef 0 put dup /A 1 put def /sfnts [ {sfnts} ] def end /T42 exch definefont pop
         /T3 8 dict dup begin /FontType 3 def /FontMatrix [0.001 0 0 0.001 0 0] def /FontBBox [0 0 1000 700] def
         /Encoding 256 array def 0 1 255 {{ Encoding exch /.notdef put }} for Encoding 65 /A put
         /BuildChar {{ pop pop 1000 0 0 0 1000 700 setcachedevice /T42 findfont 20 scalefont setfont 10 10 moveto (A) show }} def end /T3 exch definefont pop
         /T3 findfont 20 scalefont setfont (A) stringwidth pop pop 0 0 10 10 rectfill"
    ));
    assert_eq!(c.lines().filter(|line| *line == "f").count(), 1, "measurement painted nested outline text: {c}");
}

#[test]
fn a_string_made_a_file_runs_as_a_program() {
    // Adobe's idiom: `(code) 0 () /SubFileDecode filter cvx exec`.
    let (c, _) = run("(0.5 setgray 10 20 5 5 rectfill) 0 () /SubFileDecode filter cvx exec");
    assert!(c.contains("0.5 g"), "{c}");
}

#[test]
fn subfiledecode_exec_reads_the_following_program_lazily() {
    let (c, converted) = run("currentfile 0 () /SubFileDecode filter exec\n0 0 10 10 rectfill");
    assert!(converted.warnings.is_empty(), "{:?}", converted.warnings);
    assert_eq!(c.lines().filter(|line| *line == "f").count(), 1, "{c}");
}

#[test]
fn discarded_subfiledecode_skips_payload_without_materializing_it() {
    let payload = "x".repeat(8192);
    let bytes = eps(&format!("0 0 10 10 rectfill currentfile 0 (END) /SubFileDecode filter pop\n{payload}END"));
    let limits = Limits { memory: 4096, ..Limits::default() };
    let converted = eps_to_pdf(&bytes, limits).unwrap();
    assert!(!converted.warnings.iter().any(|warning| warning == "out of memory"), "{:?}", converted.warnings);
    assert!(converted.memory <= limits.memory, "{} bytes", converted.memory);
    let c = content(&converted.pdf);
    assert!(c.contains("0 0 m") && c.contains("10 10 l"), "{c}");
}

#[test]
fn pop_does_not_drain_a_subfiledecode_stream_with_another_reference() {
    let (c, converted) = run("currentfile 0 () /SubFileDecode filter 1 copy pop exec\n1 0 0 setrgbcolor 0 0 10 10 rectfill");
    assert!(converted.warnings.is_empty(), "{:?}", converted.warnings);
    assert!(c.contains("1 0 0 rg") && c.contains("0 0 m") && c.contains("10 10 l"), "{c}");
}

#[test]
fn predictor_and_reusable_stream_buffers_are_charged_before_retention() {
    let limits = Limits { memory: 4096, keep_unpainted: true, ..Limits::default() };
    let predictor = eps_to_pdf(
        &eps("10 20 1 1 rectfill () << /Predictor 12 /Colors 32 /BitsPerComponent 16 /Columns 1048576 >> /FlateDecode filter pop"),
        limits,
    )
    .unwrap();
    assert!(predictor.warnings.iter().any(|warning| warning == "out of memory"), "{:?}", predictor.warnings);
    assert!(predictor.memory <= limits.memory, "{} bytes", predictor.memory);

    let payload = "x".repeat(2500);
    let reusable = eps_to_pdf(&eps(&format!("10 20 1 1 rectfill ({payload}) /ReusableStreamDecode filter pop")), limits).unwrap();
    assert!(reusable.warnings.iter().any(|warning| warning == "out of memory"), "{:?}", reusable.warnings);
}

#[test]
fn empty_filter_source_records_are_charged_to_the_memory_limit() {
    let limits = Limits { memory: 4096, keep_unpainted: true, ..Limits::default() };
    let converted = eps_to_pdf(&eps("10 20 1 1 rectfill 100000 { () 0 () /SubFileDecode filter pop } repeat"), limits).unwrap();
    assert!(converted.warnings.iter().any(|warning| warning == "out of memory"), "{:?}", converted.warnings);
    assert!(converted.memory > limits.memory, "{} bytes", converted.memory);
    assert!(converted.steps < limits.steps, "the test hit the work limit first: {} steps", converted.steps);
}

#[test]
fn eexec_sections_run() {
    // `(1 0 0 setrgbcolor 10 20 5 5 rectfill) ` encrypted with the eexec key, as hex.
    let plain = b"1 0 0 setrgbcolor 10 20 5 5 rectfill currentfile closefile\n";
    let mut r: u16 = 55665;
    let mut hex = String::new();
    for &p in [1u8, 2, 3, 4].iter().chain(plain.iter()) {
        let c = p ^ (r >> 8) as u8;
        r = (u16::from(c).wrapping_add(r)).wrapping_mul(52845).wrapping_add(22719);
        hex.push_str(&format!("{c:02x}"));
    }
    let (c, _) = run(&format!("currentfile eexec\n{hex}\n0 1 0 setrgbcolor 20 20 5 5 rectfill"));
    assert!(c.contains("1 0 0 rg") && c.contains("0 1 0 rg"), "the program carries on after the section: {c}");
}

#[test]
fn completed_embedded_type1_fonts_get_a_fid_when_registered() {
    let plain = b"pop currentfile closefile\n";
    let mut r: u16 = 55665;
    let mut hex = String::new();
    for &p in [1u8, 2, 3, 4].iter().chain(plain.iter()) {
        let c = p ^ (r >> 8) as u8;
        r = (u16::from(c).wrapping_add(r)).wrapping_mul(52845).wrapping_add(22719);
        hex.push_str(&format!("{c:02x}"));
    }
    let body = format!(
        "/T 6 dict dup begin /FontName /T def /FontType 1 def /FontMatrix [0.001 0 0 0.001 0 0] def /Private 1 dict def end def
         T begin currentfile eexec\n{hex}\nT end
         T /FID known {{ 1 0 0 setrgbcolor 10 20 5 5 rectfill }} if"
    );
    let (content, _) = run(&body);
    assert!(content.contains("1 0 0 rg"), "the recovered font has a FID: {content}");
}

#[test]
fn repeated_eexec_font_searches_charge_the_operand_stack_work() {
    let plain = b"pop end currentfile closefile\n";
    let mut r: u16 = 55665;
    let mut hex = String::new();
    for &p in [1u8, 2, 3, 4].iter().chain(plain.iter()) {
        let c = p ^ (r >> 8) as u8;
        r = (u16::from(c).wrapping_add(r)).wrapping_mul(52845).wrapping_add(22719);
        hex.push_str(&format!("{c:02x}"));
    }
    let mut body = format!(
        "/T 6 dict dup begin /FontName /T def /FontType 1 def /FontMatrix [0.001 0 0 0.001 0 0] def /Private 1 dict def end def\nT begin {} ",
        "0 ".repeat(4096)
    );
    for _ in 0..16 {
        body.push_str(&format!("currentfile eexec\n{hex}\n"));
    }
    let limits = Limits { steps: 20_000, keep_unpainted: true, ..Limits::default() };
    let converted = eps_to_pdf(&eps(&body), limits).expect("bounded recovery keeps completed output");
    assert!(converted.warnings.iter().any(|warning| warning == "the program runs too long"), "{:?}", converted.warnings);
    assert!(converted.steps >= limits.steps, "stack search work was not charged: {}", converted.steps);
}

#[test]
fn hostile_programs_end_with_an_error_not_a_hang_or_panic() {
    let limits = Limits {
        steps: 200_000,
        memory: 64 << 20,
        stack_overflow_noop: false,
        skip_images: false,
        keep_unpainted: false,
        zero_division_zero: false,
        fallback_font: None,
    };
    for body in [
        "{ } loop",
        "/f { f } def f",
        "/f { 1 f } def f",
        "{ 1 } loop",
        "1000000000 array",
        "0 1 1e9 { pop } for",
        "[ 1 2",
        "/x 10 dict def x begin x begin",
        "100000 { gsave } repeat",
        "{ { { { { { stop } exec } exec } exec } exec } exec } loop",
        "(unterminated",
        "1 0 idiv",
        "mark { 0 0 moveto } 1000000 { dup exec } repeat",
        "currentfile 100000000 string readstring",
        "/A85 currentfile /ASCII85Decode filter def ~>",
        "0 0 moveto 1 1 1e300 1e300 0 0 curveto stroke",
        "[1e300 0 0 1e300 0 0] concat 0 0 1 1 rectfill",
    ] {
        let _ = eps_to_pdf(&eps(body), limits);
    }
    // Nothing painted and an error: no PDF, so the caller keeps the preview.
    assert!(eps_to_pdf(&eps("1 0 div"), limits).is_err());
    assert!(eps_to_pdf(b"%!PS-Adobe-3.0 EPSF-3.0\n0 0 1 1 rectfill\n", limits).is_err(), "no bounding box");
    assert!(eps_to_pdf(b"not postscript", limits).is_err());
}

#[test]
fn mutually_bound_executable_names_stop_at_a_bounded_depth() {
    let err = eps_to_pdf(&eps("/n /m cvx def /m /n cvx def n"), Limits::default()).unwrap_err();
    assert_eq!(err, "executable name resolution limit");
}

#[test]
fn a_file_in_a_name_is_data_until_executed() {
    // cairo keeps its image filter in a name and calls `status` and `flushfile` on it.
    let (c, _) = run("/f (0.5 setgray 10 20 5 5 rectfill) 0 () /SubFileDecode filter def f status pop f cvx exec");
    assert!(c.contains("0.5 g"), "{c}");
}

#[test]
fn smooth_shadings_become_pdf_shadings() {
    let (c, conv) = run("<< /ShadingType 2 /ColorSpace /DeviceCMYK /Coords [10 20 110 20] /Extend [true true]
                           /Function << /FunctionType 2 /Domain [0 1] /C0 [1 0 0 0] /C1 [0 0 1 0] /N 1 >> >> shfill
                         << /ShadingType 3 /ColorSpace [/Separation (Gold) /DeviceCMYK { dup 0.2 mul exch 0 exch 0 } ]
                           /Coords [60 45 0 60 45 20] /Function { } >> shfill");
    assert_eq!(c.matches(" sh").count(), 2, "{c}");
    let pdf = String::from_utf8_lossy(&conv.pdf);
    assert!(pdf.contains("/ShadingType 2") && pdf.contains("/ShadingType 3"), "{pdf}");
    // CMYK and a spot made of CMYK stay CMYK.
    assert_eq!(pdf.matches("/ColorSpace /DeviceCMYK").count(), 2, "{pdf}");
}

#[test]
fn shading_patterns_fill_their_path() {
    let (c, _) = run("<< /PatternType 2 /Shading << /ShadingType 2 /ColorSpace /DeviceRGB /Coords [0 0 100 0]
                         /Function << /FunctionType 2 /Domain [0 1] /C0 [1 0 0] /C1 [0 0 1] /N 1 >> >> >> matrix makepattern
                       setpattern 10 20 50 30 rectfill");
    assert!(c.contains("W") && c.contains(" sh"), "clipped to the rectangle, then shaded: {c}");
}

#[test]
fn mesh_shadings_keep_their_vertices() {
    // Two free-form triangles from an array, the second sharing an edge (flag 1).
    let (_, conv) = run("<< /ShadingType 4 /ColorSpace /DeviceRGB
                           /DataSource [0 10 20 1 0 0  0 110 20 0 1 0  0 60 70 0 0 1  1 110 70 1 1 0] >> shfill
                         << /ShadingType 6 /ColorSpace /DeviceGray /DataSource [0 10 20 10 30 10 40 10 50 20 50 30 50 40 50 50 50 50 40 50 30 50 20 40 20 30 20 20 20  0 0.3 0.6 1] >> shfill");
    let pdf = String::from_utf8_lossy(&conv.pdf);
    assert!(pdf.contains("/ShadingType 4") && pdf.contains("/ShadingType 6"), "{pdf}");
    // Malformed meshes draw what they hold, or nothing.
    for bad in [
        "<< /ShadingType 4 /ColorSpace /DeviceRGB /DataSource [0 1] >> shfill",
        "<< /ShadingType 7 /ColorSpace /DeviceGray /DataSource (abc) /BitsPerCoordinate 32 /BitsPerComponent 8 /BitsPerFlag 8 /Decode [0 1 0 1 0 1] >> shfill 0 0 1 1 rectfill",
    ] {
        let _ = eps_to_pdf(&eps(bad), Limits::default());
    }
}

/// A two-glyph TrueType font: .notdef (empty) and a 500 × 700 box at x 50, 600 wide, in
/// 1000 units to the em.
fn tiny_ttf() -> Vec<u8> {
    let be16 = |v: i32| (v as i16 as u16).to_be_bytes();
    // The box: one contour of four on-curve points, coordinates as 16-bit deltas.
    let mut glyph = Vec::new();
    for v in [1, 50, 0, 550, 700, 3] {
        glyph.extend(be16(v));
    }
    glyph.extend([0, 0]); // no instructions
    glyph.extend([1, 1, 1, 1]); // on-curve, long coordinates
    for dx in [50, 500, 0, -500] {
        glyph.extend(be16(dx));
    }
    for dy in [0, 0, 700, 0] {
        glyph.extend(be16(dy));
    }
    let mut head = Vec::new();
    head.extend(0x0001_0000u32.to_be_bytes());
    head.extend(0x0001_0000u32.to_be_bytes());
    head.extend(0u32.to_be_bytes());
    head.extend(0x5F0F_3CF5u32.to_be_bytes());
    head.extend(be16(0));
    head.extend(be16(1000));
    head.extend([0; 16]);
    for v in [0, 0, 600, 700, 0, 8, 2, 0, 0] {
        head.extend(be16(v));
    }
    let mut hhea = 0x0001_0000u32.to_be_bytes().to_vec();
    for v in [800, -200, 0, 600, 0, 0, 550, 1, 0, 0, 0, 0, 0, 0, 0, 2] {
        hhea.extend(be16(v));
    }
    let mut maxp = 0x0000_5000u32.to_be_bytes().to_vec();
    maxp.extend(be16(2));
    let mut hmtx = Vec::new();
    for v in [500, 0, 600, 50] {
        hmtx.extend(be16(v));
    }
    let mut loca = Vec::new();
    for v in [0, 0, glyph.len() as i32 / 2] {
        loca.extend(be16(v));
    }
    let tables: [(&[u8; 4], Vec<u8>); 6] = [(b"glyf", glyph), (b"head", head), (b"hhea", hhea), (b"hmtx", hmtx), (b"loca", loca), (b"maxp", maxp)];
    let mut out = 0x0001_0000u32.to_be_bytes().to_vec();
    out.extend(be16(tables.len() as i32));
    out.extend([0; 6]);
    let mut at = 12 + 16 * tables.len();
    let mut body = Vec::new();
    for (tag, data) in &tables {
        out.extend(*tag);
        out.extend(0u32.to_be_bytes());
        out.extend((at as u32).to_be_bytes());
        out.extend((data.len() as u32).to_be_bytes());
        let mut d = data.clone();
        d.resize(data.len().div_ceil(4) * 4, 0);
        at += d.len();
        body.extend(d);
    }
    out.extend(body);
    out
}

fn fallback_tiny_ttf(_: &[u8]) -> Option<&'static [u8]> {
    static FONT: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    Some(FONT.get_or_init(tiny_ttf).as_slice())
}

#[test]
fn fallback_font_bytes_are_charged_before_copying() {
    let limits = Limits { memory: 256, fallback_font: Some(fallback_tiny_ttf), ..Limits::default() };
    let error = eps_to_pdf(&eps("/Missing findfont pop"), limits).unwrap_err();
    assert_eq!(error, "out of memory");
}

#[test]
fn actual_text_uses_the_selected_encoding_and_omits_unknown_names() {
    let (content, _) = run("/F /Helvetica findfont def F /Encoding get 65 /B put F 10 scalefont setfont 10 20 moveto (A) show");
    assert!(content.contains("/ActualText (B)"), "{content}");

    let (content, _) = run("/F /Helvetica findfont def F /Encoding get 65 /customGlyph put F 10 scalefont setfont 10 20 moveto (A) show");
    assert!(!content.contains("/ActualText"), "{content}");
}

#[test]
fn composite_show_only_omits_text_for_selected_type3_glyphs() {
    let setup = "/T3 8 dict dup begin /FontType 3 def /FontMatrix [0.001 0 0 0.001 0 0] def /FontBBox [0 0 1000 1000] def /Encoding 256 array def 0 1 255 { Encoding exch /.notdef put } for Encoding 65 /A put /BuildChar { pop pop 600 0 0 0 500 500 setcachedevice 0 0 500 500 rectfill } def end def /T3 T3 definefont pop /T0 8 dict dup begin /FontType 0 def /FMapType 2 def /FontMatrix [1 0 0 1 0 0] def /Encoding 256 array def 0 1 255 { Encoding exch /A put } for /FDepVector [ /Helvetica findfont /T3 findfont ] def end /T0 exch definefont pop /T0 findfont 20 scalefont setfont 10 20 moveto ";
    let (standard, _) = run(&format!("{setup} <0041> show"));
    assert!(standard.contains("/ActualText (AA)"), "{standard}");
    let (mixed, _) = run(&format!("{setup} <00410141> show"));
    assert!(!mixed.contains("/ActualText"), "{mixed}");
    assert!(mixed.lines().any(|line| line == "f"), "the Type 3 glyph is still painted: {mixed}");
}

#[test]
fn actual_text_starts_after_persistent_clip() {
    let (content, _) = run(
        "newpath 0 0 moveto 50 0 lineto 50 50 lineto closepath clip newpath /Helvetica findfont 12 scalefont setfont 10 10 moveto (Hi) show 0 0 100 100 rectfill",
    );
    let clip = content.find("\nW\n").unwrap();
    let span = content.find("/ActualText (Hi)").unwrap();
    let end = content.find("EMC").unwrap();
    let restore = content.rfind("\nQ").unwrap();
    assert!(clip < span && span < end && end < restore, "{content}");
}

#[test]
fn text_paint_keeps_completed_glyphs_when_a_later_glyph_hits_the_work_limit() {
    let ttf = tiny_ttf();
    let sfnts: String = ttf.chunks(64).map(|c| format!("<{}>\n", c.iter().map(|b| format!("{b:02x}")).collect::<String>())).collect();
    let body = format!(
        "/T42 11 dict dup begin /FontType 42 def /FontMatrix [1 0 0 1 0 0] def /PaintType 0 def /FontBBox [0 0 1 1] def
         /Encoding 256 array def 0 1 255 {{ Encoding exch /.notdef put }} for Encoding 65 /A put
         /CharStrings 2 dict dup /.notdef 0 put dup /A 1 put def /sfnts [ {sfnts} ] def end definefont
         20 scalefont setfont 10 20 moveto (AA) show"
    );
    let bytes = eps(&body);
    let complete = eps_to_pdf(&bytes, Limits::default()).unwrap();
    let mut found_prefix = false;
    for steps in (complete.steps.saturating_sub(100))..complete.steps {
        let limits = Limits { steps, keep_unpainted: true, ..Limits::default() };
        let Ok(converted) = eps_to_pdf(&bytes, limits) else { continue };
        if converted.warnings.iter().any(|warning| warning == "the program runs too long") {
            let content = content(&converted.pdf);
            if content.lines().filter(|line| *line == "f").count() == 1 {
                found_prefix = true;
                break;
            }
        }
    }
    assert!(found_prefix, "no partial PDF retained the first completed glyph");
}

#[test]
fn type42_fonts_draw_their_truetype_glyphs() {
    let ttf = tiny_ttf();
    // sfnts strings split at an even length below the string limit.
    let sfnts: String = ttf.chunks(64).map(|c| format!("<{}>\n", c.iter().map(|b| format!("{b:02x}")).collect::<String>())).collect();
    let (c, _) = run(&format!(
        "/T42 11 dict dup begin /FontType 42 def /FontMatrix [1 0 0 1 0 0] def /PaintType 0 def /FontBBox [0 0 1 1] def
         /Encoding 256 array def 0 1 255 {{ Encoding exch /.notdef put }} for Encoding 65 /A put
         /CharStrings 2 dict dup /.notdef 0 put dup /A 1 put def /sfnts [ {sfnts} ] def end definefont
         20 scalefont setfont 10 20 moveto (AA) show"
    ));
    // Each glyph is filled independently; 1 point (50 units at 20 pt) in, the second 12 points on.
    assert_eq!(c.lines().filter(|l| *l == "f").count(), 2, "{c}");
    assert_eq!(c.lines().filter(|l| *l == "EMC").count(), 1, "{c}");
    assert!(c.contains("11 20 m") && c.contains("23 20 m"), "{c}");
}

/// A CFF INDEX of `items` (4-byte offsets).
fn cff_index(items: &[Vec<u8>]) -> Vec<u8> {
    let mut out = (items.len() as u16).to_be_bytes().to_vec();
    if items.is_empty() {
        return out;
    }
    out.push(4);
    let mut off = 1u32;
    out.extend(off.to_be_bytes());
    for it in items {
        off += it.len() as u32;
        out.extend(off.to_be_bytes());
    }
    for it in items {
        out.extend(it);
    }
    out
}

/// A DICT integer operand in its five-byte form (so offsets don't change the length).
fn cff_int(v: i32) -> Vec<u8> {
    [vec![29], v.to_be_bytes().to_vec()].concat()
}

/// A one-glyph CFF font set: glyph 1 is a 500 × 700 box, 600 wide. CID-keyed fonts give it CID 5.
fn tiny_cff(cid: bool) -> Vec<u8> {
    let n = |v: i32| vec![(v + 139) as u8];
    let box_glyph =
        [n(-100), n(50), n(0), vec![21], vec![247, 136], n(0), vec![5], n(0), vec![248, 80], vec![5], vec![251, 136], n(0), vec![5], vec![14]]
            .concat();
    // 600 = width as the first (odd) operand: nominalWidthX 700 → −100.
    let charstrings = cff_index(&[vec![14], box_glyph]);
    let charset = if cid { vec![0, 0, 5] } else { vec![0, 0, 34] };
    let private = [cff_int(700), vec![21]].concat();
    let strings = cff_index(&[b"Adobe".to_vec(), b"Identity".to_vec()]);
    let head = vec![1, 0, 4, 4];
    let names = cff_index(&[b"T".to_vec()]);
    // Lay out: header, names, top dict, strings, gsubrs, charset, charstrings, private, [fdarray, fdselect].
    let top_len = |extra: usize| 1 + 2 + 4 + 4 + (5 + 1) * 2 + (5 + 5 + 1) + extra;
    let extra = if cid { 5 + 5 + 5 + 2 + 5 + 2 + 5 + 2 + 5 + 2 } else { 0 };
    let top_index_len = 2 + 1 + 8 + (top_len(extra) - 11);
    let mut at = head.len() + names.len() + top_index_len + strings.len() + 2;
    let charset_at = at;
    at += charset.len();
    let cs_at = at;
    at += charstrings.len();
    let priv_at = at;
    at += private.len();
    let fd_private = private.clone();
    let fd_dict = [cff_int(fd_private.len() as i32), cff_int(priv_at as i32), vec![18]].concat();
    let fdarray = cff_index(&[fd_dict]);
    let fdarray_at = at;
    at += fdarray.len();
    let fdselect_at = at;
    let fdselect = vec![0, 0, 0];
    let mut top =
        [cff_int(charset_at as i32), vec![15], cff_int(cs_at as i32), vec![17], cff_int(private.len() as i32), cff_int(priv_at as i32), vec![18]]
            .concat();
    if cid {
        top = [
            cff_int(391),
            cff_int(392),
            cff_int(0),
            vec![12, 30],
            cff_int(6),
            vec![12, 34],
            cff_int(fdarray_at as i32),
            vec![12, 36],
            cff_int(fdselect_at as i32),
            vec![12, 37],
            top,
        ]
        .concat();
    }
    let tops = cff_index(&[top]);
    let mut out = [head, names, tops, strings, vec![0, 0]].concat();
    assert_eq!(out.len(), charset_at, "layout");
    out.extend(charset);
    out.extend(charstrings);
    out.extend(private);
    if cid {
        out.extend(fdarray);
        out.extend(fdselect);
    }
    out
}

fn startdata_eps(cff: &[u8], body: &str) -> Vec<u8> {
    let mut v =
        format!("%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 10 20 110 70\n/FontSetInit /ProcSet findresource begin\n/T {} StartData ", cff.len())
            .into_bytes();
    v.extend_from_slice(cff);
    v.extend_from_slice(format!("\n{body}\n%%EOF\n").as_bytes());
    v
}

#[test]
fn cff_fonts_from_startdata_draw_their_glyphs() {
    let c = content(
        &eps_to_pdf(&startdata_eps(&tiny_cff(false), "/T findfont 10 scalefont setfont 10 20 moveto (AA) show"), Limits::default()).unwrap().pdf,
    );
    assert_eq!(c.lines().filter(|l| *l == "f").count(), 2, "{c}");
    assert_eq!(c.lines().filter(|l| *l == "EMC").count(), 1, "{c}");
    // The box starts 0.5 points (50 units) in; the second glyph 6 points (600 units) on.
    assert!(c.contains("10.5 20 m") && c.contains("16.5 20 m"), "{c}");
}

/// Each size of a Type 1 or CFF font runs the glyph's program again and keeps a path of its own.
#[test]
fn each_size_of_a_type1_or_cff_font_pays_for_its_glyphs() {
    // Fonts `a` and `b` are two sizes. The glyph is measured in `a`, then in `then`.
    let measure = |font: &str, text: &str, then: &str| {
        format!(
            "/F {{ {font} }} def /a F def /b F def a setfont {text} stringwidth pop pop
             {then} setfont {text} stringwidth pop pop 0 0 1 1 rectfill"
        )
    };
    let named = |then: &str| measure("/T findfont 1 scalefont", "(A)", then);
    let cff = |then: &str| startdata_eps(&tiny_cff(false), &named(then));
    let cid = |then: &str| {
        let font = "/U /Identity-H [/T /CIDFont findresource 1 scalefont] composefont";
        startdata_eps(&tiny_cff(true), &measure(font, "<0005>", then))
    };
    let type1 = |then: &str| {
        let font = "/T << /FontType 1 /FontMatrix [0.001 0 0 0.001 0 0] /Encoding 256 array dup 65 /A put /Private << /lenIV -1 >>
                    /CharStrings << /A <8bef0d8b8b15ef06ef07090e> >> >> definefont pop";
        eps(&format!("{font} {}", named(then)))
    };
    let used = |program: Vec<u8>| {
        let done = eps_to_pdf(&program, Limits::default()).unwrap();
        assert!(done.warnings.is_empty(), "{:?}", done.warnings);
        (done.steps, done.memory)
    };
    for (kind, same, other) in [("CFF", cff("a"), cff("b")), ("CFF with CIDs", cid("a"), cid("b")), ("Type 1", type1("a"), type1("b"))] {
        let (same, other) = (used(same), used(other));
        assert!(other.0 > same.0 && other.1 > same.1, "{kind}: {same:?} {other:?}");
    }
}

#[test]
fn cid_fonts_draw_through_cmaps() {
    let body = "/T-Identity-H findfont 10 scalefont setfont 10 20 moveto <00050005> show
                /CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapName /One-H def
                1 begincodespacerange <00> <ff> endcodespacerange 1 begincidchar <41> 5 endcidchar
                endcmap CMapName currentdict /CMap defineresource pop end end
                /U /One-H [/T] composefont pop /U findfont 10 scalefont setfont 10 40 moveto (AA) show";
    let c = content(&eps_to_pdf(&startdata_eps(&tiny_cff(true), body), Limits::default()).unwrap().pdf);
    assert_eq!(c.lines().filter(|l| *l == "f").count(), 4, "{c}");
    assert_eq!(c.lines().filter(|l| *l == "EMC").count(), 0, "{c}");
    assert!(c.contains("16.5 20 m") && c.contains("16.5 40 m"), "{c}");
    // Broken font data is a warning, not a failure.
    let r = eps_to_pdf(&startdata_eps(b"\x01\x00\x04\x04\xff\xff\xff", "0 0 1 1 rectfill"), Limits::default()).unwrap();
    assert!(r.warnings.iter().any(|w| w.contains("CFF")), "{:?}", r.warnings);
}

#[test]
fn tiling_patterns_become_pdf_patterns() {
    let (c, conv) = run("<< /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 10 10] /XStep 10 /YStep 10
                            /PaintProc { pop 1 0 0 setrgbcolor 0 0 5 5 rectfill } >> matrix makepattern setpattern
                          10 20 50 30 rectfill
                          << /PatternType 1 /PaintType 2 /TilingType 1 /BBox [0 0 4 4] /XStep 4 /YStep 4
                            /PaintProc { pop 1 0 0 setrgbcolor 0 0 2 4 rectfill } >> matrix makepattern /S exch def
                          [/Pattern /DeviceCMYK] setcolorspace 0 1 0 0 S setcolor 60 20 40 30 rectfill");
    assert!(c.contains("/Pattern cs") && c.contains("/P0 scn") && c.contains("/P1 scn"), "{c}");
    let pdf = String::from_utf8_lossy(&conv.pdf);
    assert!(pdf.contains("/PatternType 1") && pdf.contains("/XStep 10"), "{pdf}");
    // A cell that fails or nests too deeply ends cleanly.
    for bad in [
        "<< /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 1 1] /XStep 0 /YStep 1 /PaintProc { pop } >> matrix makepattern setpattern 0 0 1 1 rectfill",
        "/P << /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 1 1] /XStep 1 /YStep 1 /PaintProc { pop P setpattern 0 0 1 1 rectfill } >> matrix makepattern def P setpattern 0 0 1 1 rectfill",
        "<< /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 1 1] /XStep 1 /YStep 1 /PaintProc { 1 0 div } >> matrix makepattern setpattern 0 0 1 1 rectfill",
    ] {
        let _ = eps_to_pdf(&eps(bad), Limits::default());
    }
}

#[test]
fn strokepath_outlines_the_stroke() {
    // A 4-point butt-capped line from (10,20) to (60,20): its outline is the band y 18–22.
    let (c, _) = run("newpath 10 30 moveto 60 30 lineto 4 setlinewidth strokepath 0 setgray fill");
    assert!(c.lines().any(|l| l == "f"), "{c}");
    assert!(!c.contains(" S\n") && !c.lines().any(|l| l == "S"), "filled, not stroked: {c}");
    for y in ["28", "32"] {
        assert!(c.contains(&format!(" {y} l")) || c.contains(&format!(" {y} m")), "edge at y={y}: {c}");
    }
    // Dashes split it; a path through a degenerate matrix ends empty; a clip to a stroke works.
    let (c, _) = run("newpath 10 30 moveto 110 30 lineto 2 setlinewidth [10 10] 0 setdash strokepath fill");
    assert!(c.matches(" m").count() >= 5, "five dashes: {c}");
    let _ = run("[0 0 0 0 0 0] concat newpath 0 0 moveto 1 1 lineto strokepath fill");
    let (c, _) = run("newpath 10 30 moveto 100 30 lineto 10 setlinewidth strokepath clip newpath 10 20 100 50 rectfill");
    assert!(c.contains("W"), "{c}");
}

#[test]
fn vertical_cid_text_runs_down_from_its_vertical_origin() {
    let body = "/T-Identity-V findfont 10 scalefont setfont 10 40 moveto <00050005> show";
    let c = content(&eps_to_pdf(&startdata_eps(&tiny_cff(true), body), Limits::default()).unwrap().pdf);
    // v = (300, 880) units: the glyph's origin is 3 left and 8.8 below the point; the second
    // glyph is one em (10) lower. The box starts 0.5 in from its origin.
    assert!(c.contains("7.5 31.2 m") && c.contains("7.5 21.2 m"), "{c}");
    // A CMap program can make a font vertical too.
    let body = "/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapName /V1 def /WMode 1 def
                1 begincodespacerange <00> <ff> endcodespacerange 1 begincidchar <41> 5 endcidchar
                endcmap CMapName currentdict /CMap defineresource pop end end
                /U /V1 [/T] composefont pop /U findfont 10 scalefont setfont 10 40 moveto (AA) show";
    let c = content(&eps_to_pdf(&startdata_eps(&tiny_cff(true), body), Limits::default()).unwrap().pdf);
    assert!(c.contains("7.5 31.2 m") && c.contains("7.5 21.2 m"), "{c}");
}

#[test]
fn a_tiny_dash_on_a_long_path_draws_solid() {
    let body = "newpath 0 30 moveto 100000 30 lineto [0.0001] 0 setdash";
    let (c, _) = run(&format!("{body} stroke"));
    assert!(!c.contains(" d\n") && !c.contains("] 0 d"), "{c}");
    let (c, _) = run(&format!("{body} strokepath fill"));
    assert!(c.matches(" m").count() < 10, "{}", &c[..c.len().min(300)]);
}

#[test]
fn metrics_without_two_numbers_dont_underflow() {
    // `[/a /b]` has two elements but no numbers: the width index used to go below zero.
    let (c, _) = run("/Helvetica findfont dup length 1 add dict copy dup /Metrics << /A [/a /b] /B [7] >> put
                      /H exch definefont 10 scalefont setfont 10 20 moveto (AB) show 10 20 1 1 rectfill");
    assert!(c.contains("re") || c.contains(" m"), "{c}");
}

#[test]
fn work_in_proportion_to_operands_counts_against_the_limits() {
    let limits = Limits {
        steps: 200_000,
        memory: 8 << 20,
        stack_overflow_noop: false,
        skip_images: false,
        keep_unpainted: false,
        zero_division_zero: false,
        fallback_font: None,
    };
    let ends = |body: &str| {
        let r = eps_to_pdf(&eps(&format!("10 20 1 1 rectfill {body}")), limits).expect("what was painted is kept");
        let w = r.warnings.join(" ");
        assert!(w.contains("too long") || w.contains("memory") || w.contains("too much data"), "{body}: {w}");
        // It stops at the charge that crosses the limit: overshoot is one operand's worth at most.
        assert!(r.steps <= limits.steps + 1_000_000 || r.memory > limits.memory, "{body}: {} steps", r.steps);
    };
    // Each would take seconds to minutes in a few steps without its charge.
    ends("/h 1000000 string def /n 500 string def { h n search pop pop } loop");
    ends("100000 { 0 } repeat { 100000 copy 100000 { pop } repeat } loop");
    ends("/a 4000000 string def /b 4000000 string def { a b eq pop } loop");
    ends("newpath 0 0 moveto 100000 { 1 0 rlineto } repeat { gsave grestore } loop");
    ends("{ 4000000 string pop } loop");
    ends("/d 100000 dict def 0 1 99999 { d exch 0 put } for { d { pop pop } forall } loop");
    ends("/Helvetica findfont 10 scalefont setfont /s 1000000 string def { 0 0 moveto s show } loop");
    ends("mark 100000 { 0 } repeat { counttomark pop } loop");
    // Reading counts: a stream decoded over and over.
    let z = miniz_oxide::deflate::compress_to_vec_zlib(&vec![0u8; 1 << 20], 9);
    let hex: String = z.iter().map(|b| format!("{b:02x}")).collect();
    ends(&format!("/z <{hex}> def {{ z /FlateDecode filter dup 2000000 string readstring pop pop closefile }} loop"));
    // Tiny programs that only loop still end at the step limit.
    ends("{ } loop");
}

#[test]
fn the_web_gets_smaller_default_limits() {
    let l = Limits::default();
    if cfg!(target_arch = "wasm32") {
        assert!(l.memory <= 256 << 20 && l.steps <= 20_000_000);
    } else {
        assert!(l.memory <= 1 << 30 && l.steps <= 50_000_000);
    }
}

#[test]
fn restore_undoes_dictionary_changes() {
    let (_, conv) = run("/Depth 2 dict def Depth /open 0 put \
         /enter { save Depth /open get 1 add dup 8 gt { rangecheck } if Depth exch /open exch put } def \
         1 1 50 { pop enter 0 0 1 1 rectfill restore } for \
         Depth /open get 0 eq { 10 10 5 5 rectfill } if");
    assert!(conv.warnings.is_empty(), "{:?}", conv.warnings);

    let (c, conv) = run("/a 1 def /d 2 dict def d /k 1 put save /a 2 def /b 3 def d /k 2 put d /k undef \
         1 dict dup /z 9 put d copy pop /a 4 store restore \
         a 1 eq /b where not and d /k get 1 eq and d /z known not and { 0 0 10 10 rectfill } if");
    assert!(conv.warnings.is_empty(), "{:?}", conv.warnings);
    assert!(c.lines().any(|l| l == "f"), "{c}");

    let (c, _) = run("save dup restore { restore } stopped { 0 0 10 10 rectfill } if");
    assert!(c.lines().any(|l| l == "f"), "{c}");
}

#[test]
fn prolog_keeps_builtin_cmyk_with_where() {
    let (c, conv) = run("/setcmykcolor where { pop } { /setcmykcolor { pop pop pop pop 0 1 0 setrgbcolor } def } ifelse \
         0 1 1 0 setcmykcolor 0 0 10 10 rectfill");
    assert!(conv.warnings.is_empty(), "{:?}", conv.warnings);
    assert!(c.contains("0 1 1 0 k\n"), "{c}");

    let (c, conv) = run("0.1 0.2 0.3 0.4 setcmykcolor currentcmykcolor \
         0.4 eq exch 0.3 eq and exch 0.2 eq and exch 0.1 eq and { 0 0 10 10 rectfill } if");
    assert!(conv.warnings.is_empty(), "{:?}", conv.warnings);
    assert!(c.lines().any(|l| l == "f"), "{c}");
}

#[test]
fn readline_partial_line_and_eof() {
    let (c, conv) = run("/s 16 string def currentfile 0 (END) /SubFileDecode filter s readline\n\
         okEND { (ok) eq { 0 0 10 10 rectfill } if } { pop } ifelse");
    assert!(conv.warnings.is_empty(), "{:?}", conv.warnings);
    assert!(c.lines().any(|l| l == "f"), "{c}");

    let (c, conv) = run("/s 16 string def currentfile 0 (END) /SubFileDecode filter s readline\n\
         END not exch length 0 eq and { 0 0 10 10 rectfill } if");
    assert!(conv.warnings.is_empty(), "{:?}", conv.warnings);
    assert!(c.lines().any(|l| l == "f"), "{c}");
}

fn a85(data: &[u8]) -> String {
    let mut out = String::new();
    for group in data.chunks(4) {
        let mut four = [0u8; 4];
        four[..group.len()].copy_from_slice(group);
        let v = u32::from_be_bytes(four);
        let digits = [85u32.pow(4), 85u32.pow(3), 85 * 85, 85, 1].map(|p| char::from(b'!' + (v / p % 85) as u8));
        out.extend(&digits[..=group.len()]);
    }
    out + "\r\n~>"
}

/// Images as Illustrator writes them: procedures read exactly the samples, a row of one
/// component at a time, and the end markers of the filters follow in the file.
#[test]
fn an_image_read_by_procedures_steps_over_the_end_markers_of_its_filters() {
    let samples: Vec<u8> = (1..=16).map(|v| v * 15).collect();
    let run_length = [&[15u8], &samples[..], &[128]].concat();
    let flate = miniz_oxide::deflate::compress_to_vec_zlib(&samples, 6);
    let lzw = weezl::encode::Encoder::with_tiff_size_switch(weezl::BitOrder::Msb, 8).encode(&samples).unwrap();
    let hex = |d: &[u8]| d.iter().map(|b| format!("{b:02x}")).collect::<String>() + "\n>";
    for (filters, data) in [
        ("/ASCIIHexDecode filter", hex(&samples)),
        ("/ASCII85Decode filter", a85(&samples)),
        ("/ASCII85Decode filter", a85(&samples).replace("~>", "~\r\n>")),
        ("/ASCIIHexDecode filter /RunLengthDecode filter", hex(&run_length)),
        ("/ASCII85Decode filter /RunLengthDecode filter", a85(&run_length)),
        ("/ASCII85Decode filter /FlateDecode filter", a85(&flate)),
        ("/ASCII85Decode filter /LZWDecode filter", a85(&lzw)),
    ] {
        // Read by procedures, by the operator itself (all together, and a component at a time), and as
        // two images from one filter.
        for draw in [
            "2 2 8 [2 0 0 -2 0 2] {f s readstring pop} dup dup dup true 4 colorimage",
            "2 2 8 [2 0 0 -2 0 2] f false 4 colorimage",
            "2 2 8 [2 0 0 -2 0 2] f f f f true 4 colorimage",
            "2 { 2 1 8 [2 0 0 -1 0 1] {f s readstring pop} dup dup dup true 4 colorimage } repeat",
        ] {
            let (c, converted) = run(&format!(
                "/f currentfile {filters} def /s 2 string def gsave 20 20 scale {{ {draw} }} exec\n{data}\ngrestore 0 0 10 10 rectfill"
            ));
            assert!(converted.warnings.is_empty(), "{filters} {draw}: {:?}", converted.warnings);
            assert_eq!(c.lines().filter(|l| *l == "f").count(), 1, "{filters} {draw}: {c}");
            // Every sample is there, and none was taken twice or lost to the look ahead.
            assert_eq!(image_samples(&converted.pdf), painted(draw, &samples), "{filters} {draw}");
        }
    }
}

/// The decoded samples of a PDF's image XObjects, in the order they were written.
fn image_samples(pdf: &[u8]) -> Vec<u8> {
    let find = |from: usize, what: &[u8]| pdf[from..].windows(what.len()).position(|w| w == what).map(|p| from + p);
    let (mut out, mut at) = (Vec::new(), 0);
    while let Some(image) = find(at, b"/Subtype /Image") {
        let s = find(image, b"stream").unwrap() + 6;
        let s = s + if pdf[s] == b'\r' { 2 } else { 1 };
        let e = find(s, b"endstream").unwrap();
        out.extend(miniz_oxide::inflate::decompress_to_vec_zlib(&pdf[s..e]).unwrap());
        at = e;
    }
    out
}

/// The samples as `draw` paints them: with a source per component, each gives a row of one component at a time, and the
/// PDF holds the four components of each pixel together.
fn painted(draw: &str, samples: &[u8]) -> Vec<u8> {
    if draw.contains("false 4 colorimage") {
        return samples.to_vec();
    }
    samples.chunks(8).flat_map(|row| (0..2).flat_map(move |x| (0..4).map(move |c| row[c * 2 + x]))).collect()
}

/// Only an end marker is stepped over: the rest of the data, or a program that follows data
/// without a marker, is left to be read.
#[test]
fn a_filled_string_leaves_what_is_not_an_end_marker() {
    let (c, converted) = run("/f (4142 4344>) /ASCIIHexDecode filter def /s 2 string def \
                              f s readstring pop pop f s readstring pop (CD) eq f s readstring exch pop not and { 0 0 10 10 rectfill } if");
    assert!(converted.warnings.is_empty(), "{:?}", converted.warnings);
    assert_eq!(c.lines().filter(|l| *l == "f").count(), 1, "{c}");
    let (c, converted) = run("currentfile /ASCIIHexDecode filter 2 string readstring 4142 pop pop 0 0 10 10 rectfill");
    assert!(converted.warnings.is_empty(), "{:?}", converted.warnings);
    assert_eq!(c.lines().filter(|l| *l == "f").count(), 1, "{c}");
    // Whitespace that no marker follows is the program's too.
    let (c, converted) = run("{ currentfile /ASCIIHexDecode filter 2 string readstring pop pop \
                              currentfile 3 string readstring pop (  Y) eq { 0 0 10 10 rectfill } if } exec 4142  Y");
    assert!(converted.warnings.is_empty(), "{:?}", converted.warnings);
    assert_eq!(c.lines().filter(|l| *l == "f").count(), 1, "{c}");
}

/// A `~` with no `>` after it is the program's.
#[test]
fn a_filled_string_leaves_a_name_that_starts_with_a_tilde() {
    let (c, converted) = run("/~paint { 0 0 10 10 rectfill } def \
                              { currentfile /ASCII85Decode filter 4 string readstring pop pop } exec\n!!!!!~paint");
    assert!(converted.warnings.is_empty(), "{:?}", converted.warnings);
    assert_eq!(c.lines().filter(|l| *l == "f").count(), 1, "{c}");
}

/// Looking for an end marker reads a limited way ahead, however long the whitespace is.
#[test]
fn the_look_ahead_for_an_end_marker_is_limited() {
    use super::source::{FilterParams, Source, Sources};
    let data = [b"41".to_vec(), vec![b' '; 1 << 20], b"Y".to_vec()].concat();
    let mut srcs = Sources::default();
    let file = srcs.add(Source::bytes(data.clone()));
    let (filter, _) = srcs.filter(file, b"ASCIIHexDecode", &FilterParams::default(), usize::MAX).unwrap();
    let filter = srcs.add(filter);
    assert_eq!(srcs.read(filter), Some(b'A'));
    srcs.settle(filter);
    assert!(srcs.read < data.len() as u64 / 16, "{}", srcs.read);
    assert_eq!(srcs.position(file), Some(2));
}

/// Looking for an end marker does not use up what may still be read.
#[test]
fn looking_for_an_end_marker_does_not_exhaust_the_reads() {
    use super::source::{FilterParams, Source, Sources};
    let mut srcs = Sources::default();
    let file = srcs.add(Source::bytes(b"41    Y".to_vec()));
    let (filter, _) = srcs.filter(file, b"ASCIIHexDecode", &FilterParams::default(), usize::MAX).unwrap();
    let filter = srcs.add(filter);
    assert_eq!(srcs.read(filter), Some(b'A'));
    srcs.max_read = srcs.read + 2;
    srcs.settle(filter);
    assert!(!srcs.exhausted);
    assert_eq!(srcs.position(file), Some(2));
}

/// A look ahead that stops short in a file beneath leaves the filters over it as they were, for
/// every filter that can sit there: the data that follows is all still read.
#[test]
fn a_look_ahead_that_stops_short_in_a_filter_beneath_loses_nothing() {
    use super::source::{FilterParams, Source, Sources};
    let hex = |d: &[u8]| d.iter().map(|b| format!("{b:02x}")).collect::<String>().into_bytes();
    let gap = vec![b' '; 1 << 16];
    let flate = miniz_oxide::deflate::compress_to_vec_zlib(b"\x00A\x00B\x80", 6);
    let digits = a85(b"\x00A\x00B").replace("\r\n~>", "").into_bytes();
    let (first, rest) = digits.split_at(5.min(digits.len()));
    for (name, beneath, data) in [
        // `00 41`, the whitespace, then another run and the end of the data.
        ("hex", &[b"ASCIIHexDecode".as_slice()][..], [&b"0041"[..], &gap, b"004280>"].concat()),
        ("half a digit pair", &[b"ASCIIHexDecode"], [&b"00410"[..], &gap, b"04280>"].concat()),
        ("ascii85", &[b"ASCII85Decode"], [first, &gap, rest, b"J,~>"].concat()),
        ("hex over a sub-file", &[b"SubFileDecode", b"ASCIIHexDecode"], [&b"0041"[..], &gap, b"004280>"].concat()),
        ("flate over hex", &[b"ASCIIHexDecode", b"FlateDecode"], [hex(&flate), gap.clone(), b">".to_vec()].concat()),
    ] {
        // How much may still be read when the marker is looked for: far too little, just what the
        // whitespace takes, and enough.
        for left in [3, 100, 1 << 16, 1 << 20] {
            let mut srcs = Sources::default();
            let mut at = srcs.add(Source::bytes(data.clone()));
            for f in beneath.iter().chain([&b"RunLengthDecode".as_slice()]) {
                let (filter, _) = srcs.filter(at, f, &FilterParams::default(), usize::MAX).unwrap();
                at = srcs.add(filter);
            }
            assert_eq!(srcs.read(at), Some(b'A'), "{name}");
            srcs.max_read = srcs.read + left;
            srcs.settle(at);
            assert!(!srcs.exhausted, "{name}, {left} left");
            srcs.max_read = u64::MAX;
            assert_eq!([srcs.read(at), srcs.read(at)], [Some(b'B'), None], "{name}, {left} left");
        }
    }
}

/// With hardly anything left to read, a look ahead through a deep chain still leaves a read to the program.
#[test]
fn a_look_ahead_never_takes_the_last_read() {
    use super::source::{FilterParams, Source, Sources};
    for left in 1..64 {
        let mut srcs = Sources::default();
        let mut at = srcs.add(Source::bytes(b"\x00A\x80 and more".to_vec()));
        // Sub-files that end nowhere near, so each only hands its byte on.
        let nowhere = FilterParams { eod_string: b"(end)".to_vec(), ..FilterParams::default() };
        for _ in 0..12 {
            let (filter, _) = srcs.filter(at, b"SubFileDecode", &nowhere, usize::MAX).unwrap();
            at = srcs.add(filter);
        }
        let (filter, _) = srcs.filter(at, b"RunLengthDecode", &FilterParams::default(), usize::MAX).unwrap();
        let filter = srcs.add(filter);
        assert_eq!(srcs.read(filter), Some(b'A'));
        srcs.max_read = srcs.read + left;
        srcs.settle(filter);
        assert!(srcs.read < srcs.max_read, "{left} left");
    }
}

/// The same for a look ahead that stops short inside an `eexec` section.
#[test]
fn a_look_ahead_that_stops_short_in_an_eexec_section_loses_nothing() {
    use super::source::{FilterParams, Source, Sources};
    let mut r = 55665u16;
    let cipher: Vec<u8> = b"....41   42>Y"
        .iter()
        .map(|p| {
            let c = p ^ (r >> 8) as u8;
            r = (u16::from(c).wrapping_add(r)).wrapping_mul(52845).wrapping_add(22719);
            c
        })
        .collect();
    let data = cipher.iter().map(|c| format!("{c:02x}")).collect::<String>();
    // Whitespace between the digits of the byte after `41`.
    let data = [&data.as_bytes()[..13], &[b' '; 1 << 16], &data.as_bytes()[13..]].concat();
    let mut srcs = Sources::default();
    let file = srcs.add(Source::bytes(data));
    let section = srcs.add(Source::eexec(file));
    let (filter, _) = srcs.filter(section, b"ASCIIHexDecode", &FilterParams::default(), usize::MAX).unwrap();
    let filter = srcs.add(filter);
    assert_eq!(srcs.read(filter), Some(b'A'));
    srcs.max_read = srcs.read + 1000;
    srcs.settle(filter);
    assert!(!srcs.exhausted);
    srcs.max_read = u64::MAX;
    assert_eq!([srcs.read(filter), srcs.read(filter)], [Some(b'B'), None]);
    assert_eq!(srcs.read(section), Some(b'Y'));
}

/// A component at its end still steps over its marker when another component reads what stood
/// before it in the file they share.
#[test]
fn a_component_that_ended_finds_its_marker_after_another_component_reads_on() {
    let (c, converted) = run("/a currentfile /ASCIIHexDecode filter /RunLengthDecode filter def /k 0 def \
         { 1 2 8 [1 0 0 -2 0 2] a { k 0 eq { /k 1 def currentfile 1 string readstring pop } { (X) } ifelse } (C) true 3 colorimage } exec\n\
         80B>\n0 0 10 10 rectfill");
    assert!(converted.warnings.is_empty(), "{:?}", converted.warnings);
    assert_eq!(c.lines().filter(|l| *l == "f").count(), 1, "{c}");
}

/// A component whose data ended early is padded, without looking for its end marker again on
/// every row that the other components still give.
#[test]
fn a_component_that_ended_costs_little_on_later_rows() {
    let steps = |gap: usize| {
        let (c, converted) = run(&format!(
            "/a (80{}Y) /ASCIIHexDecode filter /RunLengthDecode filter def /b {{ 2000 string 0 () /SubFileDecode filter }} def \
             gsave 20 20 scale 1 2000 8 [1 0 0 -2000 0 2000] a b b true 3 colorimage grestore 0 0 10 10 rectfill",
            " ".repeat(gap)
        ));
        assert!(converted.warnings.is_empty(), "{:?}", converted.warnings);
        assert_eq!(c.lines().filter(|l| *l == "f").count(), 1, "{c}");
        converted.steps
    };
    assert!(steps(1000) < 2 * steps(0), "{} {}", steps(1000), steps(0));
}
