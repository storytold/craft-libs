//! A face whose file is too large to draw whole is drawn from a cut of the file for its sample.

use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use craft_ui::fonts::{FaceBytes, FaceState, FontRef};
use craft_ui::primitives::FacesCx;
use craft_ui::testing::trial;
use skrifa::MetadataProvider as _;

use super::{Ask, Owner, UNCUT_FILE_MAX, WHOLE_FILE_MAX, WHOLE_LOADS_MAX, Way, WholeLoads, chosen_within, found, key, shown_within};
use crate::craft_font_catalog::{Limits, Os};
use crate::picker::rank::sample_choice;
use crate::{Catalog, FontEnv, Source};

/// A Thai and Latin face, read in place.
const SARABUN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../font-subset/tests/data/sarabun/Sarabun-Regular.ttf");

/// A face's load, as `document_face`'s job makes it.
type Load = Box<dyn FnOnce() -> Option<FaceBytes>>;

/// Document faces loaded on the caller's thread, by key: as they are first asked for, or, when `deferred`, once
/// [`Loads::land`] runs the loads asked for since.
#[derive(Default)]
struct Loads {
    faces: RefCell<HashMap<String, Option<FaceBytes>>>,
    deferred: bool,
    fail_then_rescan: RefCell<Option<Arc<Catalog>>>,
    /// A catalog that completes a scan when a failed face is cleared for a retry, before the retry's job is made.
    rescan_on_retry: RefCell<Option<Arc<Catalog>>>,
    pending: RefCell<HashMap<String, Load>>,
    kept: RefCell<HashMap<TypeId, Box<dyn Any>>>,
}

impl Loads {
    fn deferred() -> Self {
        Loads { deferred: true, ..Loads::default() }
    }

    /// Runs the loads asked for since the last call.
    fn land(&self) {
        let pending: Vec<_> = self.pending.borrow_mut().drain().collect();
        for (key, load) in pending {
            self.faces.borrow_mut().insert(key, load());
        }
    }
}

impl FacesCx for Loads {
    fn document_face<L>(&self, key: &str, job: impl FnOnce() -> L) -> FaceState
    where
        L: FnOnce() -> Option<FaceBytes> + Send + 'static,
    {
        if let Some(catalog) = self.fail_then_rescan.borrow_mut().take() {
            // The worker failed and a scan finished before this pass returned Loading.
            drop(job());
            self.faces.borrow_mut().insert(key.to_owned(), None);
            catalog.rescan();
            return FaceState::Loading;
        }
        if !self.faces.borrow().contains_key(key) {
            if !self.deferred {
                let face = job()();
                self.faces.borrow_mut().insert(key.to_owned(), face);
            } else if !self.pending.borrow().contains_key(key) {
                let load: Load = Box::new(job());
                self.pending.borrow_mut().insert(key.to_owned(), load);
            }
        }
        match self.faces.borrow().get(key) {
            Some(Some(_)) => FaceState::Ready(FontRef::named(key)),
            Some(None) => FaceState::Unavailable,
            None => FaceState::Loading,
        }
    }

    fn retry_failed_document_face(&self, key: &str) {
        let mut faces = self.faces.borrow_mut();
        if matches!(faces.get(key), Some(None)) {
            faces.remove(key);
        }
        if let Some(catalog) = self.rescan_on_retry.borrow_mut().take() {
            catalog.rescan();
        }
    }

    fn document_face_bytes(&self, key: &str) -> Option<FaceBytes> {
        self.faces.borrow().get(key).cloned().flatten()
    }

    fn faces_state<S: Default + Send + 'static, R>(&self, f: impl FnOnce(&mut S) -> R) -> R {
        let mut kept = self.kept.borrow_mut();
        let state = kept.entry(TypeId::of::<S>()).or_insert_with(|| Box::new(S::default()));
        match state.downcast_mut::<S>() {
            Some(state) => f(state),
            None => f(&mut S::default()),
        }
    }
}

/// `value`, after asserting it is there: the crate denies `expect`, and the test stops at the failed assertion.
fn present<T>(value: Option<T>, what: &str) -> Option<T> {
    assert!(value.is_some(), "{what}");
    value
}

/// Whether `face` maps every character of `text`.
fn maps(face: &FaceBytes, text: &str) -> bool {
    let font = skrifa::FontRef::from_index(&face.bytes, face.index).ok();
    present(font, "an sfnt").is_some_and(|font| text.chars().all(|c| font.charmap().map(c).is_some()))
}

