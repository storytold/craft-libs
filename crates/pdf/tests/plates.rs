//! Plate mode through the raster path: each ink's separation drawn as a gray film.
//! Adapted from storytold/pdfcraft#2770 by Guillem Hermida (`separations::tests` in pdfcraft-render at
//! 6fcf2a4aca29e943e28cb69017ff8f87d00656c6, MIT OR Apache-2.0).
#![cfg(feature = "raster")]

use craft_pdf::interpret::InterpreterSettings;
use craft_pdf::interpret::color::{CmykSimulation, Ink, InkSinkFn, Plate};
use craft_pdf::{
    open_slice,
    raster::{self, Options, RenderCache},
};
use std::sync::{Arc, Mutex};

/// A 40 × 40 pt page with `content` and `resources`, and `objects` numbered from 5 (each a
/// whole object body: a dictionary, or a dictionary and its stream).
fn page_pdf(content: &str, resources: &str, objects: &[Vec<u8>]) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    out.extend_from_slice(b"1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n");
    out.extend_from_slice(b"2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n");
    out.extend_from_slice(
        format!("3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 40 40] /Contents 4 0 R /Resources << {resources} >> >> endobj\n").as_bytes(),
    );
    out.extend_from_slice(format!("4 0 obj << /Length {} >> stream\n{content}\nendstream endobj\n", content.len()).as_bytes());
    for (i, body) in objects.iter().enumerate() {
        out.extend_from_slice(format!("{} 0 obj ", i + 5).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b" endobj\n");
    }
    out.extend_from_slice(b"trailer << /Root 1 0 R >>\n%%EOF");
    out
}

/// A stream object body with `dict` entries and `data`.
fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
    let mut out = format!("<< {dict} /Length {} >> stream\n", data.len()).into_bytes();
    out.extend_from_slice(data);
    out.extend_from_slice(b"\nendstream");
    out
}

/// The page rendered once with `settings`.
fn render(pdf: &[u8], settings: &InterpreterSettings) -> Vec<u8> {
    render_each(pdf, std::slice::from_ref(settings)).remove(0)
}

/// The page rendered once per settings, sharing one render cache as a separating caller does.
fn render_each(pdf: &[u8], settings: &[InterpreterSettings]) -> Vec<Vec<u8>> {
    let doc = open_slice(pdf, None).unwrap();
    let cache = RenderCache::new();
    let options = Options { background: [255; 4], ..Default::default() };
    settings
        .iter()
        .map(|settings| {
            let raster = raster::render(&doc.pages()[0], &cache, settings, &options).unwrap();
            assert_eq!((raster.width, raster.height), (40, 40));
            raster.bytes().to_vec()
        })
        .collect()
}

/// One film per ink, as RGBA8 over white.
struct Plates(Vec<Vec<u8>>);

impl Plates {
    /// Each ink's tint at device pixel (x, y), in whole percent.
    fn at(&self, x: usize, y: usize) -> Vec<u32> {
        self.0
            .iter()
            .map(|film| {
                let px = &film[(y * 40 + x) * 4..][..4];
                assert_eq!((px[0], px[3]), (px[2], 255), "a film is opaque gray");
                (f32::from(255 - px[0]) * 100.0 / 255.0).round() as u32
            })
            .collect()
    }
}

fn plates(pdf: &[u8], inks: &[Ink], overprint: bool, simulation: Option<&CmykSimulation>) -> Plates {
    let settings: Vec<InterpreterSettings> = inks
        .iter()
        .map(|ink| InterpreterSettings {
            plate: Some(Plate { ink: ink.clone(), overprint, simulation: simulation.cloned(), spots_as_process: false }),
            ..Default::default()
        })
        .collect();
    Plates(render_each(pdf, &settings))
}

fn spot(name: &str) -> Ink {
    Ink::Spot(name.into())
}

/// The four process plates, then `spots`.
fn inks(spots: &[&str]) -> Vec<Ink> {
    Ink::PROCESS.into_iter().chain(spots.iter().map(|s| spot(s))).collect()
}

