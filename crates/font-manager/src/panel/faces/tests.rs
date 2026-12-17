//! A face whose file is too large to draw whole is drawn from a cut of the file for its sample.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use craft_ui::fonts::{FaceBytes, FaceState, FontRef};
use craft_ui::primitives::FacesCx;
use craft_ui::testing::trial;
use skrifa::MetadataProvider as _;

use super::{Owner, UNCUT_FILE_MAX, WHOLE_FILE_MAX, Way, bytes_within, chosen_within, shown_within};
use crate::craft_font_catalog::{Limits, Os};
use crate::picker::rank::sample_choice;
use crate::{Catalog, FontEnv, Source};

/// A Thai and Latin face, read in place.
const SARABUN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../font-subset/tests/data/sarabun/Sarabun-Regular.ttf");

/// Document faces loaded on the caller's thread as they are first asked for, by key.
#[derive(Default)]
struct Loads(RefCell<HashMap<String, Option<FaceBytes>>>);

impl FacesCx for Loads {
    fn document_face<L>(&self, key: &str, job: impl FnOnce() -> L) -> FaceState
    where
        L: FnOnce() -> Option<FaceBytes> + Send + 'static,
    {
        match self.0.borrow_mut().entry(key.to_owned()).or_insert_with(|| job()()) {
            Some(_) => FaceState::Ready(FontRef::named(key)),
            None => FaceState::Unavailable,
        }
    }

    fn document_face_bytes(&self, key: &str) -> Option<FaceBytes> {
        self.0.borrow().get(key).cloned().flatten()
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
        let shown = shown_within(&registry, &catalog, Owner::Installed, face, text, whole_file_max);
        assert!(matches!(shown, FaceState::Ready(_)), "{text:?} is drawn");
        present(bytes_within(&registry, Owner::Installed, face, text, whole_file_max), "the drawn face's bytes")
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

#[trial]
fn where_there_are_no_cuts_a_file_too_large_to_draw_whole_with_cuts_is_still_drawn_whole() {
    let between = (WHOLE_FILE_MAX + UNCUT_FILE_MAX) / 2;
    assert_eq!(Way::of(Some(between), true, WHOLE_FILE_MAX), Way::Cut, "cut where cuts are made");
    assert_eq!(Way::of(Some(between), false, WHOLE_FILE_MAX), Way::Whole, "drawn whole where they are not");
    assert_eq!(Way::of(Some(UNCUT_FILE_MAX + 1), false, WHOLE_FILE_MAX), Way::Unavailable, "a larger file is not drawn there");
}
