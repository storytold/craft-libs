//! On-demand faces: a candidate file is read once per install, at most `MAX_SCRIPT_READS` per script, and unreadable
//! ones are skipped; a collection's covering face is chosen by coverage and a malformed face is skipped; a running
//! lookup keeps its script waiting; registered faces are drawn at regular weight; a CJK face keeps each family's
//! rows, and served documents get its baseline copy; the Han preference follows the UI language and then the OS
//! locale; the deflated defaults are egui's default faces, led by Inter; the deflated egui definitions are those
//! defaults without Inter; an installed Ethiopic face (macOS Kefa III) is found; and a language counts as covered when
//! the loader finds its letters.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use craft_i18n::Han;
use craft_ui::fonts::{
    CjkRows, FontCandidates, FontRef, I18nScripts, MAX_SCRIPT_READS, NoCandidates, OnDemandFonts, SEMIBOLD, SystemCandidates, SystemFonts, UiFonts,
    covers_language, deflated_default_definitions, deflated_egui_definitions, han_for_locale, load, set_weight,
};
use craft_ui::testing::{Frames, trial};
use egui::epaint::text::FallbackAlign;
use egui::{FontFamily, FontId};
use skrifa::MetadataProvider as _;
use write_fonts::FontBuilder;
use write_fonts::tables::cmap::Cmap;
use write_fonts::types::GlyphId;

use super::face_run::until_in_face;
use super::{ROW_PROBE_SIZE, row_and_baseline_in, row_and_ink};

const ARABIC: &[u8] = include_bytes!("../../fonts/NotoSansArabic-test.ttf");
const CJK: &[u8] = include_bytes!("../../fonts/NotoSansCJKsc-test.otf");
/// A face whose ascent and descent differ from the app face's in proportion, as the monospace family's face.
const SYMBOLS2: &[u8] = include_bytes!("../../fonts/NotoSansSymbols2-test.ttf");

/// Candidate files per script, counting the character-map checks: one per readable file the loader read. `pending`
/// stands for a running background lookup; `cover_all` makes every readable file map every character. `held` stops the
/// next check: it says so on the first channel and goes on when the second one ends.
struct Files {
    by_script: Vec<(&'static str, Vec<PathBuf>)>,
    checks: AtomicUsize,
    pending: AtomicBool,
    wakes: Mutex<Vec<craft_host::Wake>>,
    cover_all: AtomicBool,
    held: Mutex<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>>,
}

impl Files {
    fn new(by_script: Vec<(&'static str, Vec<PathBuf>)>) -> Arc<Self> {
        let (checks, pending, cover_all) = (AtomicUsize::new(0), AtomicBool::new(false), AtomicBool::new(false));
        Arc::new(Files { by_script, checks, pending, cover_all, wakes: Mutex::default(), held: Mutex::new(None) })
    }

    fn checks(&self) -> usize {
        self.checks.load(Ordering::Relaxed)
    }
}

impl FontCandidates for Files {
    fn files(&self, script: &str, _han: Option<Han>) -> Vec<PathBuf> {
        self.by_script.iter().find(|(s, _)| *s == script).map(|(_, files)| files.clone()).unwrap_or_default()
    }

    fn covers(&self, data: &[u8], c: char) -> Option<u32> {
        self.checks.fetch_add(1, Ordering::Relaxed);
        let held = self.held.lock().expect("lock").take();
        if let Some((reached, go_on)) = held {
            reached.send(()).expect("the test waits for this check");
            let _ = go_on.recv();
        }
        if self.cover_all.load(Ordering::Relaxed) {
            return Some(0);
        }
        SystemCandidates.covers(data, c)
    }

    fn wake_when_ready(&self, wake: craft_host::Wake) {
        self.wakes.lock().expect("lock").push(wake);
    }