/// The process plates and Gold, overprint honored.
fn separate(pdf: &[u8]) -> Plates {
    plates(pdf, &inks(&["Gold"]), true, None)
}

const GOLD: &str = "[/Separation /Gold /DeviceCMYK << /FunctionType 2 /Domain [0 1] /C0 [0 0 0 0] /C1 [0 0.3 1 0] /N 1 >>]";

fn gold_resource() -> String {
    format!("/ColorSpace << /CS0 {GOLD} >>")
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_spot_color_paints_its_own_plate_and_knocks_out_the_process_plates() {
    let s = separate(&page_pdf("0 0 0 1 k 0 0 40 40 re f /CS0 cs 0.5 scn 10 10 20 20 re f", &gold_resource(), &[]));
    assert_eq!(s.at(20, 20), [0, 0, 0, 0, 50], "knocked out under the spot color");
    assert_eq!(s.at(2, 2), [0, 0, 0, 100, 0]);
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn overprinting_keeps_the_plates_a_color_does_not_specify() {
    let resources = format!("{} /ExtGState << /GS1 << /op true >> >>", gold_resource());
    let pdf = page_pdf("0 0 0 1 k 0 0 40 40 re f /GS1 gs /CS0 cs 0.5 scn 10 10 20 20 re f", &resources, &[]);
    assert_eq!(separate(&pdf).at(20, 20), [0, 0, 0, 100, 50], "overprinted");
    assert_eq!(plates(&pdf, &inks(&["Gold"]), false, None).at(20, 20), [0, 0, 0, 0, 50], "overprint simulation off: knocked out");
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn nonzero_overprint_mode_leaves_zero_device_cmyk_components() {
    let resources = "/ExtGState << /M1 << /OP true /OPM 1 >> /M0 << /OP true /OPM 0 >> >>";
    let pdf = |gs: &str| page_pdf(&format!("1 0 0 0 k 0 0 40 40 re f /{gs} gs 0 1 0 0 k 10 10 20 20 re f"), resources, &[]);
    let process = inks(&[]);
    assert_eq!(plates(&pdf("M1"), &process, true, None).at(20, 20), [100, 100, 0, 0], "OPM 1: the zero cyan leaves the plate");
    assert_eq!(plates(&pdf("M0"), &process, true, None).at(20, 20), [0, 100, 0, 0], "OPM 0: zero components paint");
}

/// A knockout group (`/K true`, pdfcraft #2974) of two process squares at 50 % opacity separates
/// with only the top square where they overlap: its plates replace the bottom square's there.
/// Without `/K` the two blend on every plate.
#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_knockout_group_separates_with_only_the_top_object_in_the_overlap() {
    let group = |entries: &str| {
        let form = "/A gs 1 0 0 0 k 0 0 25 25 re f 0 1 0 0 k 15 15 25 25 re f";
        page_pdf(
            "/Fm Do",
            "/XObject << /Fm 5 0 R >>",
            &[stream(
                &format!(
                    "/Type /XObject /Subtype /Form /BBox [0 0 40 40] /Group << /S /Transparency {entries} >> /Resources << /ExtGState << /A << /ca 0.5 >> >> >>"
                ),
                form.as_bytes(),
            )],
        )
    };
    // Device rows run top down: the overlap is at (20, 20), cyan alone at (5, 35), magenta alone
    // at (35, 5).
    let knockout = plates(&group("/K true"), &inks(&[]), true, None);
    assert_eq!(knockout.at(20, 20), [0, 50, 0, 0], "only the magenta square in the overlap");
    assert_eq!(knockout.at(5, 35), [50, 0, 0, 0]);
    assert_eq!(knockout.at(35, 5), [0, 50, 0, 0]);
    let blended = plates(&group(""), &inks(&[]), true, None);
    assert_eq!(blended.at(20, 20), [25, 50, 0, 0], "both squares without /K");
}

/// A see-through stroke that overprints the fill of its operator leaves the fill on the plates it has no
/// ink for where both have one opacity, and knocks it out where they have two (ISO 32000-2 §11.7.4.4),
/// for a path and for text.
#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_see_through_stroke_overprints_the_fill_of_its_operator_at_one_opacity() {
    // The left edge of the box is at 10, and that of the stem of the letter near it. The stroke covers
    // 8 pt of the fill.
    let path = "10 -10 40 60 re B";
    let shading = |space: &str| {
        format!(
            "/Pattern << /P << /PatternType 2 /Shading << /ShadingType 2 /ColorSpace {space} \
            /Coords [0 0 40 0] /Function << /FunctionType 2 /Domain [0 1] /C0 [1] /C1 [1] /N 1 >> \
            /Extend [true true] >> >> >>"
        )
    };
    let pattern = shading(GOLD);
    for (paint, stroke) in [
        (path, "/CS0 CS 1 SCN"),
        ("BT /F1 400 Tf 2 Tr -26 -100 Td (I) Tj ET", "/CS0 CS 1 SCN"),
        ("BT /F1 400 Tf 2 Tr -26 -100 Td [(I) 278 (I)] TJ ET", "/CS0 CS 1 SCN"),
        (path, "/Pattern CS /P SCN"),
    ] {
        for (alphas, overlap) in [("/ca 0.5 /CA 0.5", [0, 0, 0, 50, 50]), ("/ca 0.5 /CA 0.25", [0, 0, 0, 0, 25])] {
            let resources = format!(
                "{} {pattern} /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> /ExtGState << /G << /OP true /op true {alphas} >> >>",
                gold_resource()
            );
            let s = separate(&page_pdf(&format!("/G gs 0 0 0 1 k {stroke} 16 w {paint}"), &resources, &[]));
            assert_eq!(s.at(14, 20), overlap, "{alphas}: {stroke} {paint}");
            assert_eq!(s.at(24, 20), [0, 0, 0, 50, 0], "{alphas}: {stroke} {paint}");
        }
    }

    let none = shading(&GOLD.replace("/Gold", "/None"));
    let resources = format!("{none} /ExtGState << /G << /ca 0.5 /CA 0.25 >> >>");
    let pdf = page_pdf(&format!("/G gs 0 0 0 1 k /Pattern CS /P SCN 16 w {path}"), &resources, &[]);
    assert_eq!(separate(&pdf).at(14, 20), [0, 0, 0, 50, 0]);
    let fill = page_pdf("/G gs 0 0 0 1 k 10 -10 40 60 re f", &resources, &[]);
    let composite = |pdf: &[u8]| render_each(pdf, &[InterpreterSettings::default()]);
    assert!(composite(&pdf) == composite(&fill), "a None shading leaves the composite fill");
}

/// #870: in a non-isolated knockout group each element composites with the group's backdrop in
/// its own blend mode (ISO 32000-2 §11.4.6, §11.4.8). Magenta, then cyan over it, both Multiply,
/// over a yellow page keep the yellow under them, and the cyan replaces the magenta where they
/// overlap. Drawn into a layer starting transparent, the yellow was knocked out.
#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_non_isolated_knockout_group_multiplies_each_element_with_its_backdrop() {
    let form = "/M gs 0 1 0 0 k 5 5 20 20 re f 1 0 0 0 k 15 15 20 20 re f";
    let pdf = page_pdf(
        "0 0 1 0 k 0 0 40 40 re f /Fm Do",
        "/XObject << /Fm 5 0 R >>",
        &[stream(
            "/Type /XObject /Subtype /Form /BBox [0 0 40 40] /Group << /S /Transparency /CS /DeviceCMYK /K true >> /Resources << /ExtGState << /M << /BM /Multiply >> >> >>",
            form.as_bytes(),
        )],
    );
    // Device rows run top down: magenta alone at (8, 32), the overlap at (20, 20), cyan alone at
    // (32, 8), the page alone at (37, 37).
    let s = plates(&pdf, &inks(&[]), true, None);
    assert_eq!(s.at(8, 32), [0, 100, 100, 0], "magenta multiplied with the yellow");
    assert_eq!(s.at(20, 20), [100, 0, 100, 0], "cyan replaces the magenta, multiplied with the yellow");
    assert_eq!(s.at(32, 8), [100, 0, 100, 0], "cyan multiplied with the yellow");
    assert_eq!(s.at(37, 37), [0, 0, 100, 0], "the page");
}