/// The strips a sample fades out in cover its rect once, on whole pixels, each fainter than the one before it by the
/// same small step.
#[trial]
fn a_fading_sample_is_painted_in_whole_pixel_strips() {
    for pixels in [1.0, 1.25, 1.5, 2.0] {
        for rtl in [false, true] {
            let rect = egui::Rect::from_min_max(egui::pos2(10.3, 4.0), egui::pos2(211.7, 40.0));
            let mut strips = super::faded_strips(rect, rtl, pixels);
            assert_eq!(strips.first().map(|(_, share)| *share), Some(1.0));
            let whole = |x: f32| (x * pixels - (x * pixels).round()).abs() < 0.01;
            let steps: Vec<f32> = strips.windows(2).map(|pair| pair[0].1 - pair[1].1).collect();
            assert!(steps.iter().all(|step| *step > 0.0 && (step - steps[0]).abs() < 0.001), "{pixels} {rtl}: {steps:?}");
            if rtl {
                strips.reverse();
            }
            assert!(strips.iter().all(|(strip, _)| whole(strip.left()) && whole(strip.right())), "{pixels} {rtl}: {strips:?}");
            assert!(strips.windows(2).all(|pair| (pair[0].0.right() - pair[1].0.left()).abs() < 0.01), "{pixels} {rtl}: {strips:?}");
        }
    }
}

#[trial]
fn a_face_of_a_file_too_large_to_draw_whole_draws_each_sample_from_its_own_cut() {
    assert!(each_sample_is_drawn_from_its_own_cut().is_some());
}

fn each_sample_is_drawn_from_its_own_cut() -> Option<()> {
    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    let faces = catalog.add_file(Path::new(SARABUN), Source::Bundled, &Limits::default()).ok();
    let faces = present(faces, "the test face")?;
    let face = present(faces.first(), "a face")?;
    let file = present(face.file_bytes, "the file's size")?;
    let registry = Loads::default();
    let drawn = |text: &str, whole_file_max: u64| {
        let found = present(found(&registry, &catalog, Owner::Installed, face, text, whole_file_max, Ask::Draw), "a drawn face")?;
        assert!(matches!(found.shown, FaceState::Ready(_)), "{text:?} is drawn");
        present(registry.document_face_bytes(&found.key), "the drawn face's bytes")
    };
    let (thai, latin) = ("สวัสดีครับ", "Hamburg");
    let (thai_cut, latin_cut) = (drawn(thai, file - 1)?, drawn(latin, file - 1)?);
    assert!(maps(&thai_cut, thai) && maps(&latin_cut, latin), "each cut draws its sample");
    assert!(!maps(&thai_cut, latin), "another text gets a cut of its own");
    assert!(thai_cut.bytes.len() as u64 * 4 < file && latin_cut.bytes.len() as u64 * 4 < file, "the registry holds far less than the file");
    assert_eq!(drawn(thai, file)?.bytes.len() as u64, file, "a file at the limit is drawn whole");
    Some(())
}

#[trial]
fn a_face_too_large_to_draw_whole_that_lacks_the_sample_shows_what_the_whole_face_would() {
    assert!(lacking_the_sample_shows_what_the_whole_face_would().is_some());
}

fn lacking_the_sample_shows_what_the_whole_face_would() -> Option<()> {
    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    let faces = catalog.add_file(Path::new(SARABUN), Source::Bundled, &Limits::default()).ok();
    let faces = present(faces, "the test face")?;
    let face = present(faces.first(), "a face")?;
    let file = present(face.file_bytes, "the file's size")?;
    let registry = Loads::default();
    let (sample, shown) = ("漢字", face.family.as_str());
    let chosen = |whole_file_max: u64| {
        chosen_within(&registry, &catalog, Owner::Installed, face, (sample, shown), sample_choice(sample, shown), whole_file_max)
    };
    let whole = present(chosen(file), "the whole face's choice")?;
    assert_eq!(whole, shown, "the whole face, lacking the sample, shows its name");
    assert_eq!(chosen(file - 1).as_deref(), Some(shown), "a cut face shows what the whole face would");
    Some(())
}

