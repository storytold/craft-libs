//! Document faces read from a catalog: loaded off the pass, ready from the pass after, kept across a definitions
//! replacement and while drawn lately (a settled view's replay counts), served to egui without making its fonts again,
//! and held within one budget; a face's chain of sibling subsets; and a run at variation coordinates of its face.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::thread::ThreadId;

use craft_behavior::Metrics;
use craft_host::{AppInfo, Host, ManualJobs};
use craft_ui::contract::{Common, Component, Cx, FacesCx, MeasureCx, MemoView, Role, Show as _};
use craft_ui::fonts::{self, FaceBytes, FaceState};
use craft_ui::primitives::{DocRun, DocText};
use craft_ui::style::{ComponentStyle, DataColor, StyleCx};
use craft_ui::testing::{Frames, MemoRun, document_face_budget, last_frame_memo_runs, trial};
use egui::{Color32, FontId, Response, Vec2};

use super::{first_axis, synthetic_empty_record_ttf, synthetic_ttf};

const FONT: &[u8] = include_bytes!("../../fonts/NotoSans-test.ttf");
/// A variable font (`wght`, 400 to 900).
const VARIABLE: &[u8] = include_bytes!("../../../../font-subset/tests/data/orbitron/Orbitron[wght].ttf");
const ARABIC: &[u8] = include_bytes!("../../fonts/NotoSansArabic-test.ttf");

#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct PlainStyle {
    #[style(metrics)]
    metrics: Metrics,
}

/// What the probes asked for: how often a face was loaded, on which threads, and the state each key was last given.
#[derive(Clone, Default)]
struct Tally {
    loads: Arc<AtomicUsize>,
    threads: Arc<Mutex<Vec<ThreadId>>>,
    states: Arc<Mutex<HashMap<String, FaceState>>>,
    /// The widths of the same run in the face "variable" at its default, at `wght` 400 and at 900.
    widths: Arc<Mutex<Vec<f32>>>,
    /// The widths of the same run in the faces whose axis is tagged ` wgh`, by key: "space-tag" at its default and at
    /// 900 on ` wgh` through the run's coordinates, and "space-tag-900", the face drawn at 900, at its own coordinates.
    space_tag: Arc<Mutex<HashMap<String, Vec<f32>>>>,
    /// The width of the Hebrew letter laid out in the face "hebrew".
    hebrew: Arc<Mutex<Option<f32>>>,
    /// The widths of `A A` in the faces "blank" and "blank-record", by key.
    blank: Arc<Mutex<HashMap<String, f32>>>,
    /// The widths of the same run in the default face without and with the `smcp` feature.
    features: Arc<Mutex<Vec<f32>>>,
}

impl Tally {
    fn loads(&self) -> usize {
        self.loads.load(Ordering::Relaxed)
    }

    fn state(&self, key: &str) -> FaceState {
        self.states.lock().expect("the states").get(key).cloned().unwrap_or_else(|| panic!("{key} was asked for"))
    }

    fn all_ready(&self, keys: &[String]) -> bool {
        keys.iter().all(|key| matches!(self.state(key), FaceState::Ready(_)))
    }
}

/// The face `key` loads: "split" is a Latin subset chained to the Arabic subset "arabic", "variable" a variable
/// font, "space-tag" that font with its axis tagged ` wgh` ([`space_tag_face`]) and "space-tag-900" that face drawn
/// at 900, "hebrew" a face without hinting instructions ([`unhinted_hebrew_face`]), "blank" a face whose space has no
/// glyph record and "blank-record" one whose space has a record without contours and two bytes after its header; every
/// other key loads the Latin subset alone.
fn face_of(key: &str) -> FaceBytes {
    match key {
        "split" => FaceBytes::new(Arc::from(FONT), 0).chain(["arabic"]),
        "arabic" => FaceBytes::new(Arc::from(ARABIC), 0),
        "variable" => FaceBytes::new(Arc::from(VARIABLE), 0),
        "space-tag" => FaceBytes::new(Arc::from(space_tag_face()), 0),
        "space-tag-900" => FaceBytes::new(Arc::from(space_tag_face()), 0).coords([(*b" wgh", 900.0)]),
        "hebrew" => FaceBytes::new(Arc::from(unhinted_hebrew_face()), 0),
        "blank" => FaceBytes::new(Arc::from(synthetic_ttf("Blank", &[(' ', false), ('A', true)], false)), 0),
        "blank-record" => FaceBytes::new(Arc::from(synthetic_empty_record_ttf("Blank", &[0; 4])), 0),
        _ => FaceBytes::new(Arc::from(FONT), 0),
    }
}

