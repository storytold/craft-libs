//! The size of a text depends on the setup of the context and the faces at hand, and never on what was laid out before. A
//! measure names the setup, and a text says whether a face that comes later can change it.

use super::plan::{App, Fallback, PLAIN, Setup, faces, id, stack, texts};
use crate::fonts::synthetic_ttf;
use craft_behavior::{
    ExtentCache, ExtentKey, FacesNow, MeasureId, MemoryExtentCache, PlanBlock, PlanMemo, Reliance, RowPlan, TextExtent, TextMeasure, TextSpec,
};
use craft_fonts_build::EmbeddedFace;
use craft_i18n::Han;
use craft_ui::fonts::{
    FaceList, FontCandidates, FontRef, I18nScripts, OnDemandFaces, SEMIBOLD, SystemCandidates, SystemFonts, UiFonts, deflated_default_definitions,
    load,
};
use craft_ui::primitives::FontsMeasure;
use craft_ui::testing::trial;
use egui::epaint::text::{GlyphRasterizer, LineBreak, LineBreaker};
use egui::{Context, FontData, FontDefinitions, FontFamily, FontPriority};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Texts that need a fallback face, by script. Several of the faces have the characters of more than one, and some texts
/// begin with a mark that has no letter.
const SCRIPTS: [(&str, &str); 17] = [
    ("arabic", "العربي"),
    ("hebrew", "שלום"),
    ("devanagari", "नमस्ते"),
    ("devanagari, a mark first", "\u{93f}क"),
    ("thai", "ภาษาไทย"),
    ("thai, a mark first", "\u{e49}ก"),
    ("a mark of no script", "\u{301}\u{e48}"),
    ("cjk", "漢文名称"),
    ("emoji", "🎉🔍👍"),
    ("menu", "☰⊞"),
    ("arrows", "⇧▸◀"),
    ("math", "∀∃⊂∴"),
    ("boxes", "│┌█"),
    ("stars", "★☆✓✗"),
    ("dingbats", "✂✈❤"),
    ("shapes", "▲●◆"),
    ("keyboard", "⌘⌥⌫"),
];

/// What a measure says of texts: its identity, the faces at hand, and the extent of each text.
type Said = (MeasureId, FacesNow, Vec<TextExtent>);

fn ask(app: &mut App, texts: &[TextSpec]) -> Said {
    app.pass(|measure, _| {
        let extents = texts.iter().map(|text| measure.measure(text, 300.0)).collect();
        (id(measure), measure.faces(), extents)
    })
    .0
}

/// Has egui forget every font found and every text laid out, as in a new context.
fn forget(ctx: &Context) {
    ctx.set_font_providers(ctx.fonts(|fonts| fonts.font_providers().to_vec()));
}

/// Every pair of scripts in a context of its own, and every three in one that forgot what it had, in every order: each text
/// is as large as alone, and the measure is the same one.
#[trial]
fn a_text_has_one_size_whatever_was_laid_out_before_it() {
    for fallback in [Fallback::Found, Fallback::Packed] {
        let setup = Setup { fallback, ..PLAIN };
        let specs = SCRIPTS.map(|(_, text)| TextSpec::new(text));
        let alone: Vec<Said> = specs.iter().map(|text| ask(&mut App::new(setup), std::slice::from_ref(text))).collect();
        let check = |app: &mut App, order: &[usize]| {
            let texts: Vec<TextSpec> = order.iter().map(|at| specs[*at].clone()).collect();
            let (id, faces, extents) = ask(app, &texts);
            for (at, extent) in order.iter().zip(&extents) {
                let names: Vec<&str> = order.iter().map(|at| SCRIPTS[*at].0).collect();
                assert_eq!((&id, &faces, extent), (&alone[*at].0, &alone[*at].1, &alone[*at].2[0]), "{fallback:?}: {} of {names:?}", SCRIPTS[*at].0);
            }
        };
        let every = 0..SCRIPTS.len();
        for (a, b) in every.clone().flat_map(|a| every.clone().map(move |b| (a, b))).filter(|(a, b)| a != b) {
            check(&mut App::new(setup), &[a, b]);
        }
        let mut app = App::new(setup);
        for (a, b) in every.clone().flat_map(|a| every.clone().map(move |b| (a, b))).filter(|(a, b)| a != b) {
            for c in every.clone().filter(|c| *c != a && *c != b) {
                forget(&app.frames.ctx);
                check(&mut app, &[a, b, c]);
            }
        }
    }
}