/// The painter has no Mac Roman support, so no letter is chosen from a face whose only character table is Mac Roman.
#[trial]
fn a_sample_is_not_chosen_from_letters_the_painter_cannot_map() {
    assert!(a_mac_roman_face_has_no_sample().is_some());
}

fn a_mac_roman_face_has_no_sample() -> Option<()> {
    let mut bytes = present(std::fs::read(SARABUN).ok(), "the test face")?;
    let glyph = present(skrifa::FontRef::new(&bytes).ok()?.charmap().map('H'), "the glyph of H")?;
    let choose = sample_choice("H", "H");
    assert_eq!(choose(&FaceBytes::new(bytes.clone().into(), 0)), "H");
    // A format 6 Mac Roman table that maps only `H`, at the end of the file, in place of the face's own `cmap`.
    let cmap = [0u16, 1, 1, 0, 0, 12, 6, 12, 0, u16::from(b'H'), 1, glyph.to_u32() as u16].map(u16::to_be_bytes).concat();
    let offset = (bytes.len() as u32).to_be_bytes();
    let record = present(bytes.windows(4).position(|tag| tag == b"cmap"), "the cmap record")?;
    bytes.get_mut(record + 8..record + 12)?.copy_from_slice(&offset);
    bytes.get_mut(record + 12..record + 16)?.copy_from_slice(&(cmap.len() as u32).to_be_bytes());
    bytes.extend(cmap);
    let mac_only = skrifa::FontRef::new(&bytes).ok()?;
    assert_eq!(craft_font_cmap::CharacterMap::new(&mac_only).map('H'), Some(glyph), "the font does map H");
    assert_eq!(choose(&FaceBytes::new(bytes.into(), 0)), "");
    Some(())
}

/// Sarabun with only the characters `characters` in its character table.
/// Maps missing characters to the space glyph and U+200B to the glyph for H.
fn sarabun_with(characters: &str) -> Option<FaceBytes> {
    let mut bytes = std::fs::read(SARABUN).ok()?;
    let map = skrifa::FontRef::new(&bytes).ok()?.charmap();
    let mut mapped = Vec::new();
    for c in characters.chars() {
        let glyph = if c == '\u{200B}' { map.map('H') } else { map.map(c).or_else(|| map.map(' ')) }?;
        mapped.push((u32::from(c), glyph.to_u32()));
    }
    mapped.sort_unstable();
    // A format 12 table at the end of the file, in place of the face's own `cmap`.
    let count = mapped.len() as u32;
    let mut cmap = [0u16, 1, 3, 10, 0, 12, 12, 0].map(u16::to_be_bytes).concat();
    cmap.extend([16 + 12 * count, 0, count].map(u32::to_be_bytes).concat());
    for (c, glyph) in mapped {
        cmap.extend([c, c, glyph].map(u32::to_be_bytes).concat());
    }
    let offset = (bytes.len() as u32).to_be_bytes();
    let record = bytes.windows(4).position(|tag| tag == b"cmap")?;
    bytes.get_mut(record + 8..record + 12)?.copy_from_slice(&offset);
    bytes.get_mut(record + 12..record + 16)?.copy_from_slice(&(cmap.len() as u32).to_be_bytes());
    bytes.extend(cmap);
    Some(FaceBytes::new(bytes.into(), 0))
}

/// Combining marks and hidden characters need no glyph of their own in a sample.
#[trial]
fn a_sample_with_marks_or_hidden_characters_is_drawn_in_a_face_that_has_its_letters() {
    for (characters, sample, drawn) in [
        ("Hcafeé ", "cafe\u{301}", true),
        ("Hcafé ", "cafe\u{301}", false),
        ("Hcafe ", "cafe\u{301}", false),
        ("Hcafe ", "ca\u{2060}fe\u{200B}", true),
        ("Hcafe", "ca\u{200B}fe", true),
        ("Hcafe ", "ca\u{180F}fe", false),
        // Nothing to see.
        ("Hcafe ", "\u{200D}", false),
        ("Hcafe ", " \u{FE0F}", false),
        ("H🦀", "🦀", false),
        ("H", "  \t ", true),
    ] {
        let face = present(sarabun_with(characters), "the test face with a few characters");
        let chosen = face.map(|face| sample_choice(sample, "H")(&face));
        assert_eq!(chosen.as_deref(), Some(if drawn { sample } else { "H" }), "{sample:?} in a face with {characters:?}");
    }

    #[cfg(not(target_arch = "wasm32"))]
    for (characters, selection, covers) in [
        ("eé", "e\u{301}", true),
        ("e", "e\u{301}", false),
        ("e ", "e\u{180B}", true),
        ("e ", "e\u{180F}", false),
        // The painter draws U+180F and hides U+034F, which needs no glyph and no space.
        ("e\u{180F}", "\u{180F}\u{34F}", true),
    ] {
        let coverage = sarabun_with(characters).map(|face| crate::panel::subsets::Subsets::check_selection_coverage(face.bytes, selection));
        assert_eq!(coverage, Some(covers), "{selection:?} in a face with {characters:?}");
    }
}

