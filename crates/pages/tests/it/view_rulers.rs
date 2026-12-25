//! The page view rulers: what they count from (the page under the pointer, the current page, a spread's spine), their
//! numbers in the shown unit, the units menu, and pages that cannot be measured.

use craft_pages::ui::fixtures::demo_placed;
use craft_pages::ui::{PageViewRulers, PlacedPage, ruler_origin};
use craft_text::ui::DocUnit;
use craft_ui::canvas::CanvasWords;
use craft_ui::contract::{Role, Show as _};
use craft_ui::runtime::env::UnitKind;
use craft_ui::testing::{Fixture, trial};
use egui::{Pos2, Rect, pos2, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The view inside the strips the geometry trials use.
const CONTENT: Rect = Rect { min: Pos2 { x: 20.0, y: 20.0 }, max: Pos2 { x: 1400.0, y: 3000.0 } };
/// The units the menu offers.
const UNITS: [UnitKind; 3] = [UnitKind::Millimetres, UnitKind::Inches, UnitKind::Points];

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-3
}

/// Two US Letter pages side by side at `scale` with a 12 point gap, the left one's top-left at (100, 50).
fn spread(scale: f32) -> Vec<PlacedPage> {
    let size = vec2(612.0 * scale, 792.0 * scale);
    let left = Rect::from_min_size(pos2(100.0, 50.0), size);
    let right = Rect::from_min_size(pos2(left.right() + 12.0, 50.0), size);
    vec![PlacedPage::new(0, left, f64::from(scale), (0.0, size.y)), PlacedPage::new(1, right, f64::from(scale), (0.0, size.y))]
}

/// The pointer's page wins, then the current page, then the page at the middle of the view; each counts from its own
/// top-left corner.
#[trial]
fn the_rulers_count_from_the_pointed_then_the_current_then_the_middle_page() {
    let pages = demo_placed(3, pos2(100.0, 40.0));
    let second = pages[1].rect;
    let on_second = ruler_origin(&pages, CONTENT, Some(second.center()), Some(0), false).expect("an origin");
    assert_eq!(on_second.page, 1, "the page under the pointer");
    assert!(close(on_second.x_points(second.left()).unwrap_or(f64::NAN), 0.0));
    assert!(close(on_second.y_points(second.top()), 0.0));
    assert!(close(on_second.y_points(second.bottom()), 792.0), "the left ruler reaches the page's height at its bottom");

    let off_pages = ruler_origin(&pages, CONTENT, Some(pos2(50.0, 50.0)), Some(2), false).expect("an origin");
    assert_eq!(off_pages.page, 2, "off the pages, the current page");

    let middle = ruler_origin(&pages, CONTENT, None, None, false).expect("an origin");
    let centred = pages.iter().find(|page| page.rect.contains(CONTENT.center())).map(|page| page.page);
    assert_eq!(Some(middle.page), centred, "with no pointer and no current page, the page at the middle of the view");

    // A pointer outside the view (on a strip) is not on a page.
    let on_strip = ruler_origin(&pages, CONTENT, Some(pos2(second.center().x, 5.0)), Some(0), false).expect("an origin");
    assert_eq!(on_strip.page, 0);
}

/// A turned page's rect is already turned: the rulers measure its displayed width and height.
#[trial]
fn a_turned_page_is_measured_as_it_shows() {
    let rect = Rect::from_min_size(pos2(80.0, 60.0), vec2(792.0, 612.0));
    let pages = [PlacedPage::new(0, rect, 1.0, (0.0, 612.0))];
    let origin = ruler_origin(&pages, CONTENT, Some(rect.center()), None, false).expect("an origin");
    assert!(close(origin.x_points(rect.right()).unwrap_or(f64::NAN), 792.0));
    assert!(close(origin.y_points(rect.bottom()), 612.0));
}

/// With spreads, a page beside another counts out from their spine and the gap has no length; without, the page counts
/// from its own left edge across the whole ruler.
#[trial]
fn a_spread_counts_out_from_its_spine_and_its_gap_has_no_length() {
    let pages = spread(0.5);
    let (left, right) = (pages[0].rect, pages[1].rect);
    for pointed in [left.center(), right.center()] {
        let origin = ruler_origin(&pages, CONTENT, Some(pointed), None, true).expect("an origin");
        assert_eq!(origin.horizontal.len(), 2, "one stretch per page");
        assert!(close(origin.x_points(right.left()).unwrap_or(f64::NAN), 0.0), "the right page starts at zero");
        assert!(close(origin.x_points(left.right()).unwrap_or(f64::NAN), 0.0), "the left page ends at zero");
        assert!(close(origin.x_points(left.left()).unwrap_or(f64::NAN), -612.0), "the left page counts leftward in page points");
        assert!(close(origin.x_points(right.right()).unwrap_or(f64::NAN), 612.0));
        assert_eq!(origin.x_points((left.right() + right.left()) / 2.0), None, "the gap is not on paper");
    }
    let single = ruler_origin(&pages, CONTENT, Some(right.center()), None, false).expect("an origin");
    assert_eq!(single.horizontal.len(), 1);
    assert!(close(single.x_points(right.left()).unwrap_or(f64::NAN), 0.0));
    assert!(single.x_points(left.left()).unwrap_or(0.0) < -612.0, "without spreads the gap counts as screen distance");
}