/// [`VARIABLE`] with its weight axis tagged ` wgh` in `fvar`: a tag that starts with a space, which the OpenType tag
/// rules do not allow but a font file can hold. The axis keeps its range and its variations.
fn space_tag_face() -> Vec<u8> {
    let at = first_axis(VARIABLE);
    let mut bytes = VARIABLE.to_vec();
    assert_eq!(&bytes[at..at + 4], b"wght", "the axis record starts with its tag");
    bytes[at..at + 4].copy_from_slice(b" wgh");
    bytes
}

/// A TrueType face of 1,000 units per em with no `fpgm`, `prep` or glyph instructions, so egui draws it through the
/// automatic hinter. Its one mapped character, U+05D1, is a bar 20 units wide and 700 tall.
fn unhinted_hebrew_face() -> Vec<u8> {
    use kurbo::BezPath;
    use write_fonts::FontBuilder;
    use write_fonts::tables::cmap::Cmap;
    use write_fonts::tables::glyf::{GlyfLocaBuilder, Glyph, SimpleGlyph};
    use write_fonts::tables::head::Head;
    use write_fonts::tables::hhea::Hhea;
    use write_fonts::tables::hmtx::{Hmtx, LongMetric};
    use write_fonts::tables::maxp::Maxp;
    use write_fonts::types::{FWord, GlyphId, UfWord};

    let mut path = BezPath::new();
    path.move_to((0.0, 0.0));
    path.line_to((0.0, 700.0));
    path.line_to((20.0, 700.0));
    path.line_to((20.0, 0.0));
    path.close_path();
    let bar = SimpleGlyph::from_bezpath(&path).expect("the bar");
    let mut glyf = GlyfLocaBuilder::new();
    glyf.add_glyph(&Glyph::Empty).expect("the .notdef glyph");
    glyf.add_glyph(&Glyph::Simple(bar)).expect("the bar");
    let (glyf, loca, loca_format) = glyf.build();
    let head = Head { units_per_em: 1000, x_max: 20, y_max: 700, index_to_loc_format: loca_format as i16, ..Head::default() };
    let hhea = Hhea {
        ascender: FWord::new(800),
        descender: FWord::new(-200),
        line_gap: FWord::new(0),
        advance_width_max: UfWord::new(500),
        min_left_side_bearing: FWord::new(0),
        min_right_side_bearing: FWord::new(0),
        x_max_extent: FWord::new(20),
        caret_slope_rise: 1,
        caret_slope_run: 0,
        caret_offset: 0,
        number_of_h_metrics: 2,
    };
    let hmtx = Hmtx::new(vec![LongMetric::new(500, 0), LongMetric::new(300, 0)], vec![]);
    let cmap = Cmap::from_mappings([('\u{5d1}', GlyphId::new(1))]).expect("a cmap");
    let mut builder = FontBuilder::new();
    builder.add_table(&head).expect("head");
    builder.add_table(&hhea).expect("hhea");
    builder.add_table(&Maxp::new(2)).expect("maxp");
    builder.add_table(&hmtx).expect("hmtx");
    builder.add_table(&cmap).expect("cmap");
    builder.add_table(&glyf).expect("glyf");
    builder.add_table(&loca).expect("loca");
    builder.build()
}

/// Asks for the face `key`, whose load counts itself in `tally`; a key starting with `panic` names a load that panics.
fn ask(cx: &impl FacesCx, key: &str, tally: &Tally) -> FaceState {
    cx.document_face(key, || {
        let (loads, threads, panics) = (Arc::clone(&tally.loads), Arc::clone(&tally.threads), key.starts_with("panic"));
        let face = face_of(key);
        move || {
            loads.fetch_add(1, Ordering::Relaxed);
            threads.lock().expect("the threads").push(std::thread::current().id());
            assert!(!panics, "a load that panics");
            Some(face)
        }
    })
}