#[trial]
fn the_first_mapped_glyphs_skip_hidden_characters() {
    let face = present(sarabun_with("H\u{200B}"), "the test face with a hidden character mapped to H");
    assert_eq!(face.map(|face| sample_choice("🦀", "🦀")(&face)).as_deref(), Some("H"));
}

#[cfg(not(target_arch = "wasm32"))]
#[trial]
fn preview_requests_include_composed_letters_when_they_fit() {
    assert!(crate::panel::subsets::Subsets::check_preview_request_keys().is_some());
}

/// A cut holds the letters that its text composes, which the whole face may draw without a glyph for the mark.
#[trial]
fn a_cut_of_a_letter_and_its_mark_holds_the_composed_letter() {
    assert!(a_cut_holds_the_composed_letter().is_some());
}

fn a_cut_holds_the_composed_letter() -> Option<()> {
    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    let faces = present(catalog.add_file(Path::new(SARABUN), Source::Bundled, &Limits::default()).ok(), "the test face")?;
    let face = present(faces.first(), "a face")?;
    let cut = present(face.file_bytes, "the file's size")? - 1;
    let registry = Loads::default();
    let found = present(found(&registry, &catalog, Owner::Installed, face, "cafe\u{301}", cut, Ask::Draw), "a drawn face")?;
    let bytes = present(registry.document_face_bytes(&found.key), "the cut's bytes")?;
    assert!(maps(&bytes, "cafe\u{301}é") && !maps(&bytes, "è"));
    Some(())
}

#[trial]
fn where_there_are_no_cuts_a_file_too_large_to_draw_whole_with_cuts_is_still_drawn_whole() {
    let between = (WHOLE_FILE_MAX + UNCUT_FILE_MAX) / 2;
    assert_eq!(Way::of(Some(between), true, WHOLE_FILE_MAX), Way::Cut, "cut where cuts are made");
    assert_eq!(Way::of(Some(between), false, WHOLE_FILE_MAX), Way::Whole, "drawn whole where they are not");
    assert_eq!(Way::of(Some(UNCUT_FILE_MAX + 1), false, WHOLE_FILE_MAX), Way::Unavailable, "a larger file is not drawn there");
}

#[trial]
fn a_face_too_large_to_draw_whole_keeps_drawing_from_its_last_cut_while_a_new_sample_loads() {
    assert!(the_last_cut_stands_in().is_some());
}

fn the_last_cut_stands_in() -> Option<()> {
    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    let faces = catalog.add_file(Path::new(SARABUN), Source::Bundled, &Limits::default()).ok();
    let faces = present(faces, "the test face")?;
    let face = present(faces.first(), "a face")?;
    let cut = present(face.file_bytes, "the file's size")? - 1;
    let registry = Loads::deferred();
    let shown = |text: &str| {
        let (shown, drawn) = shown_within(&registry, &catalog, Owner::Installed, face, text, cut);
        let font = match shown {
            FaceState::Ready(font) => Some(font),
            _ => None,
        };
        (font, drawn.into_owned())
    };
    let (first, typed, erased) = ("Hamburg", "Hamburg สวัสดี", "Ham");
    assert!(shown(first).0.is_none(), "with no cut ready yet, the sample waits");
    registry.land();
    let (first_font, drawn) = shown(first);
    assert!(first_font.is_some() && drawn == first, "the first cut draws its sample");
    let (font, drawn) = shown(typed);
    assert!(font == first_font && drawn == first, "while the cut for a new character loads, the last cut draws the text it drew");
    registry.land();
    let (typed_font, drawn) = shown(typed);
    assert!(typed_font.is_some() && typed_font != first_font && drawn == typed, "the new cut draws the new sample once it lands");
    let (font, drawn) = shown(erased);
    assert!(font == typed_font && drawn == erased, "a sample within the last cut's characters is drawn from it at once");
    assert!(registry.pending.borrow().is_empty(), "and asks for no cut of its own");
    Some(())
}

