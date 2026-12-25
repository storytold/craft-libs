//! The picker's emoji section (storytold/photocraft#17350): with nothing typed and no filter on, the installed emoji
//! families have a section of their own after the recents and before the other families, each set apart by a gap; a
//! search or a filter lists them like any other family.
//!
//! This file sits beside the list code the issue names, and runs in the `it` binary (`tests/it/main.rs` includes it):
//! its faces are built in memory with the crate's dev-dependencies.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft_font_manager::Catalog;
use craft_font_manager::picker::{FontFilters, FontPicker, FontPickerSettings, FontPreviewSize};
use craft_ui::contract::{Bind, Show as _};
use craft_ui::testing::{Fixture, Room, trial};
use egui::{Key, Modifiers};

use crate::picker::{catalog_of, classified_face, open};

/// The families of the trials: two emoji families between two others in the alphabet, so a section is told apart from
/// the alphabetical order.
const ARIMO: &str = "Arimo";
const NOTO: &str = "Noto Color Emoji";
const SEGOE: &str = "Segoe UI Emoji";
const ZULU: &str = "Zulu";

fn catalog() -> Arc<Catalog> {
    let faces: Vec<Vec<u8>> = [ARIMO, NOTO, SEGOE, ZULU].iter().map(|family| classified_face(family, "Regular", 400, [0; 10])).collect();
    catalog_of(&faces.iter().map(Vec::as_slice).collect::<Vec<_>>())
}

/// A picker over [`catalog`] on Arimo, with Zulu recent and starred, rows without samples, the emoji section `on` and,
/// when given, the bound `filters`. Returns the fixture and the family the field holds.
fn rig(on: bool, mut filters: Option<FontFilters>) -> (Fixture, Rc<RefCell<String>>) {
    let catalog = catalog();
    let mut settings = FontPickerSettings::default();
    settings.recent = vec![ZULU.to_owned()];
    settings.favorites = [ARIMO, NOTO, SEGOE, ZULU].iter().map(|family| (*family).to_owned()).collect();
    settings.preview = FontPreviewSize::None;
    let family = Rc::new(RefCell::new(ARIMO.to_owned()));
    let bound = Rc::clone(&family);
    let mut fx = Fixture::new(move |ui| {
        let mut family = bound.borrow_mut();
        let mut picker = FontPicker::new("Font family", Bind::bound(&mut *family), &catalog).settings(Bind::bound(&mut settings)).emoji_section(on);
        if let Some(filters) = filters.as_mut() {
            picker = picker.filters(Bind::bound(filters));
        }
        picker.show(ui);
    });
    fx.in_room(Room::Window);
    fx.settle();
    (fx, family)
}

/// The tops of the list rows that paint `family`, top first: the painted runs of that text below the preview banner and
/// inside their clip. A recent family paints twice: in the recents and among all families.
fn painted_tops(fx: &Fixture, family: &str) -> Vec<f32> {
    let tree = fx.tree();
    let banner = tree
        .keys()
        .into_iter()
        .find(|key| tree.name_of(*key).is_some_and(|name| name.starts_with("Font preview: ")))
        .and_then(|key| tree.bounds_of(key))
        .expect("the preview banner over the rows");
    let mut tops: Vec<f32> = fx
        .texts()
        .iter()
        .filter(|text| text.text == family && text.rect.center().y > banner.bottom() && text.clip.contains(text.rect.center()))
        .map(|text| text.rect.top())
        .collect();
    tops.sort_by(f32::total_cmp);
    tops
}

/// The top of the one row that paints `family`.
fn painted_top(fx: &Fixture, family: &str) -> f32 {
    let tops = painted_tops(fx, family);
    assert_eq!(tops.len(), 1, "{family} is listed once: {tops:?}");
    tops[0]
}

/// The top of the list row named `family`, to assistive technology; the list shows the family once.
fn row_top(fx: &Fixture, family: &str) -> f32 {
    fx.by_label(family).unwrap_or_else(|| panic!("a row names {family}")).rect.top()
}

#[trial]
fn the_emoji_families_have_their_own_section_after_the_recents_and_before_all_families() {
    let (mut fx, _) = rig(true, None);
    open(&mut fx);
    let zulu = painted_tops(&fx, ZULU);
    assert_eq!(zulu.len(), 2, "Zulu is listed in the recents and among all families: {zulu:?}");
    let (recent, all) = (zulu[0], zulu[1]);
    let (noto, segoe, arimo) = (painted_top(&fx, NOTO), painted_top(&fx, SEGOE), painted_top(&fx, ARIMO));
    assert!(recent < noto && noto < segoe, "the emoji section follows the recents, in the families' order");
    assert!(segoe < arimo && arimo < all, "all families follow the emoji section, Arimo before Zulu");
    // Two rows of one section are one row's pitch apart; a gap between sections adds to it.
    let pitch = segoe - noto;
    assert!(noto - recent > pitch + 0.5, "a gap sets the emoji section apart from the recents");
    assert!(arimo - segoe > pitch + 0.5, "a gap sets the emoji section apart from all families");
}

#[trial]
fn a_search_or_a_filter_lists_the_emoji_families_like_any_other() {
    // "i" is inside a word of Arimo and of both emoji families, so all three match alike and list in the alphabet.
    let (mut fx, _) = rig(true, None);
    open(&mut fx);
    fx.type_text("i");
    fx.settle();
    let (arimo, noto, segoe) = (row_top(&fx, ARIMO), row_top(&fx, NOTO), row_top(&fx, SEGOE));
    assert!(arimo < noto && noto < segoe, "a search lists the emoji families in their place among the matches");
    assert!(fx.by_label(ZULU).is_none(), "Zulu does not match the search");

    let mut favorites = FontFilters::default();
    favorites.favorites = true;
    let (mut fx, _) = rig(true, Some(favorites));
    open(&mut fx);
    let (arimo, noto, segoe, zulu) = (row_top(&fx, ARIMO), row_top(&fx, NOTO), row_top(&fx, SEGOE), row_top(&fx, ZULU));
    assert!(arimo < noto && noto < segoe && segoe < zulu, "a filter lists every family in the alphabet, without recents or emoji section");

    let (mut fx, _) = rig(false, None);
    open(&mut fx);
    let (arimo, noto) = (painted_top(&fx, ARIMO), painted_top(&fx, NOTO));
    assert!(arimo < noto, "without the option the emoji families keep their place among all families");
}

#[trial]
fn with_the_emoji_section_the_closed_fields_arrows_keep_the_families_order() {
    let (mut fx, family) = rig(true, None);
    fx.key(Key::Tab, Modifiers::NONE);
    fx.key(Key::ArrowDown, Modifiers::NONE);
    fx.settle();
    assert_eq!(*family.borrow(), NOTO, "the arrow steps from Arimo to the family after it in the alphabet");
}