/// An owner of document faces: it asks for its keys while it is measured, and lays text out in each ready one; or,
/// with `in_run`, asks for them in its run only.
#[derive(Component)]
struct Owner {
    #[common]
    common: Common,
    keys: Vec<String>,
    tally: Tally,
    in_run: bool,
}

impl Component for Owner {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: OwnerStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        if self.in_run {
            return Vec2::splat(1.0);
        }
        for key in &self.keys {
            let state = ask(cx, key, &self.tally);
            if let FaceState::Ready(font) = &state {
                let text = if key == "hebrew" { "\u{5d1}" } else { "Ag" };
                let runs = [DocRun::new(text, font.clone(), 14.0, DataColor::new(Color32::BLACK))];
                let laid = cx.layout_doc(&DocText::new(&runs));
                if key == "hebrew" {
                    *self.tally.hebrew.lock().expect("the Hebrew width") = Some(laid.size().x);
                }
                if key.starts_with("blank") {
                    let runs = [DocRun::new("A A", font.clone(), 100.0, DataColor::new(Color32::BLACK))];
                    let width = cx.layout_doc(&DocText::new(&runs)).size().x;
                    self.tally.blank.lock().expect("the widths").insert(key.clone(), width);
                }
                if key == "features" {
                    let width = |features: &[([u8; 4], u32)]| {
                        let runs = [DocRun::new("Hamburg", font.clone(), 100.0, DataColor::new(Color32::BLACK)).features(features)];
                        cx.layout_doc(&DocText::new(&runs)).size().x
                    };
                    *self.tally.features.lock().expect("the widths") = vec![width(&[]), width(&[(*b"smcp", 1)])];
                }
                if key == "variable" {
                    let at = [vec![], vec![(*b"wght", 400.0)], vec![(*b"wght", 900.0)]];
                    let width = |coords: &Vec<([u8; 4], f32)>| {
                        let runs = [DocRun::new("Hamburg", font.clone(), 100.0, DataColor::new(Color32::BLACK)).coords(coords)];
                        cx.layout_doc(&DocText::new(&runs)).size().x
                    };
                    *self.tally.widths.lock().expect("the widths") = at.iter().map(width).collect();
                }
                if key.starts_with("space-tag") {
                    let at = if key == "space-tag" { vec![vec![], vec![(*b" wgh", 900.0)]] } else { vec![vec![]] };
                    let width = |coords: &Vec<([u8; 4], f32)>| {
                        let runs = [DocRun::new("Hamburg", font.clone(), 100.0, DataColor::new(Color32::BLACK)).coords(coords)];
                        cx.layout_doc(&DocText::new(&runs)).size().x
                    };
                    self.tally.space_tag.lock().expect("the widths").insert(key.clone(), at.iter().map(width).collect());
                }
            }
            self.tally.states.lock().expect("the states").insert(key.clone(), state);
        }
        Vec2::splat(1.0)
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        if self.in_run {
            for key in &self.keys {
                let state = ask(&cx, key, &self.tally);
                self.tally.states.lock().expect("the states").insert(key.clone(), state);
            }
        }
        cx.response.clone()
    }
}

fn keys(range: std::ops::Range<usize>) -> Vec<String> {
    range.map(|n| format!("k{n}")).collect()
}

/// Frames whose host runs background jobs only when the trial says so.
fn rig() -> (Frames, Arc<ManualJobs>, Tally) {
    let jobs = Arc::new(ManualJobs::new());
    let host = Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).jobs(jobs.clone()).build());
    let mut frames = Frames::new();
    frames.host(host);
    (frames, jobs, Tally::default())
}

/// One frame in which an owner asks for `keys`.
fn frame(frames: &mut Frames, tally: &Tally, keys: &[String]) {
    frames.frame(vec![], |ui| {
        Owner { common: Common::new(), keys: keys.to_vec(), tally: tally.clone(), in_run: false }.show(ui);
    });
}