#[trial]
fn a_queued_whole_preview_checks_the_replacement_at_the_limit_and_one_byte_over() {
    assert!(a_queued_preview_checks_the_bytes_it_loads().is_some());
}

fn a_queued_preview_checks_the_bytes_it_loads() -> Option<()> {
    let dir = present(tempfile::tempdir().ok(), "a private folder for the test face")?;
    let path = dir.path().join("Sarabun-Regular.ttf");
    present(std::fs::copy(SARABUN, &path).ok(), "the test face")?;
    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    let faces = present(catalog.add_file(&path, Source::Bundled, &Limits::default()).ok(), "the copied face")?;
    let face = present(faces.first(), "a face")?;
    // Queue both requests under the original catalog key, then replace the file before each load.
    let at_limit = Loads::deferred();
    let over = Loads::deferred();
    let ask = |registry: &Loads| found(registry, &catalog, Owner::Installed, face, "Hamburg", UNCUT_FILE_MAX, Ask::Draw);
    let queued = present(ask(&at_limit), "the queued preview")?;
    assert!(matches!(queued.shown, FaceState::Loading));
    assert_eq!(present(ask(&over), "the second request")?.key, queued.key);
    for (registry, size) in [(&at_limit, UNCUT_FILE_MAX), (&over, UNCUT_FILE_MAX + 1)] {
        let replacement = std::fs::copy(SARABUN, &path).and_then(|_| std::fs::OpenOptions::new().write(true).open(&path)?.set_len(size));
        present(replacement.ok(), "the replacement face")?;
        registry.land();
    }
    assert_eq!(at_limit.document_face_bytes(&queued.key).map(|b| b.bytes.len() as u64), Some(UNCUT_FILE_MAX));
    assert!(matches!(ask(&over)?.shown, FaceState::Unavailable));
    assert!(over.document_face_bytes(&queued.key).is_none());
    // Restore the original and rescan, retaining the exact same indexed face and revision.
    present(std::fs::copy(SARABUN, &path).ok(), "the restored face")?;
    catalog.rescan();
    let retry = present(ask(&over), "a retry after the rescan")?;
    assert_eq!(retry.key, queued.key);
    assert!(matches!(retry.shown, FaceState::Loading));
    over.land();
    assert!(matches!(ask(&over)?.shown, FaceState::Ready(_)));
    assert!(over.document_face_bytes(&retry.key).is_some());
    Some(())
}

#[trial]
fn a_ready_whole_preview_keeps_its_key_across_unchanged_scans() {
    assert!(a_ready_preview_survives_a_rescan().is_some());
}

fn a_ready_preview_survives_a_rescan() -> Option<()> {
    let dir = present(tempfile::tempdir().ok(), "a private folder for the test face")?;
    let path = dir.path().join("Sarabun-Regular.ttf");
    present(std::fs::copy(SARABUN, &path).ok(), "the test face")?;
    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    let faces = present(catalog.add_file(&path, Source::Bundled, &Limits::default()).ok(), "the copied face")?;
    let face = present(faces.first(), "a face")?;
    let registry = Loads::deferred();
    let ask = || found(&registry, &catalog, Owner::Installed, face, "Hamburg", UNCUT_FILE_MAX, Ask::Draw);
    let first = present(ask(), "the preview")?;
    registry.land();
    assert!(matches!(ask()?.shown, FaceState::Ready(_)));
    for _ in 0..2 {
        catalog.rescan();
        let again = present(ask(), "the preview after a rescan")?;
        assert_eq!(again.key, first.key, "an unchanged scan keeps the ready key");
        assert!(matches!(again.shown, FaceState::Ready(_)), "and the sample stays drawn");
    }
    assert!(registry.pending.borrow().is_empty(), "with no load asked for again");
    Some(())
}

