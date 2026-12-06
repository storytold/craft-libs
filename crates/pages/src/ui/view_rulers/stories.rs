//! Stories of the page view rulers: over a page of a multi-page view in inches, over a spread counted out from its
//! spine in millimetres, and in the centred face.

use super::{CORNER, PageViewRulers};
use crate::ui::fixtures::demo_placed;
use crate::ui::view::PlacedPage;
use craft_text::ui::DocUnit;
use craft_ui::contract::Show as _;
use craft_ui::primitives::RulerFace;
use craft_ui::runtime::env::UnitKind;
use craft_ui::testing::{Drive, Fixture, StoryData, StoryOutput, pointer, story};
use egui::{Rect, Ui, pos2, vec2};

/// The page's distance from the stage's top-left corner, past the strips, points.
const PAGE_AT: (f32, f32) = (64.0, 48.0);
/// The width of the gap between the pages of the spread story, points.
const SPINE_GAP: f32 = 12.0;
/// The scale of the spread story's pages, screen points per page point.
const SPREAD_SCALE: f32 = 0.5;
/// The units the menu offers.
const UNITS: [UnitKind; 4] = [UnitKind::Millimetres, UnitKind::Centimetres, UnitKind::Inches, UnitKind::Points];

/// Opens the units menu with a secondary click on the corner.
fn open_units_menu(fixture: &mut Fixture) {
    let Some(id) = fixture.root_id() else { return };
    let Some(corner) = fixture.part(id, CORNER) else { return };
    let at = corner.center();
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]);
    fixture.idle(2);
}

/// The rulers over three demo pages in `unit`, page 2 current, in `face` when set.
fn pages(ui: &mut Ui, unit: UnitKind, face: Option<RulerFace>) -> StoryOutput {
    let full = craft_ui::testing::stage(ui);
    let placed = demo_placed(3, pos2(full.min.x + PAGE_AT.0, full.min.y + PAGE_AT.1));
    let mut rulers = PageViewRulers::new("Rulers", &placed).unit(DocUnit::new(unit, 96.0)).current(1).units(&UNITS);
    if let Some(face) = face {
        rulers = rulers.face(face);
    }
    rulers.show_at(ui, full).into()
}

#[story(PageViewRulers<'static>, covers = [Default], drive = Drive::Never)]
fn over_pages_in_inches(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    pages(ui, UnitKind::Inches, None)
}

/// Two US Letter pages side by side at half size: the top ruler counts out from the spine, the gap has no ticks.
#[story(PageViewRulers<'static>, covers = [], drive = Drive::Never)]
fn spread_from_the_spine(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let full = craft_ui::testing::stage(ui);
    let size = vec2(612.0 * SPREAD_SCALE, 792.0 * SPREAD_SCALE);
    let left = Rect::from_min_size(pos2(full.min.x + PAGE_AT.0, full.min.y + PAGE_AT.1), size);
    let right = Rect::from_min_size(pos2(left.right() + SPINE_GAP, left.top()), size);
    let placed =
        [PlacedPage::new(0, left, f64::from(SPREAD_SCALE), (0.0, size.y)), PlacedPage::new(1, right, f64::from(SPREAD_SCALE), (0.0, size.y))];
    PageViewRulers::new("Rulers", &placed)
        .unit(DocUnit::new(UnitKind::Millimetres, 96.0))
        .current(1)
        .spreads(true)
        .units(&UNITS)
        .show_at(ui, full)
        .into()
}

/// The centred face (the productivity set's): a bar inset in each strip with the numbers on it.
#[story(PageViewRulers<'static>, covers = [], drive = Drive::Never)]
fn centred_face(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    pages(ui, UnitKind::Centimetres, Some(RulerFace::Centred))
}

/// The units menu open from the corner, the shown unit checked.
#[story(PageViewRulers<'static>, covers = [Open], drive = Drive::Custom(open_units_menu))]
fn units_menu(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    pages(ui, UnitKind::Millimetres, None)
}