/// Asks for `keys`, runs the loads and shows the frame after: every key is ready.
fn shown(frames: &mut Frames, jobs: &ManualJobs, tally: &Tally, keys: &[String]) {
    frame(frames, tally, keys);
    jobs.run_all();
    frame(frames, tally, keys);
    assert!(tally.all_ready(keys), "the faces are ready in the pass after their loads");
}

/// The atlas generation, after the owners laid text out in their ready faces: egui makes its fonts again, and a new
/// atlas with them, when a face changes its definitions.
fn generation(frames: &Frames) -> u64 {
    frames.ctx.fonts(|fonts| fonts.atlas_generation())
}

#[trial]
fn a_run_is_laid_out_at_its_variation_coordinates() {
    let (mut frames, jobs, tally) = rig();
    shown(&mut frames, &jobs, &tally, &["variable".to_owned()]);
    let widths = tally.widths.lock().expect("the widths").clone();
    let [plain, regular, black] = widths[..] else { panic!("{widths:?}") };
    assert_ne!(black, regular, "the run is laid out at its coordinates");
    assert_eq!(plain, regular, "the face's default weight");
}

/// A face whose axis tag starts with a space (` wgh`, against the OpenType tag rules) is laid out at coordinates on
/// that tag, given to the face or to the run, as at the same coordinates of the face with a valid tag.
#[trial]
fn an_axis_tag_that_breaks_the_tag_rules_still_sets_its_axis() {
    let (mut frames, jobs, tally) = rig();
    shown(&mut frames, &jobs, &tally, &["variable".to_owned(), "space-tag".to_owned(), "space-tag-900".to_owned()]);
    let widths = tally.widths.lock().expect("the widths").clone();
    let [plain, _, black] = widths[..] else { panic!("{widths:?}") };
    let space_tag = tally.space_tag.lock().expect("the widths").clone();
    assert_eq!(space_tag["space-tag"], [plain, black], "the run's coordinates on ` wgh` set the face's axis");
    assert_eq!(space_tag["space-tag-900"], [black], "the face's coordinates on ` wgh` set its axis");
}

#[trial]
fn a_run_is_shaped_with_its_opentype_features() {
    let (mut frames, jobs, tally) = rig();
    shown(&mut frames, &jobs, &tally, &["features".to_owned()]);
    let widths = tally.features.lock().expect("the widths").clone();
    let [plain, small_caps] = widths[..] else { panic!("{widths:?}") };
    assert_ne!(small_caps, plain, "small capitals are narrower than the lowercase letters they replace");
}

/// A document face is drawn hinted, and a face without hinting instructions goes through the automatic hinter, whose
/// blue zones for a Hebrew letter come from the letter's outline. A letter that is a tall bar lays out and the face is
/// ready within a time limit, and the letter has a width.
#[trial]
fn a_face_without_hinting_instructions_lays_out_a_tall_hebrew_letter() {
    // A hinter that loops never returns, so the native build runs the layout under a time limit.
    #[cfg(not(target_arch = "wasm32"))]
    let width = craft_testkit::deadline::with_deadline(std::time::Duration::from_secs(60), "a tall Hebrew letter lays out", hebrew_width);
    #[cfg(target_arch = "wasm32")]
    let width = hebrew_width();
    let width = width.unwrap_or_else(|| panic!("the Hebrew letter was laid out"));
    assert!(width > 0.0 && width.is_finite(), "the Hebrew letter has a width: {width}");
}

/// Shows the face "hebrew" until it is ready and returns the width its letter was laid out at.
fn hebrew_width() -> Option<f32> {
    let (mut frames, jobs, tally) = rig();
    shown(&mut frames, &jobs, &tally, &["hebrew".to_owned()]);
    *tally.hebrew.lock().expect("the Hebrew width")
}