#[trial]
fn a_scan_during_a_failed_whole_request_allows_a_retry_on_the_next_pass() {
    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    let faces = catalog.add_file(Path::new(SARABUN), Source::Bundled, &Limits::default()).unwrap_or_default();
    assert!(!faces.is_empty(), "missing test face");
    let Some(face) = faces.first() else { return };
    let registry = Loads { fail_then_rescan: RefCell::new(Some(Arc::clone(&catalog))), ..Loads::default() };
    let ask = || found(&registry, &catalog, Owner::Installed, face, "Hamburg", UNCUT_FILE_MAX, Ask::Draw).map(|f| f.shown);
    assert!(matches!(ask(), Some(FaceState::Loading)));
    assert!(matches!(ask(), Some(FaceState::Ready(_))));
}

#[trial]
fn abandoned_whole_previews_keep_a_bounded_number_of_retry_markers() {
    assert!(abandoned_previews_are_bounded().is_some());
}

fn abandoned_previews_are_bounded() -> Option<()> {
    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    let faces = catalog.add_file(Path::new(SARABUN), Source::Bundled, &Limits::default()).ok();
    let face = present(present(faces, "the test face")?.first().cloned(), "a face")?;
    let registry = Loads::deferred();
    let ask = |face: &crate::FaceInfo| found(&registry, &catalog, Owner::Installed, face, "Hamburg", UNCUT_FILE_MAX, Ask::Draw);
    let markers = || registry.faces_state(|loads: &mut WholeLoads| loads.asked.len());
    let marked = |face: &crate::FaceInfo| registry.faces_state(|loads: &mut WholeLoads| loads.asked.contains_key(&key(Owner::Installed, face)));
    // Distinct faces of files that are gone are asked for once while loading, then never again.
    let dir = present(tempfile::tempdir().ok(), "a private folder for abandoned previews")?;
    let gone = dir.path().join("gone");
    let abandoned: Vec<_> = (0..WHOLE_LOADS_MAX + 44)
        .map(|n| {
            let mut missing = face.clone();
            missing.path = Some(gone.join(format!("{n}.ttf")));
            missing
        })
        .collect();
    for face in &abandoned {
        assert!(matches!(ask(face)?.shown, FaceState::Loading));
    }
    assert_eq!(markers(), WHOLE_LOADS_MAX, "abandoned previews keep at most the bound of markers");
    let (first, last) = (present(abandoned.first(), "the first")?, present(abandoned.last(), "the last")?);
    assert!(!marked(first) && marked(last), "the ones asked for longest ago go first");
    // A ready preview drops its marker and keeps its key across a scan.
    let ready = present(ask(&face), "the preview")?;
    registry.land();
    assert!(matches!(ask(&face)?.shown, FaceState::Ready(_)) && !marked(&face));
    // The kept marker of a failed load (its file is gone) retries once a later scan completes; a dropped one
    // retries only after a scan newer than any dropped marker's.
    assert!(matches!(ask(last)?.shown, FaceState::Unavailable), "the same scan does not retry");
    let second = present(abandoned.get(1), "the second")?;
    assert!(!marked(second) && matches!(ask(second)?.shown, FaceState::Unavailable), "a dropped marker does not retry under its scan");
    check_restored_preview(&registry, &catalog, &gone, first, last)?;
    assert!(!marked(first), "a ready preview keeps no marker");
    let again = present(ask(&face), "the preview after a rescan")?;
    assert!(again.key == ready.key && matches!(again.shown, FaceState::Ready(_)), "the ready key is kept");
    assert!(markers() <= WHOLE_LOADS_MAX);
    Some(())
}

fn check_restored_preview(registry: &Loads, catalog: &Arc<Catalog>, gone: &Path, first: &crate::FaceInfo, last: &crate::FaceInfo) -> Option<()> {
    let ask = |face: &crate::FaceInfo| found(registry, catalog, Owner::Installed, face, "Hamburg", UNCUT_FILE_MAX, Ask::Draw);
    // A dropped marker's file is restored: the first visit after one rescan retries it under the same key.
    let restored = present(first.path.clone(), "the first face's path")?;
    present(std::fs::create_dir_all(gone).ok(), "the restored folder")?;
    present(std::fs::copy(SARABUN, &restored).ok(), "the restored face")?;
    catalog.rescan();
    assert!(matches!(ask(last)?.shown, FaceState::Loading), "a later scan retries under the same key");
    let retried = present(ask(first), "the restored preview")?;
    assert!(matches!(retried.shown, FaceState::Loading), "the first visit after the rescan retries");
    registry.land();
    let shown = present(ask(first), "the restored preview, landed")?;
    assert!(shown.key == retried.key && matches!(shown.shown, FaceState::Ready(_)), "and shows under the same key");
    Some(())
}