    fn pending(&self) -> bool {
        self.pending.load(Ordering::Relaxed)
    }
}

/// A file in a temp folder of its own: trials run side by side, and one must not rewrite a file another is reading.
fn write(name: &str, bytes: &[u8]) -> PathBuf {
    static FOLDERS: AtomicUsize = AtomicUsize::new(0);
    let folder = FOLDERS.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("craft-on-demand-{}", std::process::id())).join(folder.to_string());
    std::fs::create_dir_all(&dir).expect("create the temp folder");
    let path = dir.join(name);
    std::fs::write(&path, bytes).expect("write a test font");
    path
}

fn egui_face(name: &str) -> egui::FontData {
    (**deflated_default_definitions().font_data.get(name).expect("an egui default face")).clone()
}

/// Installs the stack with on-demand faces from `candidates`, as an app does at start and again on a language change.
fn install(frames: &Frames, candidates: &Arc<Files>) {
    UiFonts::new(&I18nScripts)
        .app_face("ui", egui_face("Ubuntu-Light"), &[FontRef::proportional()])
        .system_fonts(SystemFonts::Off)
        .on_demand(Arc::clone(candidates) as Arc<dyn FontCandidates>)
        .install(&frames.ctx);
}

/// Passes that draw `text`, enough for the loader to register a face and egui to add it.
fn show(frames: &mut Frames, text: &str) {
    for _ in 0..10 {
        frames.frame(vec![], |ui| {
            ui.label(text);
        });
    }
}

fn draws(frames: &Frames, c: char) -> bool {
    frames.ctx.fonts_mut(|f| f.has_glyph(&FontId::proportional(14.0), c))
}

fn renders(frames: &Frames, c: char) -> bool {
    frames.ctx.fonts_mut(|f| {
        let galley = f.layout_job(egui::text::LayoutJob::simple_singleline(c.to_string(), FontId::proportional(14.0), egui::Color32::WHITE));
        galley
            .rows
            .iter()
            .flat_map(|placed| &placed.row.glyphs)
            .any(|glyph| glyph.chr == c && glyph.uv_rect.size.x > 0.0 && glyph.uv_rect.size.y > 0.0)
    })
}

/// (path, face index) of the faces the loader registered.
fn registered(frames: &Frames) -> Vec<(PathBuf, u32)> {
    craft_ui::fonts::on_demand_registered(&frames.ctx).into_iter().map(|(_, path, index)| (path, index)).collect()
}

#[trial]
fn a_candidate_is_read_once_per_install() {
    // A file is read once and its bytes are shared with egui.
    let missing = std::env::temp_dir().join("craft-on-demand-missing.ttf");
    let empty = write("empty.ttf", b"");
    let cjk = write("cjk.otf", CJK);
    let arabic = write("arabic.ttf", ARABIC);
    let files = Files::new(vec![("Arab", vec![missing, empty, cjk, arabic.clone()])]);
    let mut frames = Frames::new();
    install(&frames, &files);

    show(&mut frames, "Layer 1 – café");
    assert_eq!(files.checks(), 0, "Latin text reads no candidate");

    show(&mut frames, "ع");
    assert!(draws(&frames, 'ع'));
    assert_eq!(registered(&frames), [(arabic, 0)], "the first candidate that maps the character");
    assert_eq!(files.checks(), 2, "a missing or empty file is never checked; the readable ones are read once each");

    show(&mut frames, "ع");
    assert_eq!(files.checks(), 2, "later passes read nothing again");

    // A language change installs again: the stack drops the face, and it is registered once more, not once per pass.
    install(&frames, &files);
    show(&mut frames, "ع");
    assert!(draws(&frames, 'ع'));
    assert_eq!(registered(&frames).len(), 1);
    assert_eq!(files.checks(), 4, "one more read of each readable candidate per install");
}

/// An app asks this before it switches its language, when no text of the language has loaded a face yet.
#[trial]
fn a_language_is_covered_when_the_loader_finds_its_letters() {
    let cjk = write("language.otf", CJK);
    let files = Files::new(vec![("Hani", vec![cjk.clone()]), ("Kana", vec![cjk])]);
    let mut frames = Frames::new();
    install(&frames, &files);
    assert!(covers_language(&frames.ctx, "ja", true), "the candidates have Japanese");
    assert!(!covers_language(&frames.ctx, "ja", false), "the stack's own faces don't");
    assert!(!covers_language(&frames.ctx, "ko", true), "no candidate has Hangul");

    show(&mut frames, "日ファ");
    assert!("日ファ".chars().all(|c| draws(&frames, c)), "and Japanese text is drawn");
}

/// A file that is read again for another letter counts against the script's bound again, so the last file isn't reached.
#[trial]
fn a_language_is_not_covered_when_the_read_bound_ends_before_its_last_letter() {
    let mut candidates = non_covering("language-bound", MAX_SCRIPT_READS - 2);
    candidates.push(write("language-one-letter.ttf", &remap_one_glyph(ARABIC, 'ع', 'ع')));
    candidates.push(write("language-arabic.ttf", ARABIC));
    let files = Files::new(vec![("Arab", candidates)]);
    let mut frames = Frames::new();
    install(&frames, &files);
    assert!(!covers_language(&frames.ctx, "ar", true));

    show(&mut frames, "عربي");
    assert!(draws(&frames, 'ع') && !draws(&frames, 'ر'), "nor does the loader draw it");
}

/// The question may come from a worker while the app paints.
#[trial]
fn text_gets_its_face_while_another_thread_asks_about_a_language() {
    let arabic = write("language-asked-beside.ttf", ARABIC);
    let files = Files::new(vec![("Arab", vec![arabic])]);
    let mut frames = Frames::new();
    install(&frames, &files);
    let (reached, reading) = mpsc::channel();
    let (go_on, held) = mpsc::channel();
    *files.held.lock().expect("lock") = Some((reached, held));

    let ctx = frames.ctx.clone();
    let asked = std::thread::spawn(move || covers_language(&ctx, "ar", true));
    reading.recv_timeout(std::time::Duration::from_secs(10)).expect("the question reads a candidate");
    show(&mut frames, "ع");
    let drawn = draws(&frames, 'ع');
    drop(go_on);
    assert!(asked.join().expect("no panic"), "the candidates have Arabic");
    assert!(drawn, "the passes in between had the loader");
}

#[trial]
fn a_language_query_can_read_candidates_while_paint_owns_the_loader() {
    let files = Files::new(vec![("Arab", vec![write("language-painted-beside.ttf", ARABIC)])]);
    let mut frames = Frames::new();
    install(&frames, &files);
    let (reached, reading) = mpsc::channel();
    let (go_on, held) = mpsc::channel();
    *files.held.lock().expect("lock") = Some((reached, held));
    let ctx = frames.ctx.clone();
    let asked = std::thread::spawn(move || {
        reading.recv_timeout(std::time::Duration::from_secs(10)).expect("paint reads a candidate");
        let covered = covers_language(&ctx, "ar", true);
        drop(go_on);
        covered
    });
    show(&mut frames, "ع");
    assert!(asked.join().expect("no panic"), "the installed candidates still have Arabic");
    assert!(draws(&frames, 'ع'));
}

/// A collection of `faces`, with each face's table directory rewritten for offsets from the start of the collection.
fn collection(faces: &[&[u8]]) -> Vec<u8> {
    let tables = |font: &[u8]| u16::from_be_bytes([font[4], font[5]]) as usize;
    let mut dir_offsets = Vec::new();
    let mut cursor = 12 + 4 * faces.len();
    for font in faces {
        dir_offsets.push(cursor);
        cursor += 12 + 16 * tables(font);
    }
    let mut bases = Vec::new();
    let mut total = cursor.next_multiple_of(4);
    for font in faces {
        bases.push(total);
        total += font.len().next_multiple_of(4);
    }
    let mut out = vec![0u8; total];
    out[..4].copy_from_slice(b"ttcf");
    out[4..8].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    out[8..12].copy_from_slice(&u32::try_from(faces.len()).expect("few faces").to_be_bytes());
    for (i, offset) in dir_offsets.iter().enumerate() {
        out[12 + 4 * i..16 + 4 * i].copy_from_slice(&u32::try_from(*offset).expect("collection fits").to_be_bytes());
    }
    for (i, font) in faces.iter().enumerate() {
        let (dir, base) = (dir_offsets[i], bases[i]);
        out[dir..dir + 12].copy_from_slice(&font[..12]);
        for record in 0..tables(font) {
            let (src, dst) = (12 + 16 * record, dir + 12 + 16 * record);
            out[dst..dst + 8].copy_from_slice(&font[src..src + 8]);
            let table_offset = u32::from_be_bytes(font[src + 8..src + 12].try_into().expect("four bytes"));
            out[dst + 8..dst + 12].copy_from_slice(&(u32::try_from(base).expect("collection fits") + table_offset).to_be_bytes());
            out[dst + 12..dst + 16].copy_from_slice(&font[src + 12..src + 16]);
        }
        out[base..base + font.len()].copy_from_slice(font);
    }
    out
}

/// Points face `face`'s `hhea` table of the collection outside the file: its character map still works, but the face
/// cannot be installed.
fn break_hhea(collection: &mut [u8], face: usize) {
    let dir = u32::from_be_bytes(collection[12 + 4 * face..16 + 4 * face].try_into().expect("four bytes")) as usize;
    let tables = u16::from_be_bytes([collection[dir + 4], collection[dir + 5]]) as usize;
    let record = (0..tables).map(|i| dir + 12 + 16 * i).find(|r| &collection[*r..*r + 4] == b"hhea").expect("an hhea table");
    collection[record + 8..record + 12].copy_from_slice(&0xFFFF_FFF0u32.to_be_bytes());
}

#[trial]
fn a_collection_face_is_chosen_by_coverage_and_a_malformed_one_is_skipped() {
    // Face 0 of both collections lacks Arabic, face 1 has it.
    let good = collection(&[CJK, ARABIC]);
    let mut bad = good.clone();
    break_hhea(&mut bad, 1);
    let good = write("good.ttc", &good);
    let bad = write("bad.ttc", &bad);
    let files = Files::new(vec![("Arab", vec![bad, good.clone()])]);
    let mut frames = Frames::new();
    install(&frames, &files);

    show(&mut frames, "ع");
    assert!(draws(&frames, 'ع'));
    assert_eq!(registered(&frames), [(good, 1)], "the face whose character map has the character, not face 0; the malformed collection is skipped");
    assert_eq!(files.checks(), 2, "each collection is read once, however many faces it holds");
    show(&mut frames, "ع");
    assert_eq!(files.checks(), 2);
}

/// `n` copies of the CJK test face under different names: readable, and none maps Arabic.
fn non_covering(prefix: &str, n: usize) -> Vec<PathBuf> {
    (0..n).map(|i| write(&format!("{prefix}-other-{i}.otf"), CJK)).collect()
}

#[trial]
fn at_most_the_read_bound_of_candidates_is_read_per_script_and_symbols_read_none() {
    let files = Files::new(vec![("Arab", non_covering("read-bound", MAX_SCRIPT_READS + 4))]);
    let mut frames = Frames::new();
    install(&frames, &files);

    show(&mut frames, "☃ ∑ α");
    assert_eq!(files.checks(), 0, "symbols, math and Greek are drawn by the stack's own faces: no candidate is read");

    show(&mut frames, "ع");
    assert!(!draws(&frames, 'ع'));
    assert!(registered(&frames).is_empty());
    assert_eq!(files.checks(), MAX_SCRIPT_READS, "one bounded pass per script");
    show(&mut frames, "ع");
    assert_eq!(files.checks(), MAX_SCRIPT_READS, "a script that ran out of candidates is not tried again");
}

#[trial]
fn a_script_without_a_covering_file_blocks_no_other_script() {
    let arabic = write("arabic-after-han.ttf", ARABIC);
    let files = Files::new(vec![("Arab", vec![arabic.clone()])]);
    let mut frames = Frames::new();
    install(&frames, &files);

    // Han has no candidate at all; the Arabic character after it is still loaded.
    show(&mut frames, "日ع");
    assert!(draws(&frames, 'ع'));
    assert_eq!(registered(&frames), [(arabic, 0)]);
}

/// Removes its file when dropped, so a failed assertion leaves no sparse file behind.
struct Removing(PathBuf);

impl Drop for Removing {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[trial]
fn unreadable_candidates_are_skipped_and_use_up_no_read_bound() {
    let dir = std::env::temp_dir();
    let empty = write("skip-empty.ttf", b"");
    let garbage = write("skip-garbage.ttf", b"this is not a font");
    let oversized = write("skip-oversized.ttf", b"");
    let _removing = Removing(oversized.clone());
    std::fs::File::options().write(true).open(&oversized).and_then(|file| file.set_len((128 << 20) + 1)).expect("make a sparse oversized file");
    let arabic = write("skip-arabic.ttf", ARABIC);
    let mut candidates: Vec<PathBuf> = (0..MAX_SCRIPT_READS).map(|i| dir.join(format!("craft-on-demand-missing-{i}.ttf"))).collect();
    candidates.extend([dir, empty, oversized, garbage, arabic.clone()]);
    let files = Files::new(vec![("Arab", candidates)]);
    let mut frames = Frames::new();
    install(&frames, &files);

    show(&mut frames, "ع");
    assert!(draws(&frames, 'ع'), "the candidate after the missing, empty, oversized, directory and non-font ones is reached");
    assert_eq!(registered(&frames), [(arabic, 0)]);
    assert_eq!(files.checks(), 1, "only a file that parses is checked for the character");
}

#[trial]
fn paint_subscribes_to_the_lookup_after_a_language_query() {
    let files = Files::new(vec![]);
    let mut frames = Frames::new();
    install(&frames, &files);
    files.pending.store(true, Ordering::Relaxed);
    assert!(!covers_language(&frames.ctx, "ja", true));
    show(&mut frames, "日");
    let mut first = std::mem::take(&mut *files.wakes.lock().expect("lock"));
    assert_eq!(first.len(), 1, "paint and the question share one subscription");

    // Another lookup starts before the next frame, so paint never sees an idle source.
    first.pop().expect("first lookup").wake();
    show(&mut frames, "日");
    assert_eq!(files.wakes.lock().expect("lock").len(), 1, "the second lookup must wake paint too");
}

#[trial]
fn a_running_lookup_keeps_the_script_waiting_instead_of_exhausting_it() {
    // The lookup that lists Han candidates is still running and what is listed so far covers nothing.
    let other = write("lookup-other.ttf", ARABIC);
    let files = Files::new(vec![("Hani", vec![other.clone()])]);
    files.pending.store(true, Ordering::Relaxed);
    let mut frames = Frames::new();
    install(&frames, &files);

    show(&mut frames, "日");
    assert!(registered(&frames).is_empty());

    // The lookup ends with a candidate that covers: the script was not given up on.
    files.pending.store(false, Ordering::Relaxed);
    files.cover_all.store(true, Ordering::Relaxed);
    show(&mut frames, "日");
    assert_eq!(registered(&frames), [(other, 0)]);
}

#[trial]
fn an_on_demand_face_is_drawn_at_regular_weight() {
    // The Arabic test face's default instance is Thin (100), like many variable system fonts.
    let arabic = write("weight-arabic.ttf", ARABIC);
    let files = Files::new(vec![("Arab", vec![arabic])]);
    let mut frames = Frames::new();
    install(&frames, &files);
    show(&mut frames, "ع");

    let (name, ..) = registered_names(&frames).into_iter().next().expect("the Arabic face is registered");
    let face = frames.ctx.fonts(|f| f.definitions().font_data.get(&name).cloned()).expect("egui holds the registered face");
    let wght = face.tweak.coords.as_ref().iter().find(|(tag, _)| *tag == egui::epaint::text::Tag::new(b"wght")).map(|(_, value)| *value);
    assert_eq!(wght, Some(400.0));

    // Bytes with no weight axis or no metrics are left alone.
    let mut plain = egui::FontData::from_static(b"");
    assert!(!set_weight(&mut plain, 400));
    assert!(plain.tweak.coords.as_ref().is_empty());
}

/// An on-demand CJK face fits the rows of the app's face, as the stack's own CJK faces do: Han text lays out in a row
/// as tall as Latin text, with its ink at the height of the Latin capitals, and fits the monospace family's rows in
/// that family. A face for another script stays on the baseline and may grow the row, and with [`CjkRows::Grow`] the
/// CJK face does too.
#[trial]
fn an_on_demand_cjk_face_keeps_the_app_faces_row() {
    let cjk = write("row-cjk.otf", CJK);
    let arabic = write("row-arabic.ttf", ARABIC);
    let files = Files::new(vec![("Hani", vec![cjk]), ("Arab", vec![arabic])]);
    let measure = |rows: CjkRows| {
        let mut frames = Frames::new();
        UiFonts::new(&I18nScripts)
            .app_face("ui", egui_face("Ubuntu-Light"), &[FontRef::proportional()])
            .app_face("mono", egui::FontData::from_static(SYMBOLS2), &[FontRef::monospace()])
            .system_fonts(SystemFonts::Off)
            .cjk_rows(rows)
            .on_demand(Arc::clone(&files) as Arc<dyn FontCandidates>)
            .install(&frames.ctx);
        show(&mut frames, "H 中");
        show(&mut frames, "ع");
        assert!(draws(&frames, '中') && draws(&frames, 'ع'), "the loader registered both faces");
        let align = |path_name: &str| {
            let (name, ..) = registered_names(&frames).into_iter().find(|(_, path, _)| path.ends_with(path_name)).expect("the face is registered");
            frames.ctx.fonts(|f| f.definitions().font_data.get(&name).map(|data| data.tweak.fallback_align)).expect("egui holds the face")
        };
        assert_eq!(align("row-arabic.ttf"), FallbackAlign::Baseline, "the Arabic face sits on the baseline and grows the row");
        let (.., above) = row_and_baseline_in(&frames.ctx, "中", FontFamily::Proportional);
        ((row_and_ink(&frames.ctx, "H"), row_and_ink(&frames.ctx, "中")), above, row_and_baseline_in(&frames.ctx, "中", FontFamily::Monospace))
    };

    let (((latin_row, latin_ink), (cjk_row, cjk_ink)), above, (mono_cjk_row, mono_row, mono_above)) = measure(CjkRows::Fit);
    assert_eq!(cjk_row, latin_row, "Han text keeps the Latin row's height");
    assert!((cjk_ink - latin_ink).abs() <= 0.1 * ROW_PROBE_SIZE, "Han ink at {cjk_ink}, Latin capitals at {latin_ink}, from the row's middle");
    assert!(mono_cjk_row <= mono_row.ceil(), "monospace Han text keeps the monospace face's row height: {mono_cjk_row} against {mono_row}");
    assert!((mono_above - above).abs() <= 0.75, "Han ink {mono_above} above the monospace baseline, {above} above the proportional one");

    let (((latin_row, _), (cjk_row, _)), ..) = measure(CjkRows::Grow);
    assert!(cjk_row > latin_row, "with Grow the CJK face's taller line grows the row: {cjk_row} against {latin_row}");
}

/// A document run uses the baseline copy of an on-demand CJK face even when it first seeds the interface chain.
#[trial]
fn a_served_document_uses_the_baseline_copy_of_an_on_demand_cjk_face() {
    let cjk = write("document-cjk.otf", CJK);
    let files = Files::new(vec![("Hani", vec![cjk])]);
    let mut frames = Frames::new();
    install(&frames, &files);
    assert_document_uses_baseline_copy(&mut frames);

    // The normal fixture seeds the interface chain when it installs its default fonts.
    let ctx = egui::Context::default();
    ctx.set_fonts(deflated_default_definitions());
    let mut frames = Frames::over(ctx);
    OnDemandFonts::new(files.clone(), None).install(&frames.ctx);
    show(&mut frames, "中");
    let (name, ..) = registered_names(&frames).pop().expect("the interface fallback was registered before the document");
    let ui_align = frames.ctx.fonts(|f| f.definitions().font_data[&name].tweak.fallback_align);
    assert_eq!(ui_align, FallbackAlign::Center, "the UI uses the fitted copy before the document seeds its chain");
    let checks = files.checks();
    assert_document_uses_baseline_copy(&mut frames);
    assert_eq!(files.checks(), checks, "the first document run uses the existing fallback without reading it again");
}

/// Reloading a non-leading face preserves the document baseline copy of a retained on-demand CJK fallback.
#[trial]
fn a_served_document_keeps_the_baseline_copy_after_reloading_definitions() {
    let cjk = write("reloaded-document-cjk.otf", CJK);
    let files = Files::new(vec![("Hani", vec![cjk])]);
    let mut frames = Frames::new();
    UiFonts::new(&I18nScripts)
        .app_face("ui", egui_face("Ubuntu-Light"), &[FontRef::proportional()])
        .app_face("secondary", egui::FontData::from_static(ARABIC), &[FontRef::proportional()])
        .system_fonts(SystemFonts::Off)
        .on_demand(files.clone())
        .install(&frames.ctx);
    show(&mut frames, "中");
    let (name, ..) = registered_names(&frames).pop().expect("the CJK fallback was registered");
    let mut definitions = frames.ctx.fonts(|fonts| fonts.definitions().clone());
    let fitted = Arc::clone(&definitions.font_data[&name]);
    assert_eq!(fitted.tweak.fallback_align, FallbackAlign::Center, "the UI uses the fitted copy");
    Arc::make_mut(definitions.font_data.get_mut("secondary").expect("the non-leading face")).tweak.scale *= 0.75;
    let checks = files.checks();
    load(&frames.ctx, definitions);

    assert_document_uses_baseline_copy(&mut frames);
    frames.ctx.fonts(|fonts| {
        assert!(Arc::ptr_eq(&fitted, &fonts.definitions().font_data[&name]), "the reload retained the fitted copy");
    });
    assert_eq!(files.checks(), checks, "the retained fallback was not read again");
}

/// Reloading a non-leading face keeps a queued CJK fallback on the document baseline.
#[trial]
fn a_served_document_uses_a_cjk_fallback_queued_before_reloading_definitions() {
    let cjk = write("queued-document-cjk.otf", CJK);
    let files = Files::new(vec![("Hani", vec![cjk])]);
    let mut frames = Frames::new();
    UiFonts::new(&I18nScripts)
        .app_face("ui", egui_face("Ubuntu-Light"), &[FontRef::proportional()])
        .app_face("secondary", egui::FontData::from_static(ARABIC), &[FontRef::proportional()])
        .system_fonts(SystemFonts::Off)
        .on_demand(files.clone())
        .install(&frames.ctx);
    frames.frame(vec![], |_| {});
    frames.frame(vec![], |ui| {
        ui.label("中");
    });

    let (name, ..) = registered_names(&frames).pop().expect("the CJK fallback was queued");
    let mut definitions = frames.ctx.fonts(|fonts| fonts.definitions().clone());
    assert!(!definitions.font_data.contains_key(&name), "the reload happens before the queued face is installed");
    Arc::make_mut(definitions.font_data.get_mut("secondary").expect("the non-leading face")).tweak.scale *= 0.75;
    let checks = files.checks();
    load(&frames.ctx, definitions);

    assert_document_uses_baseline_copy(&mut frames);
    let ui_align = frames.ctx.fonts(|fonts| fonts.definitions().font_data[&name].tweak.fallback_align);
    assert_eq!(ui_align, FallbackAlign::Center, "the UI still uses the fitted copy");
    assert_eq!(files.checks(), checks, "the queued fallback was not read again");
}

/// Reloading definitions after a CJK fallback is installed drops its baseline copy from served documents.
#[trial]
fn a_served_document_drops_an_installed_cjk_fallback_on_reload() {
    let cjk = write("dropped-document-cjk.otf", CJK);
    let files = Files::new(vec![("Hani", vec![cjk])]);
    let mut frames = Frames::new();
    install(&frames, &files);
    let color = egui::Color32::WHITE;
    let mut galley = None;
    frames.frame(vec![], |ui| {
        galley = Some(ui.painter().layout_no_wrap("中".to_owned(), FontId::proportional(14.0), color));
    });
    let replacement = frames.ctx.fonts(|fonts| fonts.definitions().clone());
    let galley = galley.expect("the first frame laid out the missing glyph");
    // Reuse the galley so the scan sees the missing glyph without any text layout in this pass.
    // egui can then install the fallback immediately, while the loader still marks it as queued.
    frames.frame(vec![], |ui| {
        ui.painter().galley(ui.cursor().min, Arc::clone(&galley), color);
    });
    let (name, ..) = registered_names(&frames).pop().expect("the scan registered the CJK fallback");
    let align = frames.ctx.fonts(|fonts| fonts.definitions().font_data[&name].tweak.fallback_align);
    assert_eq!(align, FallbackAlign::Center, "egui installed the fitted fallback before the reload");
    load(&frames.ctx, replacement);
    OnDemandFonts::new(Arc::new(NoCandidates), None).install(&frames.ctx);

    let run = until_in_face(&mut frames, "H", ROW_PROBE_SIZE, &Arc::default());
    let font = &run.galley.job.sections.first().expect("the document run has a section").format.font_id;
    assert!(!draws(&frames, '中'), "the replacement interface has no Han fallback");
    assert!(!frames.ctx.fonts_mut(|fonts| fonts.has_glyph(font, '中')), "the document drops the removed interface fallback too");
}

fn assert_document_uses_baseline_copy(frames: &mut Frames) {
    show(frames, "中");
    assert!(draws(frames, '中'), "the interface draws Han with the on-demand face");

    let run = until_in_face(frames, "中", ROW_PROBE_SIZE, &Arc::default());
    let font = &run.galley.job.sections.first().expect("the document run has a section").format.font_id;
    assert!(frames.ctx.fonts_mut(|f| f.has_glyph(font, '中')), "the document family draws Han through the interface fallback");
    let glyph = &run.galley.rows.first().expect("the document run has a row").row.glyphs[0];
    assert_eq!(glyph.font_face_align, FallbackAlign::Baseline, "the fallback glyph sits on the document face's baseline");
}

/// On-demand CJK copies stay on the baseline in families whose primary has no room below it.
#[trial]
fn an_on_demand_cjk_face_stays_visible_in_families_without_descent() {
    let path = write("no-descent-cjk.otf", CJK);
    let files = Files::new(vec![("Hani", vec![path])]);
    let mut frames = Frames::new();
    let named = FontRef::named("no-descent");
    UiFonts::new(&I18nScripts)
        .app_face("ui", egui_face("Ubuntu-Light"), &[FontRef::proportional()])
        .app_face("no descent", primary_without_descent(), &[FontRef::monospace(), named.clone()])
        .system_fonts(SystemFonts::Off)
        .on_demand(files)
        .install(&frames.ctx);
    show(&mut frames, "中");
    let (fitted, ..) = registered_names(&frames).pop().expect("the proportional copy was registered");
    frames.ctx.fonts(|fonts| {
        let definitions = fonts.definitions();
        let mono = definitions.families[&FontFamily::Monospace].last().expect("the monospace fallback");
        let named = definitions.families[&named.family()].last().expect("the named fallback");
        assert_eq!(mono, named, "both families use the same unfitted copy");
        assert_ne!(mono, &fitted, "the proportional family keeps its fitted copy");
        let tweak = &definitions.font_data[mono].tweak;
        assert_eq!(tweak.fallback_align, FallbackAlign::Baseline, "the unfitted copy sits on the baseline");
        assert!(tweak.scale.is_finite() && tweak.scale > 0.0, "the unfitted copy stays visible");
    });
    frames.ctx.fonts_mut(|fonts| {
        let mono = FontId::monospace(ROW_PROBE_SIZE);
        let named = FontId::new(ROW_PROBE_SIZE, named.family());
        assert!(fonts.has_glyph(&mono, '中') && fonts.has_glyph(&named, '中'), "both families draw Han with the shared fallback");
    });
}

/// An on-demand CJK face fits the replacement rows when definitions change after layout.
#[trial]
fn an_on_demand_cjk_face_refits_when_definitions_change_after_layout() {
    let cjk = write("refitted-cjk.otf", CJK);
    let files = Files::new(vec![("Hani", vec![cjk])]);
    let stack = |scale| {
        let mut primary = egui_face("Ubuntu-Light");
        primary.tweak.scale = scale;
        UiFonts::new(&I18nScripts).app_face("ui", primary, &[FontRef::proportional()]).system_fonts(SystemFonts::Off).stack()
    };
    let old = stack(0.25);
    let replacement = stack(0.5);
    let mut frames = Frames::new();
    old.install(&frames.ctx);
    OnDemandFonts::new(files.clone(), None).install(&frames.ctx);
    frames.frame(vec![], |_| {});

    let mut definitions = Some(replacement.flat_definitions());
    frames.frame(vec![], |ui| {
        ui.label("中");
        if let Some(definitions) = definitions.take() {
            load(ui.ctx(), definitions);
        }
    });
    show(&mut frames, "中");
    let fitted = |frames: &Frames| {
        let (name, ..) = registered_names(frames).pop().expect("the CJK face is registered");
        frames.ctx.fonts(|fonts| fonts.definitions().font_data[&name].tweak.clone())
    };

    let mut reference = Frames::new();
    replacement.install(&reference.ctx);
    OnDemandFonts::new(files, None).install(&reference.ctx);
    show(&mut reference, "中");
    assert!(draws(&frames, '中'), "the replacement stack draws Han");
    assert_eq!(fitted(&frames), fitted(&reference), "the fallback matches a fit made against the replacement stack from the start");
}

/// An installed CJK face fits new rows from its retained bytes after its source file is removed.
#[trial]
fn an_on_demand_cjk_face_refits_without_its_source_file() {
    let cjk = write("removed-refit-cjk.ttc", &collection(&[ARABIC, CJK]));
    let files = Files::new(vec![("Hani", vec![cjk.clone()])]);
    let mut frames = Frames::new();
    install(&frames, &files);
    show(&mut frames, "中");
    assert!(draws(&frames, '中'), "the installed fallback draws Han");
    let registration = registered_names(&frames).pop().expect("the CJK fallback is registered");
    let (name, ..) = &registration;
    let mut definitions = frames.ctx.fonts(|fonts| fonts.definitions().clone());
    let original = Arc::clone(&definitions.font_data[name]);
    let checks = files.checks();

    Arc::make_mut(definitions.font_data.get_mut("ui").expect("the primary face")).tweak.scale *= 0.25;
    std::fs::remove_file(&cjk).expect("remove the CJK candidate");
    load(&frames.ctx, definitions);
    show(&mut frames, "中");

    assert!(draws(&frames, '中'), "the refitted fallback still draws Han");
    assert_eq!(registered_names(&frames), std::slice::from_ref(&registration), "the refit keeps the name, path, and face index");
    assert_eq!(files.checks(), checks, "the refit needs no candidate checks");
    frames.ctx.fonts(|fonts| {
        let refitted = &fonts.definitions().font_data[name];
        assert!(refitted.tweak.scale < original.tweak.scale, "the smaller row shrinks the fallback");
        assert!(Arc::ptr_eq(&refitted.font, &original.font), "the refit shares the installed font bytes");
    });
}

/// A refitted CJK fallback stays ahead of a fallback registered later.
#[trial]
fn refitting_an_on_demand_cjk_face_preserves_fallback_order() {
    let cjk = write("refit-order-cjk.otf", CJK);
    let arabic = write("refit-order-arabic.ttf", ARABIC);
    let files = Files::new(vec![("Hani", vec![cjk]), ("Arab", vec![arabic])]);
    let mut frames = Frames::new();
    install(&frames, &files);
    show(&mut frames, "中");
    show(&mut frames, "ع");

    let mut definitions = frames.ctx.fonts(|fonts| fonts.definitions().clone());
    let families = definitions.families.clone();
    let [(cjk, ..), (arabic, ..)]: [_; 2] = registered_names(&frames).try_into().expect("both fallbacks are registered");
    assert!(families[&FontFamily::Proportional].ends_with(&[cjk.clone(), arabic]), "new fallbacks are appended in registration order");
    let original_scale = definitions.font_data[&cjk].tweak.scale;
    Arc::make_mut(definitions.font_data.get_mut("ui").expect("the primary face")).tweak.scale *= 0.25;
    load(&frames.ctx, definitions);
    show(&mut frames, "中 ع");

    frames.ctx.fonts(|fonts| {
        assert!(fonts.definitions().font_data[&cjk].tweak.scale < original_scale, "the CJK copy shrinks to fit the shorter primary row");
        assert_eq!(fonts.definitions().families, families, "the refit preserves every family's fallback order");
    });
}

/// An on-demand CJK copy promoted to family lead uses baseline metrics and stays stable across later passes.
#[trial]
fn an_on_demand_cjk_face_stops_refitting_when_it_leads() {
    let cjk = write("promoted-cjk.otf", CJK);
    let arabic = write("after-promoted-cjk.ttf", ARABIC);
    let files = Files::new(vec![("Hani", vec![cjk]), ("Arab", vec![arabic])]);
    let mut frames = Frames::new();
    install(&frames, &files);
    show(&mut frames, "中");
    show(&mut frames, "ع");

    let [(cjk, ..), (arabic, ..)]: [_; 2] = registered_names(&frames).try_into().expect("both fallbacks are registered");
    let mut definitions = frames.ctx.fonts(|fonts| fonts.definitions().clone());
    let mut baseline = egui::FontData::from_static(CJK).tweak;
    baseline.set_baseline_fallback(true);
    assert_ne!(definitions.font_data[&cjk].tweak, baseline, "the original fallback fits the previous primary's rows");
    definitions.families.insert(FontFamily::Proportional, vec![cjk, arabic.clone()]);
    load(&frames.ctx, definitions);
    frames.frame(vec![], |_| {});
    frames.frame(vec![], |_| {});

    let names = registered_names(&frames);
    let promoted = frames.ctx.fonts(|fonts| fonts.definitions().clone());
    let (lead, ..) = &names[0];
    assert_eq!(promoted.families[&FontFamily::Proportional], [lead.clone(), arabic], "the promoted face stays ahead of the Arabic fallback");
    assert_eq!(promoted.font_data[lead].tweak, baseline, "the promoted face uses its baseline metrics");
    for _ in 0..3 {
        frames.frame(vec![], |_| {});
        // egui reports the preceding pass's requests.
        let causes = frames.ctx.repaint_causes();
        assert!(!causes.iter().any(|cause| cause.file.ends_with("fonts/on_demand.rs")), "the promoted copy stops requesting refit passes");
        assert_eq!(registered_names(&frames), names, "later passes keep the same registrations");
        frames.ctx.fonts(|fonts| {
            let current = fonts.definitions();
            assert_eq!(current.families, promoted.families, "later passes keep the same chains");
            assert!(Arc::ptr_eq(&current.font_data[lead], &promoted.font_data[lead]), "later passes reuse the promoted copy");
        });
    }
}

/// Refitting an on-demand CJK face preserves the Arabic fallback and the candidate read counts of other scripts.
#[trial]
fn refitting_an_on_demand_cjk_face_keeps_the_arabic_fallback() {
    let cjk = write("refit-with-arabic.otf", CJK);
    let arabic = write("retained-arabic.ttf", ARABIC);
    let devanagari = write("non-covering-devanagari.ttf", ARABIC);
    let files = Files::new(vec![("Hani", vec![cjk.clone()]), ("Arab", vec![arabic.clone()]), ("Deva", vec![devanagari])]);
    let mut frames = Frames::new();
    install(&frames, &files);
    show(&mut frames, "中");
    show(&mut frames, "ع");
    // Exhaust both scripts by asking for glyphs their candidates lack.
    show(&mut frames, "𠀀 अ");
    let checks = files.checks();

    let (name, ..) = registered_names(&frames).into_iter().find(|(_, path, _)| *path == arabic).expect("the Arabic fallback is registered");
    let mut definitions = frames.ctx.fonts(|fonts| fonts.definitions().clone());
    let original = Arc::clone(&definitions.font_data[&name]);
    Arc::make_mut(definitions.font_data.get_mut("ui").expect("the primary face")).tweak.scale *= 0.5;
    std::fs::remove_file(&arabic).expect("remove the Arabic candidate");
    load(&frames.ctx, definitions);
    show(&mut frames, "中 ع अ");

    assert!(draws(&frames, '中') && draws(&frames, 'ع'), "the refitted CJK face and the retained Arabic face both draw");
    assert!(registered(&frames).contains(&(cjk, 0)) && registered(&frames).contains(&(arabic, 0)), "both fallbacks are registered");
    assert_eq!(files.checks(), checks, "refitting does not cause any candidates to be read again");
    frames.ctx.fonts(|fonts| {
        assert!(Arc::ptr_eq(&original, &fonts.definitions().font_data[&name]), "egui still holds the original Arabic face");
    });
}

/// A CJK face queued by the previous loader is replaced by one that uses the new stack's row settings.
#[trial]
fn a_queued_cjk_face_uses_the_replacement_loaders_rows() {
    let cjk = write("replaced-loader-cjk.otf", CJK);
    let files = Files::new(vec![("Hani", vec![cjk])]);
    let stack = |scale, rows| {
        let mut primary = egui_face("Ubuntu-Light");
        primary.tweak.scale = scale;
        UiFonts::new(&I18nScripts)
            .app_face("ui", primary, &[FontRef::proportional()])
            .system_fonts(SystemFonts::Off)
            .cjk_rows(rows)
            .on_demand(files.clone())
    };
    for (previous, scale, rows) in [(CjkRows::Fit, 0.5, CjkRows::Fit), (CjkRows::Fit, 0.25, CjkRows::Grow), (CjkRows::Grow, 0.25, CjkRows::Fit)] {
        let mut frames = Frames::new();
        stack(0.25, previous).install(&frames.ctx);
        frames.frame(vec![], |_| {});
        frames.frame(vec![], |ui| {
            ui.label("中");
        });
        let (name, ..) = registered_names(&frames).pop().expect("the old loader queued a CJK face");
        assert!(!frames.ctx.fonts(|fonts| fonts.definitions().font_data.contains_key(&name)), "the old copy is still queued");

        stack(scale, rows).install(&frames.ctx);
        show(&mut frames, "中");
        assert!(draws(&frames, '中'), "the replacement stack draws Han");
        let mut reference = Frames::new();
        stack(scale, rows).install(&reference.ctx);
        show(&mut reference, "中");
        let (row, ink) = row_and_ink(&frames.ctx, "中");
        let (reference_row, reference_ink) = row_and_ink(&reference.ctx, "中");
        assert_eq!(row, reference_row, "Han keeps the row height of a face loaded under the new stack from the start");
        assert!((ink - reference_ink).abs() <= 0.75, "Han ink stays near the midpoint of a face loaded under the new stack from the start");
    }
}

/// A later fallback gets a distinct slot when a replacement loader inherits slot one.
#[trial]
fn a_queued_cjk_face_keeps_its_slot_when_the_replacement_loader_adds_a_fallback() {
    let cjk = write("queued-slot-cjk.otf", CJK);
    let arabic = write("queued-slot-arabic.ttf", ARABIC);
    let files = Files::new(vec![("Hani", vec![cjk.clone()]), ("Arab", vec![arabic.clone()])]);
    let mut frames = Frames::new();
    install(&frames, &files);
    show(&mut frames, "ع");
    frames.frame(vec![], |ui| {
        ui.label("中");
    });
    let [(first, ..), (queued, ..)]: [_; 2] = registered_names(&frames).try_into().expect("Arabic is installed and Han is queued");
    assert_ne!(first, queued, "the queued fallback uses a later slot");
    assert!(!frames.ctx.fonts(|fonts| fonts.definitions().font_data.contains_key(&queued)), "the CJK fallback is still queued");

    install(&frames, &files);
    show(&mut frames, "中");
    assert_eq!(registered(&frames), [(cjk.clone(), 0)], "only the queued face carries over");
    show(&mut frames, "ع");
    assert_eq!(registered(&frames), [(cjk, 0), (arabic, 0)], "the new loader registers Arabic after the retained CJK face");
    let [(retained, ..), (later, ..)]: [_; 2] = registered_names(&frames).try_into().expect("both fallbacks are registered");
    assert_eq!(retained, queued, "the retained CJK face keeps its copy name");
    assert_ne!(retained.split_whitespace().next(), later.split_whitespace().next(), "the later fallback uses a different slot");
    assert!(draws(&frames, '中') && draws(&frames, 'ع'), "the two faces remain independently available");
}

/// An on-demand symbol face keeps its own metrics even if it maps a Han letter.
#[trial]
fn an_on_demand_symbol_face_that_maps_han_is_left_unfitted() {
    let path = write("symbols-mapped-to-han.ttf", &remap_one_glyph(SYMBOLS2, '⏎', '中'));
    let files = Files::new(vec![("Hani", vec![path])]);
    let mut frames = Frames::new();
    install(&frames, &files);
    show(&mut frames, "中");
    assert!(draws(&frames, '中'), "the symbol face still provides the mapped Han glyph");
    let (name, ..) = registered_names(&frames).pop().expect("the symbol face is registered");
    let mut expected = egui::FontData::from_static(SYMBOLS2).tweak;
    expected.set_baseline_fallback(true);
    frames.ctx.fonts(|fonts| {
        assert_eq!(fonts.definitions().font_data[&name].tweak, expected, "the symbol face keeps its own baseline metrics");
    });
}

/// A CJK subset without any of the usual sample characters still scales its outlines to fit the row.
#[trial]
fn an_on_demand_cjk_subset_fits_its_mapped_glyph() {
    assert_on_demand_subset_fits_row("subset-cjk.otf", '𠀀', "Hani");
}

/// A subset whose only character is supplementary kana still fits the row.
#[trial]
fn an_on_demand_supplementary_kana_subset_fits_its_mapped_glyph() {
    assert_on_demand_subset_fits_row("subset-kana.otf", '\u{1B000}', "Kana");
}

/// A subset with only halfwidth katakana still fits the row.
#[trial]
fn an_on_demand_halfwidth_katakana_subset_fits_its_mapped_glyph() {
    assert_on_demand_subset_fits_row("subset-halfwidth-katakana.otf", '\u{FF76}', "Kana");
}

/// A subset with only halfwidth Hangul still fits the row.
#[trial]
fn an_on_demand_halfwidth_hangul_subset_fits_its_mapped_glyph() {
    assert_on_demand_subset_fits_row("subset-halfwidth-hangul.otf", '\u{FFA1}', "Hang");
}

/// A Latin fixture whose line metrics leave no room below the baseline.
pub(super) fn primary_without_descent() -> egui::FontData {
    let data = egui_face("Ubuntu-Light");
    let font = skrifa::raw::FontRef::new(data.bytes()).expect("the Latin fixture's tables");
    let mut builder = FontBuilder::new();
    for record in font.table_directory().table_records() {
        let tag = record.tag();
        let bytes = font.table_data(tag).expect("the fixture's table").as_bytes();
        let descent_and_gap = match &tag.to_be_bytes() {
            b"hhea" => 6..10,
            b"OS/2" => 70..74,
            _ => {
                builder.add_raw(tag, bytes);
                continue;
            }
        };
        let mut bytes = bytes.to_vec();
        bytes[descent_and_gap].fill(0);
        builder.add_raw(tag, bytes);
    }
    egui::FontData::from_owned(builder.build())
}

/// Copies a fixture's tables with a character map that exposes only one outline.
pub(super) fn remap_one_glyph(bytes: &[u8], from: char, to: char) -> Vec<u8> {
    let font = skrifa::FontRef::new(bytes).expect("the fixture parses");
    let glyph = font.charmap().map(from).expect("the fixture maps the source glyph");
    let cmap = Cmap::from_mappings([(to, GlyphId::new(glyph.to_u32()))]).expect("a map with one character");
    let mut builder = FontBuilder::new();
    builder.add_table(&cmap).expect("the subset's character map");
    let fixture = skrifa::raw::FontRef::new(bytes).expect("the fixture's tables");
    for record in fixture.table_directory().table_records() {
        let tag = record.tag().to_be_bytes();
        if &tag != b"cmap" {
            let data = fixture.table_data(record.tag()).expect("the fixture's table");
            builder.add_raw(write_fonts::types::Tag::new(&tag), data.as_bytes());
        }
    }
    builder.build()
}

fn assert_on_demand_subset_fits_row(filename: &str, c: char, script: &'static str) {
    let path = write(filename, &remap_one_glyph(CJK, '中', c));
    let files = Files::new(vec![(script, vec![path])]);
    let mut primary = egui_face("Ubuntu-Light");
    primary.tweak.scale *= 0.5;
    let mut frames = Frames::new();
    UiFonts::new(&I18nScripts)
        .app_face("ui", primary, &[FontRef::proportional()])
        .system_fonts(SystemFonts::Off)
        .on_demand(files)
        .install(&frames.ctx);

    let text = c.to_string();
    show(&mut frames, &text);
    assert!(draws(&frames, c), "the on-demand subset draws its character");
    let (name, ..) = registered_names(&frames).pop().expect("the subset is registered");
    let scale = frames.ctx.fonts(|f| f.definitions().font_data[&name].tweak.scale);
    assert!(scale < 1.0, "the mapped glyph is scaled down to fit the shorter row: {scale}");
    assert_eq!(row_and_ink(&frames.ctx, &text).0, row_and_ink(&frames.ctx, "H").0, "the subset keeps the Latin row's height");
}

/// The built-in monospace family and a named family called monospace each get their own fitted fallback.
#[trial]
fn a_named_monospace_family_gets_its_own_on_demand_cjk_face() {
    let path = write("named-family-cjk.otf", CJK);
    let files = Files::new(vec![("Hani", vec![path])]);
    let named = FontRef::named("monospace");
    let mut frames = Frames::new();
    UiFonts::new(&I18nScripts)
        .app_face("ui", egui_face("Ubuntu-Light"), &[FontRef::proportional(), named.clone()])
        .app_face("mono", egui_face("Hack"), &[FontRef::monospace()])
        .system_fonts(SystemFonts::Off)
        .on_demand(files)
        .install(&frames.ctx);

    show(&mut frames, "中");
    assert!(draws(&frames, '中'), "the loader registered the CJK face");
    frames.ctx.fonts(|f| {
        let defs = f.definitions();
        let builtin = defs.families[&FontFamily::Monospace].last().expect("the built-in fallback");
        let named = defs.families[&named.family()].last().expect("the named fallback");
        assert_ne!(builtin, named, "egui can store the two families' fitted copies separately");
    });
}

fn registered_names(frames: &Frames) -> Vec<(String, PathBuf, u32)> {
    craft_ui::fonts::on_demand_registered(&frames.ctx)
}

#[trial]
fn the_han_preference_follows_the_ui_language_then_the_os_locale() {
    let is =
        |ui: &str, os: Option<&str>, want: Option<Han>| assert_eq!(format!("{:?}", han_for_locale(ui, os)), format!("{want:?}"), "{ui} on {os:?}");
    is("ja", Some("en_US"), Some(Han::Japanese));
    is("zh-hant", Some("ja_JP"), Some(Han::Traditional));
    is("zh-hans", Some("ko_KR"), Some(Han::Simplified));
    is("ko", None, Some(Han::Korean));
    // A UI language that isn't written with Han defers to the OS locale.
    is("en", Some("ja_JP"), Some(Han::Japanese));
    is("de", Some("ko_KR"), Some(Han::Korean));
    is("en", Some("zh-Hant-TW"), Some(Han::Traditional));
    is("en", Some("zh-Hans-CN"), Some(Han::Simplified));
    is("en", Some("en_US"), None);
    is("en", None, None);
}

#[trial]
fn the_deflated_defaults_are_eguis_default_faces_and_draw_its_icons() {
    use epaint_default_fonts::special_emojis::{GIT, GITHUB, OS_ANDROID, OS_APPLE, OS_WINDOWS};
    use epaint_default_fonts::{EGUI_ICONS, EMOJI_ICON, HACK_REGULAR, NOTO_EMOJI_REGULAR, UBUNTU_LIGHT};
    let defaults = deflated_default_definitions();
    for (name, bytes, scale) in [("Hack", HACK_REGULAR, 1.0), ("Ubuntu-Light", UBUNTU_LIGHT, 1.0), ("egui-icons", EGUI_ICONS, 0.90)] {
        let data = defaults.font_data.get(name).unwrap_or_else(|| panic!("{name} is a default face"));
        assert!(data.bytes() == bytes, "{name} holds egui's bytes");
        assert_eq!(data.tweak.scale, scale, "{name}'s scale");
    }
    // The opt-in monochrome emoji faces.
    for (data, bytes, scale) in [(craft_ui::fonts::noto_emoji(), NOTO_EMOJI_REGULAR, 0.81), (craft_ui::fonts::emoji_icon_font(), EMOJI_ICON, 0.90)] {
        let data = data.expect("the emoji face inflates");
        assert!(data.bytes() == bytes);
        assert_eq!(data.tweak.scale, scale);
    }

    // egui's own icons draw in both families, which the strict missing-glyph policy of headless runs depends on. The
    // penguin (`OS_LINUX`) is a plain emoji that only an emoji face draws, so it is left out: a runner's system fonts
    // decide whether it draws.
    let mut frames = Frames::new();
    frames.ctx.set_fonts(defaults);
    for _ in 0..2 {
        frames.frame(vec![], |_| {});
    }
    for family in [FontId::proportional(14.0), FontId::monospace(14.0)] {
        for icon in [GIT, GITHUB, OS_ANDROID, OS_APPLE, OS_WINDOWS] {
            assert!(frames.ctx.fonts_mut(|f| f.has_glyph(&family, icon)), "{icon} in {:?}", family.family);
        }
    }
}

/// The suite's default definitions are egui's own definitions with Inter in front: the monospace family is unchanged,
/// and Inter Regular and Inter SemiBold lead the proportional and semibold families ahead of egui's proportional
/// chain. Inter adds exactly those two faces and the semibold family.
#[trial]
fn the_deflated_defaults_lead_with_inter_in_the_proportional_and_semibold_families() {
    let defaults = deflated_default_definitions();
    let egui = deflated_egui_definitions();
    let chain = |definitions: &egui::FontDefinitions, family: &FontFamily| definitions.families.get(family).cloned().unwrap_or_default();
    let semibold = FontFamily::Name(SEMIBOLD.into());
    let egui_proportional = chain(&egui, &FontFamily::Proportional);
    assert!(!egui_proportional.is_empty(), "egui's proportional chain holds faces");

    assert_eq!(chain(&defaults, &FontFamily::Monospace), chain(&egui, &FontFamily::Monospace), "monospace is egui's");
    let proportional = chain(&defaults, &FontFamily::Proportional);
    let semibold_chain = chain(&defaults, &semibold);
    let (proportional_lead, proportional_rest) = proportional.split_first().expect("the proportional family has faces");
    let (semibold_lead, semibold_rest) = semibold_chain.split_first().expect("the semibold family has faces");
    assert!(proportional_lead.starts_with("Inter-") && semibold_lead.starts_with("Inter-"), "Inter leads both families");
    assert_ne!(proportional_lead, semibold_lead, "regular and semibold lead with different faces");
    assert_eq!(proportional_rest, egui_proportional, "egui's chain follows Inter in the proportional family");
    assert_eq!(semibold_rest, egui_proportional, "egui's chain follows Inter in the semibold family");

    // No family beyond egui's two and the semibold one, and no face beyond egui's and the two Inter leads.
    assert_eq!(defaults.families.len(), egui.families.len() + 1, "only the semibold family is added");
    assert!(egui.families.keys().all(|family| defaults.families.contains_key(family)), "egui's families are kept");
    assert!(defaults.families.contains_key(&semibold), "the semibold family exists");
    let mut added: Vec<&String> = defaults.font_data.keys().filter(|name| !egui.font_data.contains_key(*name)).collect();
    added.sort();
    let mut leads = vec![proportional_lead, semibold_lead];
    leads.sort();
    assert_eq!(added, leads, "Inter adds exactly the two leading faces");
}

/// The egui-only definitions are the suite's defaults minus the Inter faces: the same faces with the same bytes and
/// scales, and egui's own family order, with no semibold family (its only face is Inter's).
#[trial]
fn the_deflated_egui_definitions_are_the_defaults_without_inter() {
    let defaults = deflated_default_definitions();
    let egui = deflated_egui_definitions();
    let names = |definitions: &egui::FontDefinitions| definitions.font_data.keys().cloned().collect::<Vec<_>>();
    let without_inter: Vec<String> = names(&defaults).into_iter().filter(|name| !name.starts_with("Inter-")).collect();
    assert_eq!(names(&egui), without_inter, "the same faces as the defaults, minus Inter");
    assert!(!egui.font_data.is_empty(), "egui's faces are there");
    for (name, data) in &egui.font_data {
        let default = defaults.font_data.get(name).unwrap_or_else(|| panic!("{name} is a default face"));
        assert!(data.bytes() == default.bytes(), "{name} holds the default's bytes");
        assert_eq!(data.tweak.scale, default.tweak.scale, "{name}'s scale");
        assert_eq!(data.index, default.index, "{name}'s collection index");
    }
    // The families are the defaults' with Inter taken out, in the defaults' order.
    for family in [FontFamily::Monospace, FontFamily::Proportional] {
        let expected: Vec<String> =
            defaults.families.get(&family).into_iter().flatten().filter(|name| !name.starts_with("Inter-")).cloned().collect();
        assert!(!expected.is_empty(), "{family:?} keeps egui's faces");
        assert_eq!(egui.families.get(&family), Some(&expected), "{family:?} chain");
    }
    assert_eq!(egui.families.len(), defaults.families.len() - 1, "only the semibold family is missing");
    assert!(!egui.families.contains_key(&FontFamily::Name(SEMIBOLD.into())), "no semibold family");
}

#[trial]
fn candidates_with_empty_outlines_are_skipped_for_the_next_usable_font() {
    let ghost = super::synthetic_ttf("GhostArabic", &[('ع', false)], false);
    assert_eq!(SystemCandidates.covers(&ghost, 'ع'), None, "mapped glyph without contours must not cover");
    let ghost_path = write("ghost-arabic.ttf", &ghost);
    let arabic_path = write("usable-arabic.ttf", ARABIC);
    let files = Files::new(vec![("Arab", vec![ghost_path, arabic_path.clone()])]);
    let mut frames = Frames::new();
    install(&frames, &files);

    show(&mut frames, "ع");
    assert!(draws(&frames, 'ع'));
    assert_eq!(registered(&frames), [(arabic_path, 0)]);

    // Collection regional lookup also skips a regional face whose glyph has no outline contours.
    let ghost_jp = super::synthetic_ttf("Noto Sans CJK JP", &[('日', false)], false);
    let usable_sc = super::synthetic_ttf("Noto Sans CJK SC", &[('日', true)], false);
    let ttc = write("ghost-regional.ttc", &collection(&[&ghost_jp, &usable_sc]));
    let files = Files::new(vec![("Hani", vec![ttc.clone()])]);
    let mut frames = Frames::new();
    UiFonts::new(&I18nScripts)
        .app_face("ui", egui_face("Ubuntu-Light"), &[FontRef::proportional()])
        .system_fonts(SystemFonts::Off)
        .ui_language("ja")
        .on_demand(Arc::clone(&files) as Arc<dyn FontCandidates>)
        .install(&frames.ctx);

    show(&mut frames, "日");
    assert_eq!(registered(&frames), [(ttc, 1)], "regional face with empty outline is skipped for the next covering face");
}

#[trial]
fn candidates_with_collapsed_outlines_are_skipped_for_the_next_usable_font() {
    let collapsed = super::synthetic_collapsed_ttf("CollapsedArabic", 'ع');
    let flat_horiz = super::synthetic_flat_ttf("FlatHorizArabic", 'ع', 500, 0);
    let flat_vert = super::synthetic_flat_ttf("FlatVertArabic", 'ع', 0, 500);
    assert_eq!(SystemCandidates.covers(&collapsed, 'ع'), None, "collapsed zero-length contour must not cover");
    assert_eq!(SystemCandidates.covers(&flat_horiz, 'ع'), None, "zero-height contour must not cover");
    assert_eq!(SystemCandidates.covers(&flat_vert, 'ع'), None, "zero-width contour must not cover");
    let diagonal = super::synthetic_flat_ttf("DiagonalArabic", 'ع', 500, 500);
    assert_eq!(SystemCandidates.covers(&diagonal, 'ع'), None, "a contour that retraces a diagonal has no area and must not cover");
    let collapsed_path = write("collapsed-arabic.ttf", &collapsed);
    let flat_horiz_path = write("flat-horiz-arabic.ttf", &flat_horiz);
    let flat_vert_path = write("flat-vert-arabic.ttf", &flat_vert);
    let arabic_path = write("usable-after-collapsed.ttf", ARABIC);
    let files = Files::new(vec![("Arab", vec![collapsed_path, flat_horiz_path, flat_vert_path, arabic_path.clone()])]);
    let mut frames = Frames::new();
    install(&frames, &files);

    show(&mut frames, "ع");
    assert!(draws(&frames, 'ع'));
    assert!(renders(&frames, 'ع'));
    assert_eq!(registered(&frames), [(arabic_path, 0)]);
}

#[trial]
fn ideographic_space_requires_cmap_coverage_and_allows_zero_contours() {
    let no_space = super::synthetic_ttf("NoSpace", &[('日', true)], false);
    let with_space = super::synthetic_ttf("WithSpace", &[('\u{3000}', false), ('\u{200B}', false), ('\u{2060}', false), ('\u{FEFF}', false)], false);
    assert_eq!(SystemCandidates.covers(&no_space, '\u{3000}'), None, "whitespace still requires a cmap entry");
    assert_eq!(SystemCandidates.covers(&with_space, '\u{3000}'), Some(0), "mapped whitespace is allowed with zero contours");
    for format_char in ['\u{200B}', '\u{2060}', '\u{FEFF}'] {
        assert_eq!(SystemCandidates.covers(&no_space, format_char), None, "invisible format chars still require a cmap entry");
        assert_eq!(SystemCandidates.covers(&with_space, format_char), Some(0), "mapped invisible format chars are allowed with zero contours");
    }

    let no_space_path = write("no-ideographic-space.ttf", &no_space);
    let with_space_path = write("with-ideographic-space.ttf", &with_space);
    let files = Files::new(vec![("Hani", vec![no_space_path, with_space_path.clone()])]);
    let mut frames = Frames::new();
    install(&frames, &files);

    show(&mut frames, "\u{3000}");
    assert_eq!(registered(&frames), [(with_space_path, 0)]);

    // Sample check (as used by fontconfig::fc_match) rejects a font if any sample character is a ghost glyph.
    let partial_sample = super::synthetic_ttf("PartialSample", &[('图', true), ('层', false)], false);
    let full_sample = super::synthetic_ttf("FullSample", &[('图', true), ('层', true)], false);
    assert!(!"图层".chars().all(|c| SystemCandidates.covers(&partial_sample, c).is_some()));
    assert!("图层".chars().all(|c| SystemCandidates.covers(&full_sample, c).is_some()));
}

#[trial]
fn unregistered_sibling_faces_in_a_collection_are_selected_while_preserving_read_budget() {
    let face0 = super::synthetic_ttf("Sibling0", &[('ب', true)], false);
    let face1 = super::synthetic_ttf("Sibling1", &[('ع', true)], false);
    let col = write("siblings.ttc", &collection(&[&face0, &face1]));
    let third = write("sibling-third.ttf", &super::synthetic_ttf("Sibling2", &[('پ', true)], false));
    let mut candidates = vec![col.clone()];
    candidates.extend(non_covering("siblings", MAX_SCRIPT_READS - 3));
    candidates.push(third.clone());
    let files = Files::new(vec![("Arab", candidates)]);
    let mut frames = Frames::new();
    install(&frames, &files);

    show(&mut frames, "ب");
    assert!(draws(&frames, 'ب'));
    assert_eq!(registered(&frames), [(col.clone(), 0)]);
    assert_eq!(files.checks(), 1);

    // A later request for the same script selects the unregistered sibling face (col, 1).
    show(&mut frames, "ع");
    assert!(draws(&frames, 'ع'));
    assert_eq!(registered(&frames), [(col.clone(), 0), (col.clone(), 1)]);
    assert_eq!(files.checks(), 2);

    // Once all faces of `col` are registered, `col` is skipped without being read, and the read
    // budget still reaches `third`.
    show(&mut frames, "پ");
    assert!(draws(&frames, 'پ'));
    assert_eq!(registered(&frames), [(col.clone(), 0), (col, 1), (third, 0)]);
    assert_eq!(files.checks(), MAX_SCRIPT_READS);
}

#[trial]
fn rereading_a_partly_registered_collection_uses_up_no_read_budget() {
    let face0 = super::synthetic_ttf("Partly0", &[('ب', true)], false);
    let face1 = super::synthetic_ttf("Partly1", &[('ع', true)], false);
    let col = write("partly.ttc", &collection(&[&face0, &face1]));
    let last = write("partly-last.ttf", &super::synthetic_ttf("PartlyLast", &[('پ', true)], false));
    let mut candidates = vec![col.clone()];
    candidates.extend(non_covering("partly", MAX_SCRIPT_READS - 2));
    candidates.push(last.clone());
    let files = Files::new(vec![("Arab", candidates)]);
    let mut frames = Frames::new();
    install(&frames, &files);

    show(&mut frames, "ب");
    assert_eq!(registered(&frames), [(col.clone(), 0)]);

    // `col` is read again for its unregistered face, which lacks 'پ'; that read must not take the
    // place of the last candidate in the bound.
    show(&mut frames, "پ");
    assert!(draws(&frames, 'پ'));
    assert_eq!(registered(&frames), [(col, 0), (last, 0)]);
}

#[trial]
fn registered_path_index_pair_is_excluded_even_when_covers_repeats_it() {
    let face0 = super::synthetic_ttf("Repeat0", &[('ب', true)], false);
    let face1 = super::synthetic_ttf("Repeat1", &[('日', true)], false);
    let col = write("repeat.ttc", &collection(&[&face0, &face1]));
    let fallback = write("repeat-fallback.ttf", &super::synthetic_ttf("RepeatFallback", &[('ع', true)], false));
    let files = Files::new(vec![("Arab", vec![col.clone(), fallback.clone()])]);
    files.cover_all.store(true, Ordering::Relaxed);
    let mut frames = Frames::new();
    install(&frames, &files);

    // `cover_all` returns face 0 for `col`: `(col, 0)` is registered, which only draws `'ب'`.
    show(&mut frames, "ب");
    assert!(draws(&frames, 'ب'));
    assert_eq!(registered(&frames), [(col.clone(), 0)]);

    // On a later request for `'ع'`, `cover_all` still returns face 0 for `col`; `(col, 0)` is
    // already registered so it is excluded instead of being registered twice, moving on to `fallback`.
    show(&mut frames, "ع");
    assert!(draws(&frames, 'ع'));
    assert_eq!(registered(&frames), [(col, 0), (fallback, 0)]);
}

#[trial]
fn shrunken_collection_still_loads_unregistered_face_below_new_count() {
    let face0 = super::synthetic_ttf("Shrunk0", &[('ب', true)], false);
    let face1 = super::synthetic_ttf("Shrunk1", &[('ع', true)], false);
    let col = write("shrunk.ttc", &collection(&[&face0, &face1]));
    let other = write("shrunk-other.ttf", &super::synthetic_ttf("ShrunkOther", &[('ب', true)], false));
    let files = Files::new(vec![("Arab", vec![col.clone(), other.clone()])]);
    let mut frames = Frames::new();
    install(&frames, &files);

    show(&mut frames, "ع");
    assert!(draws(&frames, 'ع'));
    assert_eq!(registered(&frames), [(col.clone(), 1)]);

    let shrunk = super::synthetic_ttf("ShrunkSingle", &[('پ', true)], false);
    std::fs::write(&col, &shrunk).expect("overwrite shrunk collection");

    show(&mut frames, "ب");
    assert!(draws(&frames, 'ب'));
    assert_eq!(registered(&frames), [(col.clone(), 1), (other.clone(), 0)]);

    show(&mut frames, "پ");
    assert!(draws(&frames, 'پ'));
    assert_eq!(registered(&frames), [(col.clone(), 1), (other, 0), (col, 0)]);
}

#[trial]
fn on_demand_coverage_matches_active_renderer_for_bitmap_color_and_outline_glyphs() {
    let bitmap = super::synthetic_bitmap_ttf("BitmapCJK", '日');
    let colr = super::synthetic_ttf("ColrCJK", &[('日', false)], true);
    let colrv1_empty_layers = super::synthetic_colr_v1_ttf("ColrV1EmptyLayers", '日', super::ColrV1Kind::EmptyLayers);
    let colrv1_empty_glyph = super::synthetic_colr_v1_ttf("ColrV1EmptyGlyph", '日', super::ColrV1Kind::EmptyGlyph);
    let colrv1_drawable = super::synthetic_colr_v1_ttf("ColrV1Drawable", '日', super::ColrV1Kind::Drawable);
    let svg_only = super::synthetic_svg_ttf("SvgCJK", '日', b"<svg/>");
    let ghost = super::synthetic_ttf("GhostCJK", &[('日', false)], false);
    let expected_color_or_bitmap = cfg!(feature = "color_fonts").then_some(0);

    assert_eq!(SystemCandidates.covers(&bitmap, '日'), expected_color_or_bitmap);
    assert_eq!(SystemCandidates.covers(&colr, '日'), expected_color_or_bitmap);
    assert_eq!(SystemCandidates.covers(&colrv1_empty_layers, '日'), None, "empty COLRv1 layer list must not cover");
    assert_eq!(SystemCandidates.covers(&colrv1_empty_glyph, '日'), None, "COLRv1 referencing empty glyph must not cover");
    assert_eq!(SystemCandidates.covers(&colrv1_drawable, '日'), expected_color_or_bitmap);
    assert_eq!(SystemCandidates.covers(&svg_only, '日'), None, "SVG-only glyphs are unsupported by the active renderer");
    assert_eq!(SystemCandidates.covers(&ghost, '日'), None, "cmap-only ghost glyphs never cover");

    // Collection and regional override respect the active renderer's bitmap support as well.
    let outline_sc = super::synthetic_ttf("Noto Sans CJK SC", &[('日', true)], false);
    let bitmap_jp = super::synthetic_bitmap_ttf("Noto Sans CJK JP", '日');
    let ttc = write("renderer-regional.ttc", &collection(&[&outline_sc, &bitmap_jp]));
    let files = Files::new(vec![("Hani", vec![ttc.clone()])]);
    let mut frames = Frames::new();
    UiFonts::new(&I18nScripts)
        .app_face("ui", egui_face("Ubuntu-Light"), &[FontRef::proportional()])
        .system_fonts(SystemFonts::Off)
        .ui_language("ja")
        .on_demand(Arc::clone(&files) as Arc<dyn FontCandidates>)
        .install(&frames.ctx);

    show(&mut frames, "日");
    let expected_index = u32::from(cfg!(feature = "color_fonts"));
    assert_eq!(registered(&frames), [(ttc, expected_index)]);
}

#[trial]
fn variable_on_demand_candidates_and_regional_faces_are_checked_at_registration_weight() {
    let collapsing = super::synthetic_variable_wght_ttf("VarCollapse", 'ع', 500, -500);
    let expanding = super::synthetic_variable_wght_ttf("VarExpand", 'ع', 0, 500);
    assert_eq!(SystemCandidates.covers(&collapsing, 'ع'), None, "outline collapsed at registration weight must not cover");
    assert_eq!(SystemCandidates.covers(&expanding, 'ع'), Some(0), "outline drawable at registration weight must cover");
    // A face whose weight axis has its minimum above its maximum is registered at its default.
    let backward = [&collapsing, &expanding].map(|font| SystemCandidates.covers(&super::with_backward_axis(font), 'ع'));
    assert_eq!(backward, [Some(0), None], "the outline at the default decides");

    let collapse_path = write("var-collapse.ttf", &collapsing);
    let expand_path = write("var-expand.ttf", &expanding);
    let files = Files::new(vec![("Arab", vec![collapse_path, expand_path.clone()])]);
    let mut frames = Frames::new();
    install(&frames, &files);

    show(&mut frames, "ع");
    assert!(draws(&frames, 'ع'));
    assert!(renders(&frames, 'ع'));
    assert_eq!(registered(&frames), [(expand_path, 0)]);

    // Regional lookup skips a regional face that collapses at weight 400.
    let collapse_jp = super::synthetic_variable_wght_ttf("Noto Sans CJK JP", '日', 500, -500);
    let usable_sc = super::synthetic_ttf("Noto Sans CJK SC", &[('日', true)], false);
    let ttc_collapse = write("var-regional-collapse.ttc", &collection(&[&collapse_jp, &usable_sc]));
    let files = Files::new(vec![("Hani", vec![ttc_collapse.clone()])]);
    let mut frames = Frames::new();
    UiFonts::new(&I18nScripts)
        .app_face("ui", egui_face("Ubuntu-Light"), &[FontRef::proportional()])
        .system_fonts(SystemFonts::Off)
        .ui_language("ja")
        .on_demand(Arc::clone(&files) as Arc<dyn FontCandidates>)
        .install(&frames.ctx);

    show(&mut frames, "日");
    assert_eq!(registered(&frames), [(ttc_collapse, 1)], "collapsing regional face at weight 400 falls back to the covering face");

    // Regional lookup selects a regional face that becomes drawable at weight 400.
    let expand_jp = super::synthetic_variable_wght_ttf("Noto Sans CJK JP", '日', 0, 500);
    let ttc_expand = write("var-regional-expand.ttc", &collection(&[&usable_sc, &expand_jp]));
    let files = Files::new(vec![("Hani", vec![ttc_expand.clone()])]);
    let mut frames = Frames::new();
    UiFonts::new(&I18nScripts)
        .app_face("ui", egui_face("Ubuntu-Light"), &[FontRef::proportional()])
        .system_fonts(SystemFonts::Off)
        .ui_language("ja")
        .on_demand(Arc::clone(&files) as Arc<dyn FontCandidates>)
        .install(&frames.ctx);

    show(&mut frames, "日");
    assert!(draws(&frames, '日'));
    assert!(renders(&frames, '日'));
    assert_eq!(registered(&frames), [(ttc_expand, 1)], "regional face drawable at weight 400 is selected");
}

/// A kept region still contributes missing glyphs to the on-demand font scan.
#[trial]
fn retained_paint_loads_a_missing_script_face() {
    let arabic = write("retained-arabic.ttf", ARABIC);
    let files = Files::new(vec![("Arab", vec![arabic.clone()])]);
    let mut frames = Frames::new();
    install(&frames, &files);
    for _ in 0..10 {
        frames.frame(vec![], |ui| {
            let color = egui::Color32::WHITE;
            let galley = ui.painter().layout_no_wrap("\u{639}".to_owned(), FontId::proportional(14.0), color);
            let text = egui::epaint::TextShape::new(ui.cursor().min, galley, color);
            let clipped = egui::epaint::ClippedShape::new(ui.clip_rect(), egui::Shape::Text(text));
            ui.painter().add(egui::Shape::PaintChunk(Arc::from([clipped])));
        });
    }
    assert_eq!(registered(&frames), [(arabic, 0)]);
    assert!(draws(&frames, '\u{639}'));
    assert_eq!(files.checks(), 1, "later retained frames reuse the registered face");
}

/// Kefa, macOS's Ethiopic face: `Supplemental/KefaIII.ttf` on current releases, `Kefa.ttc` on older ones.
const KEFA_III: &str = "/System/Library/Fonts/Supplemental/KefaIII.ttf";

#[trial]
fn the_installed_kefa_iii_is_an_ethiopic_candidate() {
    let kefa = std::path::Path::new(KEFA_III);
    if !kefa.is_file() {
        eprintln!("skipped: {KEFA_III} is not installed");
        return;
    }
    let files = SystemCandidates.files("Ethi", None);
    assert!(files.iter().any(|path| path.file_name() == kefa.file_name()), "KefaIII.ttf is installed but not an Ethiopic candidate: {files:?}");
}

#[trial]
fn ethiopic_text_draws_with_the_installed_fonts() {
    if !std::path::Path::new(KEFA_III).is_file() {
        eprintln!("skipped: {KEFA_III} is not installed");
        return;
    }
    let mut frames = Frames::new();
    UiFonts::new(&I18nScripts)
        .app_face("ui", egui_face("Ubuntu-Light"), &[FontRef::proportional()])
        .system_fonts(SystemFonts::Off)
        .on_demand(Arc::new(SystemCandidates) as Arc<dyn FontCandidates>)
        .install(&frames.ctx);
    show(&mut frames, "ሰላም");
    assert!(draws(&frames, 'ሰ'), "no installed Ethiopic candidate was loaded: {:?}", registered(&frames));
}