/// A font can give its space a glyph record without contours that holds more bytes after its header, such as padding.
/// Text with that space is as wide as in a face whose space has no record: three advances of 0.6 em.
#[trial]
fn text_with_a_space_whose_record_goes_on_is_laid_out() {
    let (mut frames, jobs, tally) = rig();
    let keys = ["blank", "blank-record"].map(str::to_owned);
    shown(&mut frames, &jobs, &tally, &keys);
    let widths = tally.blank.lock().expect("the widths").clone();
    let [no_record, goes_on] = keys.map(|key| widths.get(&key).copied().unwrap_or_else(|| panic!("{key} was laid out")));
    assert!((no_record - 180.0).abs() < 0.01, "three advances of 60 at the size 100: {no_record}");
    assert_eq!(goes_on, no_record, "the bytes after the header change nothing");
}

/// A simple glyph without contours draws nothing in the two scalers, unhinted and in both hinters, whatever its record
/// holds after the header. It keeps its advance and has no overlapping contours.
#[trial]
fn both_scalers_draw_nothing_for_a_glyph_without_points() {
    use skrifa::MetadataProvider as _;
    use skrifa::instance::{LocationRef, Size};
    use skrifa::outline::pen::{PathElement, PathStyle};
    use skrifa::outline::{DrawSettings, Engine, HintingInstance};

    // The length of the instructions, the instructions and what follows them.
    let records: [(&str, &[u8]); _] = [
        ("nothing", &[0, 0]),
        ("one byte", &[0, 0, 0]),
        ("the flags of four points", &[0, 0, 1, 1, 1, 1]),
        ("the flag of a point of overlapping contours", &[0, 0, 0x40]),
        ("an instruction", &[0, 1, 0]),
        ("an instruction and padding", &[0, 1, 0, 0]),
    ];
    for (rest, bytes) in records {
        let face = synthetic_empty_record_ttf("Blank", bytes);
        let font = skrifa::FontRef::new(&face).expect("the font");
        let outlines = font.outline_glyphs();
        let [space, letter] = [' ', 'A'].map(|c| outlines.get(font.charmap().map(c).expect("the glyph")).expect("the outline"));
        let size = Size::new(16.0);
        let hinted = [Engine::Interpreter, Engine::Auto(None)]
            .map(|engine| HintingInstance::new(&outlines, size, LocationRef::default(), engine).expect("a hinter"));
        let every_settings = || {
            [PathStyle::FreeType, PathStyle::HarfBuzz]
                .map(|style| DrawSettings::unhinted(size, LocationRef::default()).with_path_style(style))
                .into_iter()
                .chain(hinted.iter().map(|hinter| DrawSettings::hinted(hinter, true)))
        };
        for (at, (for_space, for_letter)) in every_settings().zip(every_settings()).enumerate() {
            let (mut path, mut letter_path) = (Vec::<PathElement>::new(), Vec::<PathElement>::new());
            let metrics = space.draw(for_space, &mut path).unwrap_or_else(|err| panic!("a record with {rest}, settings {at}: {err}"));
            assert_eq!(path, [], "a record with {rest}, settings {at}");
            assert!(!metrics.has_overlaps, "a record with {rest}, settings {at}");
            // The font gives the letter the advance of the space.
            let expected = letter.draw(for_letter, &mut letter_path).expect("the letter").advance_width;
            assert!(!letter_path.is_empty() && expected.is_some_and(|advance| advance > 0.0), "settings {at}: {expected:?}");
            assert_eq!(metrics.advance_width, expected, "a record with {rest}, settings {at}");
        }
    }
}