/// Files by script, each with the face of its name.
struct Files(Vec<(&'static str, PathBuf)>);

impl Files {
    fn new() -> Arc<Self> {
        static FOLDERS: AtomicUsize = AtomicUsize::new(0);
        let folder = std::env::temp_dir().join(format!("craft-plan-faces-{}-{}", std::process::id(), FOLDERS.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&folder).expect("make the folder");
        let write = |(face, script): (&EmbeddedFace, &'static str)| {
            let file = folder.join(format!("{script}.ttf"));
            std::fs::write(&file, face.bytes).expect("write the face");
            (script, file)
        };
        Arc::new(Files(faces().iter().zip(["Arab", "Hani", "Thai", "Hebr", "Deva"]).map(write).collect()))
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        if let Some(folder) = self.0.first().and_then(|(_, file)| file.parent()) {
            std::fs::remove_dir_all(folder).ok();
        }
    }
}

impl FontCandidates for Files {
    fn files(&self, script: &str, _: Option<Han>) -> Vec<PathBuf> {
        self.0.iter().filter(|(of, _)| *of == script).map(|(_, file)| file.clone()).collect()
    }

    fn covers(&self, data: &[u8], c: char) -> Option<u32> {
        SystemCandidates.covers(data, c)
    }
}

const BARE: Setup = Setup { fallback: Fallback::Missing, ..PLAIN };

/// A context that reads faces when it needs them, and has those that others with `shelf` have read.
fn on_demand(shelf: &OnDemandFaces) -> App {
    App::with_fonts(BARE, &stack(BARE).on_demand_from(shelf))
}

/// Measures `texts` until a pass changes nothing more.
fn settle(app: &mut App, texts: &[TextSpec]) -> Said {
    let mut said = ask(app, texts);
    for _ in 0..20 {
        let next = ask(app, texts);
        // A face is read after one pass and there in the next.
        let again = ask(app, texts);
        if next == said && again == said {
            return said;
        }
        said = again;
    }
    panic!("the faces do not come to an end: {said:?}");
}

/// A worker that never paints reads the faces its texts need, and has the sizes of a window that paints them, whichever of
/// them needs a face first. Each has the same measure from its first pass on.
#[trial]
fn a_worker_that_only_measures_comes_to_the_sizes_of_the_window() {
    let specs: Vec<TextSpec> = texts().into_iter().map(|(_, text)| text).chain(SCRIPTS.map(|(_, text)| TextSpec::new(text))).collect();
    let shelf = OnDemandFaces::new(Files::new());
    let mut window = on_demand(&shelf);
    let first = window.identity();
    // The window needs Thai first, and the worker, on its own thread, the others.
    window.frames.idle(4, |ui| {
        ui.label("ภาษาไทย");
    });
    let of_worker = std::thread::scope(|scope| {
        let worker = scope.spawn(|| {
            let mut worker = on_demand(&shelf);
            (worker.identity(), settle(&mut worker, &specs))
        });
        worker.join().expect("the worker ran")
    });
    window.frames.idle(12, |_| {});
    let of_window = ask(&mut window, &specs);
    assert_eq!(of_worker.0, first);
    assert_eq!((of_worker.1.0, of_worker.1.1), (first, of_window.1));
    for ((worker, window), text) in of_worker.1.2.iter().zip(&of_window.2).zip(&specs) {
        assert_eq!(worker, window, "{text:?}");
    }
    // They are the faces' sizes, not those of boxes.
    let boxes = ask(&mut App::new(BARE), &specs);
    assert!(of_window.2.iter().zip(&boxes.2).filter(|(face, text)| face.size() != text.size()).count() > 6);
}

/// The next start of the app needs the faces in another order: its measure is the same one and its texts have the same
/// sizes, since no two of the faces have a character of these texts.
#[trial]
fn faces_read_in_another_order_give_the_same_measure_and_sizes() {
    let specs: Vec<TextSpec> = ["one", "العربي", "ภาษาไทย", "漢文名称", "שלום"].map(TextSpec::new).into();
    let run = |first: &TextSpec| {
        let mut app = on_demand(&OnDemandFaces::new(Files::new()));
        let id = app.identity();
        settle(&mut app, std::slice::from_ref(first));
        let (after, _, extents) = settle(&mut app, &specs);
        assert_eq!(after, id);
        (id, extents)
    };
    let one = run(&specs[1]);
    for first in &specs[2..] {
        assert_eq!(run(first), one, "the face of {first:?} first");
    }
}

/// When a face comes, the rows it can change are measured again and get another size, with the memo they had. The others
/// are found under the key that names the new faces.
#[trial]
fn a_face_that_comes_later_measures_only_the_rows_that_wait_for_one() {
    let mut app = on_demand(&OnDemandFaces::new(Files::new()));
    let rows = ["one", "ภาษาไทย", "العربي", "a ภ and an \u{e49}"].map(|text| RowPlan::new(vec![PlanBlock::Text(TextSpec::new(text))]));
    let mut memos = [(); 4].map(|()| PlanMemo::default());
    let mut cache = MemoryExtentCache::new(10, 1);
    // Measures rows `which` for the faces at hand, and says which of all rows the cache had, and their extents after it.
    let mut step = |app: &mut App, which: &[usize]| {
        app.pass(|measure, _| {
            let key = ExtentKey::new(300.0, 1.0, id(measure)).faces(measure.faces());
            let had: Vec<usize> = (0..rows.len()).filter(|at| cache.get(rows[*at].content_hash(), &key).is_some()).collect();
            for at in which.iter().filter(|at| !had.contains(at)) {
                cache.put(&rows[*at].extent_for(&key, measure, &mut memos[*at]).expect("the faces stay in a pass"));
            }
            (had, rows.each_ref().map(|row| cache.get(row.content_hash(), &key)))
        })
        .0
    };
    let (had, boxes) = step(&mut app, &[0, 1, 2, 3]);
    assert_eq!(had, [0_usize; 0]);
    assert!(boxes.iter().all(Option::is_some));
    let mut waited = Vec::new();
    let mut sizes = boxes;
    for _ in 0..12 {
        let (had, now) = step(&mut app, &[0, 1, 2, 3]);
        if had.len() < rows.len() {
            waited.push(had);
        }
        sizes = now;
    }
    // One face comes, then the other. The row with no other characters than those of the first keeps its extent then.
    assert_eq!(waited, [vec![0], vec![0, 1, 3]]);
    assert_eq!(sizes[0], boxes[0]);
    assert!(sizes[1] != boxes[1] && sizes[2] != boxes[2] && sizes[3] != boxes[3], "{boxes:?} became {sizes:?}");
    // What the memo and egui kept is not what the text was before.
    let anew = app.pass(|measure, _| rows.each_ref().map(|row| row.extent(300.0, measure, &mut PlanMemo::default()).extent)).0;
    assert_eq!(sizes.map(|extent| extent.expect("measured above")), anew);
}

/// What rests on what: a face of the stack on nothing, one that was read later on the ones before it, and what a font
/// provider was asked for on all that can answer.
#[trial]
fn a_text_says_what_can_change_it() {
    let all = |text: &str| TextSpec::new(text);
    let texts = [all("one"), all("one 漢"), all("\u{378}")];
    let of = |app: &mut App| settle(app, &texts).2.iter().map(TextExtent::reliance).collect::<Vec<_>>();
    use Reliance::{Fixed, Loaded, Open};
    assert_eq!(of(&mut App::new(PLAIN)), [Fixed, Fixed, Open]);
    assert_eq!(of(&mut App::new(Setup { fallback: Fallback::Packed, ..PLAIN })), [Fixed, Fixed, Open]);
    assert_eq!(of(&mut App::new(Setup { fallback: Fallback::Found, ..PLAIN })), [Fixed, Open, Open]);
    assert_eq!(of(&mut on_demand(&OnDemandFaces::new(Files::new()))), [Fixed, Loaded, Open]);
    // A packed face gives way to one that is read, which comes before it.
    let packed = Setup { fallback: Fallback::Packed, ..PLAIN };
    let mut both = App::with_fonts(packed, &stack(packed).on_demand(Files::new()));
    assert_eq!(of(&mut both), [Fixed, Open, Open]);
    // A cut text ends with a character of its own.
    let mut bare = App::new(BARE);
    let cut = |app: &mut App, text: &str| ask(app, &[TextSpec::new(text).wrap(craft_behavior::TextWrap::Elide)]).2[0].reliance();
    assert_eq!(cut(&mut bare, "one"), Fixed);
    let letters = synthetic_ttf("Letters", &['o', 'n', 'e'].map(|c| (c, true)), false);
    load(&bare.frames.ctx, only(&[("Letters", FontData::from_owned(letters))], &["Letters"]));
    bare.frames.ctx.set_font_providers(Vec::new());
    bare.frames.idle(1, |_| {});
    assert_eq!((settle(&mut bare, &[all("one")]).2[0].reliance(), cut(&mut bare, "one")), (Fixed, Open));
}

fn egui_face(name: &str) -> FontData {
    (**deflated_default_definitions().font_data.get(name).expect("a default face")).clone()
}

/// Definitions with the faces `mono` in the monospace family, and one face in the proportional.
fn only(faces: &[(&str, FontData)], mono: &[&str]) -> FontDefinitions {
    let mut definitions = FontDefinitions::empty();
    let first = faces.first().map(|(name, _)| (*name).to_owned());
    definitions.font_data = faces.iter().map(|(name, data)| ((*name).to_owned(), Arc::new(data.clone()))).collect();
    definitions.families.insert(FontFamily::Proportional, first.into_iter().collect());
    definitions.families.insert(FontFamily::Monospace, mono.iter().map(|name| (*name).to_owned()).collect());
    definitions
}

/// Each thing that decides which font draws a text, or how, makes another measure when nothing else is changed.
#[trial]
fn a_measure_names_every_font_and_how_it_is_used() {
    let (hack, inter) = (egui_face("Hack"), egui_face("Inter-Regular"));
    let faces = |second: &FontData| vec![("Text", inter.clone()), ("A", hack.clone()), ("B", second.clone())];
    let strong = |mut definitions: FontDefinitions, faces: &[&str]| {
        definitions.families.insert(FontFamily::Name(SEMIBOLD.into()), faces.iter().map(|name| (*name).to_owned()).collect());
        definitions
    };
    let plain = faces(&inter);
    let mut lower = inter.clone();
    lower.tweak.y_offset += 1.0;
    let setups = [
        ("two faces", only(&plain, &["A", "B"])),
        ("the other file under a name", only(&faces(&hack), &["A", "B"])),
        ("a face set lower", only(&faces(&lower), &["A", "B"])),
        ("the other order", only(&plain, &["B", "A"])),
        ("one of them", only(&plain, &["A"])),
        ("a second family with no face", strong(only(&plain, &["A", "B"]), &[])),
        ("a face in the second family", strong(only(&plain, &["A"]), &["B"])),
    ];
    let mut app = App::new(BARE);
    let mut known: Vec<(&str, MeasureId)> = Vec::new();
    for (name, definitions) in setups {
        load(&app.frames.ctx, definitions);
        app.frames.idle(1, |_| {});
        known.push((name, app.identity()));
    }
    // What a stack brings for the characters its families lack.
    let after = |names: &[&str]| {
        let mut found = FaceList::default();
        ["Test Arabic", "Test Thai"]
            .iter()
            .zip([0, 2])
            .for_each(|(name, at)| found.insert(name, FontData::from_static(super::plan::faces()[at].bytes)));
        found.set_chain(FontRef::proportional(), names.iter().map(|name| (*name).to_owned()).collect());
        App::with_fonts(BARE, &stack(BARE).system_provider(Arc::new(found)).system_fonts(SystemFonts::AfterCraft))
    };
    let mut faces = [&["Test Arabic", "Test Thai"][..], &["Test Thai", "Test Arabic"], &["Test Thai"]].map(|names| ask(&mut after(names), &[]).1);
    assert_eq!(faces[0], ask(&mut after(&["Test Arabic", "Test Thai"]), &[]).1);
    assert!(faces.iter().all(|faces| faces.lasting));
    faces.sort_by_key(|faces| faces.open);
    assert!(faces[0].open != faces[1].open && faces[1].open != faces[2].open);
    let packed = UiFonts::new(&I18nScripts).app_face("ui", inter.clone(), &[FontRef::proportional()]).system_fonts(SystemFonts::Off);
    let [arabic, cjk, ..] = super::plan::faces();
    known.push(("a stack", App::with_fonts(BARE, &packed).identity()));
    for (name, faces) in [("with a face", vec![arabic]), ("with two", vec![arabic, cjk]), ("in the other order", vec![cjk, arabic])] {
        let fonts = UiFonts::new(&I18nScripts).app_face("ui", inter.clone(), &[FontRef::proportional()]).system_fonts(SystemFonts::BeforeCraft);
        known.push((name, App::with_fonts(BARE, &fonts.craft_faces(&faces).system_provider(Arc::new(FaceList::default()))).identity()));
    }
    for (at, (name, id)) in known.iter().enumerate() {
        for (other, other_id) in &known[..at] {
            assert_ne!(id, other_id, "{name} and {other}");
        }
    }
}

/// A line breaker, with or without a name.
struct Breaker(Option<&'static str>);

impl LineBreaker for Breaker {
    fn line_breaks(&self, _: &str, _: Option<&str>, _: &mut Vec<LineBreak>) {}

    fn name(&self) -> Option<&str> {
        self.0
    }
}

/// What draws or breaks text beside the fonts makes another measure too. A breaker without a name is known only while it
/// is there, and by the name the app gives it.
#[trial]
fn a_measure_names_the_line_breaker_and_the_glyph_rasterizers() {
    let mut app = App::new(PLAIN);
    let mut ids = vec![app.identity()];
    let mut with = |set: &dyn Fn(&Context), named: Option<&str>| {
        set(&app.frames.ctx);
        app.frames.idle(1, |_| {});
        let mut id = None;
        app.frames.frame(Vec::new(), |ui| {
            let measure = FontsMeasure::of(ui);
            id = if let Some(named) = named { measure.line_breaker(named).identity() } else { measure.identity() };
        });
        id.expect("a measure of a context knows its fonts")
    };
    ids.push(with(&|ctx| ctx.set_line_breaker(Arc::new(Breaker(Some("words 1")))), None));
    assert_eq!(with(&|ctx| ctx.set_line_breaker(Arc::new(Breaker(Some("words 1")))), None), ids[1]);
    ids.push(with(&|ctx| ctx.set_line_breaker(Arc::new(Breaker(Some("words 2")))), None));
    ids.push(with(&|ctx| ctx.set_line_breaker(Arc::new(Breaker(None))), None));
    assert_eq!(with(&|_| {}, None), ids[3]);
    ids.push(with(&|ctx| ctx.set_line_breaker(Arc::new(Breaker(None))), None));
    ids.push(with(&|_| {}, Some("mine 1")));
    assert_eq!(with(&|ctx| ctx.set_line_breaker(Arc::new(Breaker(None))), Some("mine 1")), ids[5]);
    let nothing = |key: &'static str, priority| GlyphRasterizer::new(key, |_: &_| None).with_priority(priority);
    ids.push(with(&|ctx| ctx.set_glyph_rasterizers(vec![nothing("one", FontPriority::Lowest)]), Some("mine 1")));
    ids.push(with(&|ctx| ctx.set_glyph_rasterizers(vec![nothing("one", FontPriority::Highest)]), Some("mine 1")));
    ids.push(with(&|ctx| ctx.set_glyph_rasterizers(vec![nothing("two", FontPriority::Lowest)]), Some("mine 1")));
    let count = ids.len();
    ids.sort_unstable_by_key(|id| id.0);
    ids.dedup();
    assert_eq!(ids.len(), count);
}

/// Fonts given inside a pass come with the next one. Until then no size is measured under the name of the new ones.
#[trial]
fn fonts_given_in_a_pass_have_no_measure_until_they_are_used() {
    let mut app = App::new(BARE);
    let before = app.identity();
    let packed = Setup { fallback: Fallback::Packed, ..PLAIN };
    let ctx = app.frames.ctx.clone();
    let ((), _) = app.pass(|measure, _| {
        stack(packed).install(&ctx);
        assert_eq!(measure.identity(), None);
    });
    let after = app.identity();
    assert_ne!(after, before);
    assert_eq!(after, App::new(packed).identity());
}