/// With Hide White Space the full rectangles of stacked pages overlap in their hidden margins: the pointer is on the
/// page whose shown part it is over, and the page still counts from its full rectangle's top-left corner.
#[trial]
fn the_pointer_picks_the_page_by_its_shown_part() {
    let size = vec2(612.0, 792.0);
    let first = Rect::from_min_size(pos2(100.0, 50.0), size);
    let second = Rect::from_min_size(pos2(100.0, first.top() + 661.0), size);
    // The first page shows its top 726 points and the second page its part from 66 points down: they meet at 777.
    let pages = [PlacedPage::new(0, first, 1.0, (0.0, 726.0)), PlacedPage::new(1, second, 1.0, (66.0, 792.0))];
    let at = pos2(300.0, 800.0);
    assert!(first.contains(at) && second.contains(at), "the full rectangles overlap at the pointer");
    let origin = ruler_origin(&pages, CONTENT, Some(at), Some(0), false).expect("an origin");
    assert_eq!(origin.page, 1, "the pointer is over the second page's shown part");
    assert!(close(origin.y_points(at.y), f64::from(at.y - second.top())), "counted from the page's full top edge");
    let hidden = ruler_origin(&pages, CONTENT, Some(pos2(300.0, 740.0)), None, false).expect("an origin");
    assert_eq!(hidden.page, 0, "the first page's shown part reaches 776");
}

/// A spread keeps its spine while its other page is scrolled out of view: the list holds only the pages in view, so the
/// view hands each page its partner. A page with none counts from its own left edge.
#[trial]
fn a_spread_keeps_its_spine_while_its_partner_is_out_of_view() {
    let both = spread(0.5);
    let (left, right) = (both[0].rect, both[1].rect);
    let alone = [both[0].clone().beside(both[1].clone())];
    let origin = ruler_origin(&alone, CONTENT, Some(left.center()), None, true).expect("an origin");
    assert_eq!(origin.page, 0);
    assert_eq!(origin.horizontal.len(), 2, "one stretch per page of the spread");
    assert!(close(origin.x_points(left.right()).unwrap_or(f64::NAN), 0.0), "the left page counts from its right edge");
    assert!(close(origin.x_points(left.left()).unwrap_or(f64::NAN), -612.0), "and leftward from it");
    assert!(close(origin.x_points(right.left()).unwrap_or(f64::NAN), 0.0), "the partner's stretch is still there");

    let isolated = ruler_origin(&both[..1], CONTENT, Some(left.center()), None, true).expect("an origin");
    assert_eq!(isolated.horizontal.len(), 1, "a page with no partner counts from its own left edge");
    assert!(close(isolated.x_points(left.left()).unwrap_or(f64::NAN), 0.0));
}

/// Pages with no size, no scale or no finite place give no origin, and the rulers paint no number for them.
#[trial]
fn pages_that_cannot_be_measured_give_no_origin_and_no_numbers() {
    let bad = vec![
        PlacedPage::new(0, Rect::from_min_size(pos2(100.0, 50.0), vec2(0.0, 0.0)), 1.0, (0.0, 0.0)),
        PlacedPage::new(1, Rect::from_min_size(pos2(100.0, 50.0), vec2(612.0, 792.0)), 0.0, (0.0, 792.0)),
        PlacedPage::new(2, Rect::from_min_size(pos2(100.0, 50.0), vec2(612.0, 792.0)), f64::NAN, (0.0, 792.0)),
        PlacedPage::new(3, Rect::from_min_size(pos2(f32::NAN, 50.0), vec2(612.0, 792.0)), 1.0, (0.0, 792.0)),
    ];
    assert_eq!(ruler_origin(&bad, CONTENT, Some(pos2(200.0, 200.0)), Some(1), true), None);
    let shown = bad.clone();
    let mut fixture = Fixture::new(move |ui| {
        let full = craft_ui::testing::stage(ui);
        let out = PageViewRulers::new("Rulers", &shown).unit(DocUnit::new(UnitKind::Millimetres, 96.0)).show_at(ui, full);
        assert!(out.origin.is_none());
    });
    fixture.room(vec2(900.0, 600.0));
    fixture.settle();
    assert!(!fixture.texts().iter().any(|text| text.text.trim().parse::<f64>().is_ok()), "no number is painted");
}