/// A font can have substitutions and a `maxp` table that counts no glyphs. The automatic hinter is made for it, and it has
/// no glyph to hint.
#[trial]
fn the_automatic_hinter_takes_a_font_that_counts_no_glyphs() {
    use skrifa::MetadataProvider as _;
    use skrifa::instance::{LocationRef, Size};
    use skrifa::outline::pen::PathElement;
    use skrifa::outline::{DrawError, DrawSettings, Engine, HintingInstance};

    // Version 1.0 and no glyphs. The other limits are zero.
    let mut maxp = vec![0u8; 32];
    maxp[1] = 1;
    // Version 1.0, then the offsets of the scripts, the features and the lookups, which share one empty list.
    let gsub = vec![0, 1, 0, 0, 0, 10, 0, 10, 0, 10, 0, 0];
    let face = super::synthetic_ttf_with("Uncounted", &[('A', true)], false, &[(b"maxp", maxp), (b"GSUB", gsub)]);
    let font = skrifa::FontRef::new(&face).expect("the font");
    let outlines = font.outline_glyphs();
    let id = font.charmap().map('A').expect("the letter");
    let letter = outlines.get(id).expect("the outline of the letter");
    let hinter = HintingInstance::new(&outlines, Size::new(16.0), LocationRef::default(), Engine::Auto(None)).expect("a hinter");
    let drawn = letter.draw(DrawSettings::hinted(&hinter, false), &mut Vec::<PathElement>::new());
    assert!(matches!(drawn, Err(DrawError::GlyphNotFound(missing)) if missing == id), "{drawn:?}");
}

#[trial]
fn a_catalog_face_loads_off_the_pass_and_is_ready_in_the_pass_after_its_load() {
    let (mut frames, jobs, tally) = rig();
    let wanted = keys(0..3);
    frame(&mut frames, &tally, &wanted);
    frame(&mut frames, &tally, &wanted);
    assert_eq!(tally.loads(), 0, "no pass loads a face itself");
    assert!(wanted.iter().all(|key| tally.state(key) == FaceState::Loading));
    jobs.run_all();
    frame(&mut frames, &tally, &wanted);
    assert!(tally.all_ready(&wanted));
    assert_eq!(tally.loads(), 3, "each face loads once, however many passes asked");
}

/// The queue of face loads lives in the context's memory and holds the context only while loads are queued or
/// running, so a context whose faces loaded is freed when the app drops it.
#[trial]
fn a_context_whose_face_loads_ended_is_freed_when_dropped() {
    let (mut frames, jobs, tally) = rig();
    let mark = Arc::new(());
    let watch = Arc::downgrade(&mark);
    frames.ctx.data_mut(|data| data.insert_temp(egui::Id::unique("freed watch"), mark));
    shown(&mut frames, &jobs, &tally, &keys(0..2));
    drop((frames, jobs));
    assert!(watch.upgrade().is_none(), "the context is freed");
}

/// A context whose only face load panicked is freed when the app drops it, with no pass after the panic: the queue
/// ends the load without a result and without a wake.
#[trial]
fn a_context_whose_face_load_panicked_is_freed_when_dropped() {
    let (mut frames, jobs, tally) = rig();
    let mark = Arc::new(());
    let watch = Arc::downgrade(&mark);
    frames.ctx.data_mut(|data| data.insert_temp(egui::Id::unique("freed watch"), mark));
    frame(&mut frames, &tally, &["panic".to_owned()]);
    jobs.run_all();
    drop((frames, jobs));
    assert!(watch.upgrade().is_none(), "the context is freed");
}

#[trial]
fn faces_arriving_keep_the_fonts_egui_made() {
    let (mut frames, jobs, tally) = rig();
    let first = keys(0..2);
    shown(&mut frames, &jobs, &tally, &first);
    let before = generation(&frames);
    let more = keys(0..8);
    shown(&mut frames, &jobs, &tally, &more);
    frame(&mut frames, &tally, &more);
    assert_eq!(generation(&frames), before, "the new faces join the fonts egui has, which it keeps");
}

#[trial]
fn scrolling_back_over_faces_drawn_before_loads_none_again() {
    let (mut frames, jobs, tally) = rig();
    for start in (0..120).step_by(20) {
        shown(&mut frames, &jobs, &tally, &keys(start..start + 20));
    }
    assert_eq!(tally.loads(), 120);
    frame(&mut frames, &tally, &keys(0..20));
    assert!(tally.all_ready(&keys(0..20)), "the first faces are still kept");
    assert_eq!(tally.loads(), 120, "and load nothing again");
}