/// A type 4 tint transform of `inputs` inputs running `program`, into four CMYK outputs.
fn cmyk_tint_transform(inputs: usize, program: &str) -> Vec<u8> {
    let domain = vec!["0 1"; inputs].join(" ");
    stream(&format!("/FunctionType 4 /Domain [{domain}] /Range [0 1 0 1 0 1 0 1]"), program.as_bytes())
}

/// A spot ink and its appearance at 100%.
type SpotSeen = (Ink, [u8; 3]);

/// Every spot ink the page paints with its appearance at 100%, in the order first painted.
fn spots_seen(pdf: &[u8]) -> Vec<SpotSeen> {
    let seen: Arc<Mutex<Vec<SpotSeen>>> = Arc::default();
    let log = seen.clone();
    let sink: InkSinkFn = Arc::new(move |ink: &Ink, appearance: &dyn Fn(f32) -> [u8; 3]| {
        let mut log = log.lock().unwrap();
        if !log.iter().any(|(seen, _)| seen == ink) {
            log.push((ink.clone(), appearance(1.0)));
        }
    });
    render(pdf, &InterpreterSettings { ink_sink: Some(sink), ..Default::default() });
    seen.lock().unwrap().clone()
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn device_n_process_components_separate_onto_the_process_plates() {
    // P1..P4 are the components of the DeviceCMYK process space (ISO 32000-2 §8.6.6.5, Table 72).
    let space = format!(
        "[/DeviceN [/P1 /P2 /P3 /P4 /Gold] /DeviceCMYK 5 0 R << /Subtype /NChannel /Process << /ColorSpace /DeviceCMYK /Components [/P1 /P2 /P3 /P4] >> /Colorants << /Gold {GOLD} >> >>]"
    );
    let pdf = page_pdf("/N cs 0.2 0.4 0.6 0.8 0.5 scn 0 0 40 40 re f", &format!("/ColorSpace << /N {space} >>"), &[cmyk_tint_transform(5, "{pop}")]);
    let s = plates(&pdf, &inks(&["Gold", "P1"]), true, None);
    assert_eq!(s.at(20, 20), [20, 40, 60, 80, 50, 0], "process tints on the process plates, none on a P1 plate");
    let names: Vec<String> = spots_seen(&pdf).iter().map(|(ink, _)| ink.name().to_owned()).collect();
    assert_eq!(names, ["Gold"], "P1..P4 are not spot inks");
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn device_n_process_components_paint_a_cmyk_mask_through_the_tint_transform() {
    // The tint transform moves every colorant to black, so the two readings differ.
    let space = "[/DeviceN [/P1 /P2 /P3 /P4] /DeviceCMYK 5 0 R << /Process << /ColorSpace /DeviceCMYK /Components [/P1 /P2 /P3 /P4] >> >>]";
    let pdf = page_pdf(
        "/N cs 0.2 0.4 0.6 0.8 scn 0 0 40 40 re f",
        &format!("/ColorSpace << /N {space} >>"),
        &[cmyk_tint_transform(4, "{pop pop pop 0 0 0 4 -1 roll}")],
    );
    let film = |spots_as_process| -> Vec<u8> {
        let plates: Vec<_> = Ink::PROCESS
            .iter()
            .map(|ink| InterpreterSettings {
                plate: Some(Plate { ink: ink.clone(), overprint: false, simulation: None, spots_as_process }),
                ..Default::default()
            })
            .collect();
        render_each(&pdf, &plates).iter().map(|p| p[(20 * 40 + 20) * 4]).collect()
    };
    assert_eq!(film(false), [204, 153, 102, 51], "a separation keeps the process tints");
    assert_eq!(film(true), [255, 255, 255, 204], "a mask plate takes the tint transform's");
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_process_space_that_repeats_the_alternate_is_not_read_twice() {
    // Each level names the next as both its alternate and its process space: 2^LEVELS spaces if
    // both were read in full.
    const LEVELS: usize = 25;
    let mut objects = vec![stream("/FunctionType 4 /Domain [0 1] /Range [0 1]", b"{}")];
    for level in 0..LEVELS {
        let next = if level + 1 < LEVELS { format!("{} 0 R", level + 7) } else { "/DeviceGray".to_owned() };
        objects.push(format!("[/DeviceN [/P1] {next} 5 0 R << /Process << /ColorSpace {next} /Components [/P1] >> >>]").into_bytes());
    }
    let pdf = page_pdf("/N cs 1 scn 0 0 40 40 re f", "/ColorSpace << /N 6 0 R >>", &objects);
    #[cfg(not(target_arch = "wasm32"))]
    let start = std::time::Instant::now();
    assert_eq!(spots_seen(&pdf).len(), 1);
    #[cfg(not(target_arch = "wasm32"))]
    // time-bound: allow(the test is that the space is not read exponentially often)
    assert!(start.elapsed() < std::time::Duration::from_secs(20), "{:?}", start.elapsed());
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn device_n_process_names_are_kept_for_a_process_space_that_is_not_cmyk_or_would_repeat_an_ink() {
    let tint = || cmyk_tint_transform(2, "{pop pop 0 0 0 0}");
    let rgb = "[/DeviceN [/P1 /P2] /DeviceCMYK 5 0 R << /Process << /ColorSpace /DeviceRGB /Components [/P1 /P2 /P3] >> >>]";
    // P1 would become Cyan, which the space already names.
    let repeat = "[/DeviceN [/Cyan /P1] /DeviceCMYK 5 0 R << /Process << /ColorSpace /DeviceCMYK /Components [/P1 /P2 /P3 /P4] >> >>]";
    for space in [rgb, repeat] {
        let pdf = page_pdf("/N cs 1 1 scn 0 0 40 40 re f", &format!("/ColorSpace << /N {space} >>"), &[tint()]);
        let names: Vec<String> = spots_seen(&pdf).iter().map(|(ink, _)| ink.name().to_owned()).collect();
        assert!(names.iter().any(|n| n == "P1"), "{space}: {names:?}");
    }
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_device_n_spot_looks_like_its_colorants_separation() {
    // The tint transform paints Gold alone as no ink at all; `/Colorants` says Gold alone is
    // GOLD's yellowish alternate (ISO 32000-2 §8.6.6.5, Table 71).
    let with = |attributes: &str| {
        let space = format!("[/DeviceN [/Cyan /Gold] /DeviceCMYK 5 0 R {attributes}]");
        page_pdf("/N cs 0 1 scn 0 0 40 40 re f", &format!("/ColorSpace << /N {space} >>"), &[cmyk_tint_transform(2, "{pop 0 0 0}")])
    };
    let separation = page_pdf("/CS0 cs 1 scn 0 0 40 40 re f", &gold_resource(), &[]);
    let gold = spots_seen(&separation)[0].1;
    assert_ne!(gold, [255; 3]);
    assert_eq!(spots_seen(&with(&format!("<< /Colorants << /Gold {GOLD} >> >>")))[0].1, gold);
    // Without the entry, or with one that names another colorant, the tint transform decides.
    assert_eq!(spots_seen(&with("<< >>"))[0].1, [255; 3]);
    let silver = "[/Separation /Silver /DeviceGray << /FunctionType 2 /Domain [0 1] /C0 [1] /C1 [0.5] /N 1 >>]";
    assert_eq!(spots_seen(&with(&format!("<< /Colorants << /Gold {silver} >> >>")))[0].1, [255; 3]);
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn device_n_process_components_match_names_by_their_bytes() {
    // `Gr#FCn` and `Gr#FFn` are different names (ISO 32000-2 §7.3.5) that read alike as text.
    // Only the first is a process component; the second keeps its own plate.
    let space = "[/DeviceN [/Gr#FCn /Gr#FFn] /DeviceCMYK 5 0 R << /Process << /ColorSpace /DeviceCMYK /Components [/Gr#FCn /P2 /P3 /P4] >> >>]";
    let pdf = page_pdf("/N cs 0.2 0.6 scn 0 0 40 40 re f", &format!("/ColorSpace << /N {space} >>"), &[cmyk_tint_transform(2, "{pop pop 0 0 0 0}")]);
    let s = plates(&pdf, &inks(&["Gr\u{FFFD}n"]), true, None);
    assert_eq!(s.at(20, 20), [20, 0, 0, 0, 60], "Gr#FCn on cyan, Gr#FFn on its own plate");
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_colorants_entry_is_found_by_the_name_bytes() {
    let gold = spots_seen(&page_pdf("/CS0 cs 1 scn 0 0 40 40 re f", &gold_resource(), &[]))[0].1;
    let entry = GOLD.replace("/Gold", "/Gr#FCn");
    let space = format!("[/DeviceN [/Cyan /Gr#FCn] /DeviceCMYK 5 0 R << /Colorants << /Gr#FCn {entry} >> >>]");
    let pdf = page_pdf("/N cs 0 1 scn 0 0 40 40 re f", &format!("/ColorSpace << /N {space} >>"), &[cmyk_tint_transform(2, "{pop 0 0 0}")]);
    assert_eq!(spots_seen(&pdf)[0].1, gold, "the entry under the name's own bytes");
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn colorants_entries_nested_through_each_other_are_read_a_bounded_number_of_times() {
    // Level i is a DeviceN of six spots whose `/Colorants` entries all name level i + 1 as their
    // alternate: 6^12 spaces if each entry were read in full.
    const LEVELS: usize = 12;
    let names = "/S1 /S2 /S3 /S4 /S5 /S6";
    let mut objects = vec![cmyk_tint_transform(6, "{pop pop pop pop pop pop 0 0 0 0}")];
    for level in 0..LEVELS {
        let alternate = if level + 1 < LEVELS { format!("{} 0 R", level + 7) } else { "/DeviceCMYK".to_owned() };
        let entries: String = (1..=6).map(|j| format!("/S{j} [/Separation /S{j} {alternate} 5 0 R] ")).collect();
        objects.push(format!("[/DeviceN [{names}] /DeviceCMYK 5 0 R << /Colorants << {entries}>> >>]").into_bytes());
    }
    let pdf = page_pdf("/N cs 1 1 1 1 1 1 scn 0 0 40 40 re f", "/ColorSpace << /N 6 0 R >>", &objects);
    #[cfg(not(target_arch = "wasm32"))]
    let start = std::time::Instant::now();
    let seen = spots_seen(&pdf);
    assert_eq!(seen.len(), 6);
    #[cfg(not(target_arch = "wasm32"))]
    // time-bound: allow(the test is that the space is not read exponentially often)
    assert!(start.elapsed() < std::time::Duration::from_secs(20), "{:?}", start.elapsed());
}

/// Craft patch (viewport cull): the skip of what the page shows none of leaves the inks reported.
#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn the_ink_sink_reports_the_inks_of_an_image_off_the_page() {
    let image = stream(&format!("/Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 /ColorSpace {GOLD}"), &[255]);
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = seen.clone();
    let sink: InkSinkFn = Arc::new(move |ink: &Ink, _: &dyn Fn(f32) -> [u8; 3]| log.lock().unwrap().push(ink.name().to_owned()));
    let pdf = page_pdf("q 10 0 0 10 60 60 cm /Im1 Do Q", "/XObject << /Im1 5 0 R >>", &[image]);
    render_each(&pdf, &[InterpreterSettings { ink_sink: Some(sink), ..Default::default() }]);
    assert!(seen.lock().unwrap().iter().any(|name| name == "Gold"));
}