/// The rulers number the page in the shown unit, a zero at the page's top-left corner on both strips.
#[trial]
fn the_rulers_number_the_page_from_its_corner() {
    let at = Rc::new(Cell::new(Rect::NOTHING));
    let shown_at = Rc::clone(&at);
    let mut fixture = Fixture::new(move |ui| {
        let full = craft_ui::testing::stage(ui);
        let pages = demo_placed(1, pos2(full.min.x + 64.0, full.min.y + 48.0));
        shown_at.set(pages[0].rect);
        let _ = PageViewRulers::new("Rulers", &pages).unit(DocUnit::new(UnitKind::Inches, 96.0)).show_at(ui, full);
    });
    fixture.room(vec2(900.0, 900.0));
    fixture.settle();
    let page = at.get();
    let zeros: Vec<Rect> = fixture.texts().iter().filter(|text| text.text.trim() == "0").map(|text| text.rect).collect();
    assert!(
        zeros.iter().any(|zero| zero.min.y < page.top() && (zero.left() - page.left()).abs() < 12.0),
        "a 0 on the top strip at the page's left edge: {zeros:?}"
    );
    assert!(
        zeros.iter().any(|zero| zero.max.x < page.left() && (zero.top() - page.top()).abs() < 12.0),
        "a 0 on the left strip at the page's top edge: {zeros:?}"
    );
    assert!(fixture.texts().iter().any(|text| text.text.trim() == "1"), "the inch after zero is numbered");
    assert!(fixture.texts().iter().any(|text| text.text.trim() == "in"), "the corner names the unit");
}

/// A secondary click on a strip opens the units menu, the shown unit checked; a pick is reported. Without units, or
/// when only painting, the corner is no button and no menu opens.
#[trial]
fn the_units_menu_opens_from_the_strips_and_reports_the_pick() {
    let picked = Rc::new(RefCell::new(None));
    let seen = Rc::clone(&picked);
    let room = Rc::new(Cell::new(Rect::NOTHING));
    let shown_room = Rc::clone(&room);
    let mut fixture = Fixture::new(move |ui| {
        let full = craft_ui::testing::stage(ui);
        shown_room.set(full);
        let pages = demo_placed(2, pos2(full.min.x + 64.0, full.min.y + 48.0));
        let out = PageViewRulers::new("Rulers", &pages).unit(DocUnit::new(UnitKind::Inches, 96.0)).units(&UNITS).show_at(ui, full);
        if let Some(unit) = out.unit_picked {
            *seen.borrow_mut() = Some(unit);
        }
    });
    fixture.room(vec2(900.0, 700.0)).settle();
    let corner = fixture.by_label(CanvasWords::default().ruler_menu.as_str()).expect("the corner is named");
    assert!(fixture.by_role(Role::BUTTON).iter().any(|button| button.node == corner.node), "the corner opens the menu");
    let at = pos2(room.get().center().x, room.get().min.y + 4.0);
    fixture.frame(vec![craft_ui::testing::pointer::moved(at)]);
    fixture.frame(vec![craft_ui::testing::pointer::secondary(at, true)]);
    fixture.frame(vec![craft_ui::testing::pointer::secondary(at, false)]);
    fixture.settle();
    for name in ["Millimetres", "Inches", "Points"] {
        assert!(fixture.by_label(name).is_some(), "the menu lists {name}");
    }
    let row = fixture.by_label("Millimetres").expect("the Millimetres row");
    fixture.click(&row).settle();
    assert_eq!(*picked.borrow(), Some(UnitKind::Millimetres));

    let mut quiet = Fixture::new(move |ui| {
        let full = craft_ui::testing::stage(ui);
        let pages = demo_placed(1, pos2(full.min.x + 64.0, full.min.y + 48.0));
        let _ = PageViewRulers::new("Rulers", &pages).units(&UNITS).interactive(false).show_at(ui, full);
    });
    quiet.room(vec2(900.0, 700.0)).settle();
    let corner = quiet.by_label(CanvasWords::default().ruler_menu.as_str()).expect("the corner is named");
    assert!(!quiet.by_role(Role::BUTTON).iter().any(|button| button.node == corner.node), "a painted-only corner is no button");
}

#[trial]
fn a_narrow_spine_gap_does_not_hide_labels_elsewhere_in_the_spread() {
    let mut pages = spread(0.5);
    pages[1].rect = pages[1].rect.translate(vec2(-11.0, 0.0));
    let seam = pages[0].rect.right();
    let mut fixture = Fixture::new(move |ui| {
        let full = craft_ui::testing::stage(ui);
        let _ = PageViewRulers::new("Rulers", &pages).spreads(true).unit(DocUnit::new(UnitKind::Inches, 96.0)).show_at(ui, full);
    });
    fixture.room(vec2(900.0, 500.0));
    fixture.settle();
    let mut labels: Vec<Rect> = fixture
        .texts()
        .iter()
        .filter(|text| text.rect.bottom() < 50.0 && text.text.chars().any(|ch| ch.is_ascii_digit()))
        .map(|text| text.rect)
        .collect();
    assert!(labels.iter().any(|label| label.right() < seam - 20.0), "the left page keeps its labels");
    assert!(labels.iter().any(|label| label.left() > seam + 20.0), "the right page keeps its labels");
    labels.sort_by(|a, b| a.left().total_cmp(&b.left()));
    assert!(labels.windows(2).all(|pair| pair[0].right() <= pair[1].left()), "neighboring labels must not overlap");
}