#[trial]
fn faces_stay_ready_after_the_definitions_are_replaced() {
    let (mut frames, jobs, tally) = rig();
    let wanted = keys(0..3);
    shown(&mut frames, &jobs, &tally, &wanted);
    fonts::load(&frames.ctx, craft_ui::fonts::deflated_default_definitions());
    frame(&mut frames, &tally, &wanted);
    assert!(tally.all_ready(&wanted), "egui finds the served faces again");
    assert_eq!(tally.loads(), 3, "without loading them again");
}

/// Without a host the loads run on the jobs the runtime was installed with, inline in a trial: every face asked for in
/// one pass is ready in the next on every machine, each loaded once.
#[trial]
fn without_a_host_every_face_asked_for_in_one_pass_is_ready_in_the_next() {
    let mut frames = Frames::new();
    let tally = Tally::default();
    let wanted = keys(0..8);
    frame(&mut frames, &tally, &wanted);
    frame(&mut frames, &tally, &wanted);
    assert!(tally.all_ready(&wanted), "every face lands in the next pass");
    assert_eq!(tally.loads(), 8, "and none was cancelled and loaded again");
    let me = std::thread::current().id();
    assert!(tally.threads.lock().expect("the threads").iter().all(|thread| *thread == me), "the loads ran on the trial's thread");
}

#[trial]
fn a_load_that_panics_leaves_its_face_unavailable_and_asks_for_no_more_passes() {
    let (mut frames, jobs, tally) = rig();
    let wanted = vec!["panic".to_owned()];
    frame(&mut frames, &tally, &wanted);
    jobs.run_all();
    frame(&mut frames, &tally, &wanted);
    assert_eq!(tally.state("panic"), FaceState::Unavailable);
    frame(&mut frames, &tally, &wanted);
    assert!(!frames.repaint_requested(), "the row stops asking for passes");
}

#[trial]
fn a_failed_document_face_is_rechecked_without_repainting_or_reloading() {
    static FAILED: LazyLock<Tally> = LazyLock::new(Tally::default);
    fn failed(_: &mut u32, ui: &mut egui::Ui) {
        Owner { common: Common::new(), keys: vec!["panic-memo".to_owned()], tally: FAILED.clone(), in_run: true }.show(ui);
    }
    let (mut frames, jobs, _) = rig();
    for _ in 0..4 {
        frames.frame(vec![], |ui| {
            MemoView::new("failed face", 1u32, failed).show(ui);
        });
        jobs.run_all();
    }
    assert_eq!(FAILED.state("panic-memo"), FaceState::Unavailable);
    assert_eq!(FAILED.loads(), 1);
    assert!(!frames.repaint_requested());
    assert!(!last_frame_memo_runs(&frames.ctx).iter().any(|(_, _, run)| *run == MemoRun::Replayed));
}

/// The tally of the memoized view's owner: its `show` is a function, so it reaches the tally by name.
static MEMOIZED: LazyLock<Tally> = LazyLock::new(Tally::default);

fn memoized(_: &mut u32, ui: &mut egui::Ui) {
    Owner { common: Common::new(), keys: vec!["m0".to_owned(), "m1".to_owned()], tally: MEMOIZED.clone(), in_run: true }.show(ui);
}

/// One frame of the memoized view beside an owner that asks for `keys`.
fn memo_frame(frames: &mut Frames, tally: &Tally, keys: &[String]) {
    frames.frame(vec![], |ui| {
        MemoView::new("faces", 1u32, memoized).show(ui);
        Owner { common: Common::new(), keys: keys.to_vec(), tally: tally.clone(), in_run: false }.show(ui);
    });
}

#[trial]
fn a_settled_view_that_replays_keeps_its_faces() {
    let (mut frames, jobs, tally) = rig();
    let font = FONT.len();
    document_face_budget(&frames.ctx, 3 * font);
    memo_frame(&mut frames, &tally, &[]);
    jobs.run_all();
    for _ in 0..3 {
        memo_frame(&mut frames, &tally, &[]);
    }
    assert!(MEMOIZED.all_ready(&["m0".to_owned(), "m1".to_owned()]));
    let mut replayed = 0;
    for start in (0..8).step_by(2) {
        let others = keys(start..start + 2);
        memo_frame(&mut frames, &tally, &others);
        jobs.run_all();
        memo_frame(&mut frames, &tally, &others);
        replayed += last_frame_memo_runs(&frames.ctx).iter().filter(|(_, _, run)| *run == MemoRun::Replayed).count();
    }
    assert!(replayed > 0, "the view replays while the other faces push the registry past its budget");
    frame(&mut frames, &tally, &["m0".to_owned(), "m1".to_owned()]);
    assert!(tally.all_ready(&["m0".to_owned(), "m1".to_owned()]), "the faces the replays showed are kept");
    assert_eq!(MEMOIZED.loads(), 2, "and were loaded once");
}