#[trial]
fn a_new_job_after_cancellation_waits_for_its_own_rescan() {
    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    let faces = catalog.add_file(Path::new(SARABUN), Source::Bundled, &Limits::default()).unwrap_or_default();
    let Some(mut face) = present(faces.first().cloned(), "a face") else { return };
    let Some(dir) = present(tempfile::tempdir().ok(), "a private folder") else { return };
    face.path = Some(dir.path().join("missing.ttf"));
    let registry = Loads::deferred();
    let ask = || found(&registry, &catalog, Owner::Installed, &face, "Hamburg", UNCUT_FILE_MAX, Ask::Draw).map(|f| f.shown);
    assert!(matches!(ask(), Some(FaceState::Loading)));
    registry.pending.borrow_mut().clear();
    catalog.rescan();
    assert!(matches!(ask(), Some(FaceState::Loading)));
    registry.land();
    assert!(matches!(ask(), Some(FaceState::Unavailable)), "the old scan cannot retry the new job");
    assert!(registry.pending.borrow().is_empty());
    catalog.rescan();
    assert!(matches!(ask(), Some(FaceState::Loading)));
}

#[trial]
fn a_scan_before_a_retried_job_is_made_cannot_retry_that_job_again() {
    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    let faces = catalog.add_file(Path::new(SARABUN), Source::Bundled, &Limits::default()).unwrap_or_default();
    let Some(mut face) = present(faces.first().cloned(), "a face") else { return };
    let Some(dir) = present(tempfile::tempdir().ok(), "a private folder") else { return };
    face.path = Some(dir.path().join("missing.ttf"));
    let registry = Loads::deferred();
    let ask = || found(&registry, &catalog, Owner::Installed, &face, "Hamburg", UNCUT_FILE_MAX, Ask::Draw).map(|f| f.shown);
    assert!(matches!(ask(), Some(FaceState::Loading)));
    registry.land();
    catalog.rescan();
    // The rescan qualifies the failure for a retry; another scan completes after the first ask of that pass and
    // before the retry's job is made.
    *registry.rescan_on_retry.borrow_mut() = Some(Arc::clone(&catalog));
    assert!(matches!(ask(), Some(FaceState::Loading)), "a completed scan retries the failed load");
    assert!(registry.rescan_on_retry.borrow().is_none(), "a scan completed before the retry's job");
    registry.land();
    assert!(matches!(ask(), Some(FaceState::Unavailable)), "a scan before the retry's job cannot retry it again");
    assert!(registry.pending.borrow().is_empty());
    catalog.rescan();
    assert!(matches!(ask(), Some(FaceState::Loading)), "a later scan can");
}

#[trial]
fn byte_backed_faces_with_the_same_name_get_distinct_keys() {
    let catalog = Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false);
    let Some(bytes) = present(std::fs::read(SARABUN).ok(), "the test font is readable") else { return };
    let first = catalog.add_bytes(bytes.clone(), Source::Bundled, &Limits::default()).ok().and_then(|f| f.into_iter().next());
    let second = catalog.add_bytes(bytes, Source::Bundled, &Limits::default()).ok().and_then(|f| f.into_iter().next());
    let (Some(first), Some(second)) = (present(first, "the first byte-backed face"), present(second, "the second byte-backed face")) else { return };
    assert_eq!(first.postscript_name, second.postscript_name);
    assert_eq!(first.index, second.index);
    assert_eq!(first.variations, second.variations);
    assert!(first.bytes_revision().is_some());
    assert!(second.bytes_revision().is_some());
    assert_ne!(first.bytes_revision(), second.bytes_revision());
    assert_ne!(key(Owner::Installed, &first), key(Owner::Installed, &second));

    let path = Path::new(SARABUN);
    let file_face = catalog.add_file(path, Source::Bundled, &Limits::default()).ok().and_then(|f| f.into_iter().next());
    let Some(file_face) = present(file_face, "the file-backed face") else { return };
    assert_eq!(file_face.bytes_revision(), None);
    let expected = format!("face:Installed:{}@{:x}#{}", path.display(), file_face.file_revision().unwrap_or_default(), file_face.index);
    assert_eq!(key(Owner::Installed, &file_face), expected);
}