#[trial]
fn past_the_budget_the_faces_drawn_longest_ago_go_and_the_fonts_are_made_again_once() {
    let (mut frames, jobs, tally) = rig();
    let font = FONT.len();
    document_face_budget(&frames.ctx, 6 * font);
    // `keep` is drawn in every frame; one more face joins it each step.
    let step = |frames: &mut Frames, key: &str| {
        let wanted = vec!["keep".to_owned(), key.to_owned()];
        shown(frames, &jobs, &tally, &wanted);
        generation(frames)
    };
    let before = step(&mut frames, "k0");
    let filling: Vec<u64> = ["k1", "k2", "k3", "k4"].iter().map(|key| step(&mut frames, key)).collect();
    assert!(filling.iter().all(|g| *g == before), "within the budget nothing is taken out");
    let after = step(&mut frames, "k5");
    assert_ne!(after, before, "past it, egui's fonts are made again to free what went");
    for _ in 0..3 {
        frame(&mut frames, &tally, &["keep".to_owned(), "k5".to_owned()]);
    }
    assert_eq!(generation(&frames), after, "once, not every frame");
    let all: Vec<String> = ["keep", "k0", "k1", "k2", "k3", "k4", "k5"].iter().map(|key| (*key).to_owned()).collect();
    frame(&mut frames, &tally, &all);
    let ready = |key: &str| matches!(tally.state(key), FaceState::Ready(_));
    assert!(ready("keep"), "a face drawn in the last frame stays, the first loaded included");
    assert!(["k0", "k1", "k2", "k3"].iter().all(|key| !ready(key)), "the faces drawn longest ago went");
    assert!(ready("k4") && ready("k5"), "down to half the budget, the faces drawn last stay");
}

/// Whether the ready face `key` draws an Arabic letter.
fn draws_arabic(frames: &Frames, tally: &Tally, key: &str) -> bool {
    let FaceState::Ready(face) = tally.state(key) else { panic!("{key} is ready") };
    frames.ctx.fonts_mut(|fonts| fonts.has_glyph(&FontId::new(14.0, face.family()), '\u{639}'))
}

/// A face split over subsets (Word) draws a character its own subset lacks from the subset its chain names, not from
/// the interface family; the same subset without a chain has no glyph for it.
#[trial]
fn a_chained_face_draws_what_it_lacks_from_its_sibling_subset() {
    let (mut frames, jobs, tally) = rig();
    let wanted: Vec<String> = ["split", "arabic", "alone"].iter().map(|key| (*key).to_owned()).collect();
    shown(&mut frames, &jobs, &tally, &wanted);
    frame(&mut frames, &tally, &wanted);
    assert!(!draws_arabic(&frames, &tally, "alone"), "the Latin subset alone has no Arabic glyph");
    assert!(draws_arabic(&frames, &tally, "split"), "the chain draws the Arabic glyph from the sibling subset");
}

/// A sibling subset that lands after the face it follows was laid out still joins its chain.
#[trial]
fn a_sibling_that_lands_late_joins_the_chain() {
    let (mut frames, jobs, tally) = rig();
    shown(&mut frames, &jobs, &tally, &["split".to_owned()]);
    assert!(!draws_arabic(&frames, &tally, "split"), "no sibling yet");
    let both = vec!["split".to_owned(), "arabic".to_owned()];
    shown(&mut frames, &jobs, &tally, &both);
    frame(&mut frames, &tally, &both);
    assert!(draws_arabic(&frames, &tally, "split"), "the late sibling draws the Arabic glyph");
}
