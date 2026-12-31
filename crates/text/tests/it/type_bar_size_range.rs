//! The type bar's size field (PhotoCraft #12053): the bar's range is 0.01 to 1296 pt, and a value typed outside it
//! goes to the nearest limit and comes back as `TypeBarOutput::size_out_of_range` in the pass it committed, for the
//! host to word as an alert. The field writes the fractions its range carries, so what it paints stays inside the
//! range, and the report names its ends at the same decimals in the unit the field shows. In-range sizes set with no
//! report, and the Character panel's size field keeps its own 0.1 pt minimum and its own display untouched.
//!
//! Typed values stay integers: the field's number reader follows the env's regional separators, and this file does
//! not pin that behaviour (it belongs to the number field's own tests).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::EditEvent;
use craft_behavior::codec::{Codec, NumberCodec};
use craft_text::ui::DocUnit;
use craft_text::ui::character::{CharacterChange, CharacterControls, CharacterValues, ParagraphValues};
use craft_text::ui::type_bar::{TypeBar, TypeBarChange};
use craft_ui::runtime::env::{Env, PointSize, UnitKind};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::RangeAlert;
use egui::{Key, Modifiers, vec2};

fn families() -> Vec<String> {
    vec!["Inter".into()]
}

/// Show the type bar in `unit` over `size`, collecting its edits and its size range reports. The bar is a wide strip,
/// so the room keeps it out of the overflow menu.
fn bar(size: f32, unit: DocUnit, edits: &Rc<RefCell<Vec<EditEvent<TypeBarChange>>>>, reports: &Rc<RefCell<Vec<RangeAlert>>>) -> Fixture {
    let character = CharacterValues { size: Some(size), ..Default::default() };
    let paragraph = ParagraphValues::default();
    let (families, styles) = (families(), families());
    let (edits, reports) = (edits.clone(), reports.clone());
    let mut fixture = Fixture::new(move |ui| {
        let out = TypeBar::new(&character, &paragraph, &families, &styles).unit(unit).show(ui);
        reports.borrow_mut().extend(out.size_out_of_range);
        edits.borrow_mut().extend(out.edits);
    });
    fixture.room(vec2(1200.0, 200.0));
    fixture
}

/// Show the Character panel over `size`, collecting its edits.
fn panel(size: f32, edits: &Rc<RefCell<Vec<EditEvent<CharacterChange>>>>) -> Fixture {
    let character = CharacterValues { size: Some(size), ..Default::default() };
    let (families, styles) = (families(), families());
    let edits = edits.clone();
    Fixture::new(move |ui| {
        let out = CharacterControls::new("Character", &character, &families, &styles).show(ui);
        edits.borrow_mut().extend(out.edits);
    })
}

/// The sizes the bar's edits carry, in order.
fn bar_sizes(edits: &RefCell<Vec<EditEvent<TypeBarChange>>>) -> Vec<f32> {
    edits
        .borrow()
        .iter()
        .filter_map(|edit| match edit.value() {
            Some(TypeBarChange::Character(CharacterChange::Size(size))) => Some(*size),
            _ => None,
        })
        .collect()
}

/// The sizes the panel's edits carry, in order.
fn panel_sizes(edits: &RefCell<Vec<EditEvent<CharacterChange>>>) -> Vec<f32> {
    edits
        .borrow()
        .iter()
        .filter_map(|edit| match edit.value() {
            Some(CharacterChange::Size(size)) => Some(*size),
            _ => None,
        })
        .collect()
}

/// `n` written as the field writes a points number: the env's decimal mark with ASCII digits, at `decimals`, all of
/// them when `fixed`, else without trailing zeros.
fn written(ui: &egui::Ui, n: f64, decimals: usize, fixed: bool) -> String {
    let codec = NumberCodec::new(Env::of(ui).units().reader(Some(UnitKind::Points)), decimals);
    let codec = if fixed { codec.fixed() } else { codec };
    codec.format(&Some(n))
}

/// Select all in the field and type `text`, committing with Enter.
fn type_into(fixture: &mut Fixture, field: &str, text: &str) {
    let field = fixture.by_label(field).unwrap_or_else(|| panic!("the {field} field is shown"));
    fixture.click(&field).idle(2);
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.type_text(text);
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.idle(4);
}

#[trial]
fn a_size_typed_over_the_bar_max_becomes_it_and_is_reported() {
    let (edits, reports) = (Rc::new(RefCell::new(vec![])), Rc::new(RefCell::new(vec![])));
    let mut fixture = bar(20.0, DocUnit::points(), &edits, &reports);
    fixture.idle(10);
    type_into(&mut fixture, "Set font size", "2000");
    let sizes = bar_sizes(&edits);
    assert!(!sizes.is_empty() && sizes.iter().all(|s| *s == 1296.0), "the nearest limit is kept: {sizes:?}");
    let reports = reports.borrow();
    assert_eq!(reports.len(), 1, "one report, in the pass it committed");
    assert_eq!((reports[0].typed, reports[0].kept), (2000.0, 1296.0), "the report carries the typed and the kept value");
    assert_eq!(*reports[0].range.start(), 0.01, "the bar's minimum");
    assert_eq!(*reports[0].range.end(), 1296.0, "the bar's maximum");
    assert_eq!(reports[0].decimals, 2..=2, "both ends are named at two decimals, as the measured message writes them");
}

#[trial]
fn a_size_typed_under_the_bar_min_becomes_001_pt_and_is_reported() {
    for typed in ["0", "-5"] {
        let (edits, reports) = (Rc::new(RefCell::new(vec![])), Rc::new(RefCell::new(vec![])));
        let mut fixture = bar(20.0, DocUnit::points(), &edits, &reports);
        fixture.idle(10);
        type_into(&mut fixture, "Set font size", typed);
        let sizes = bar_sizes(&edits);
        assert!(!sizes.is_empty() && sizes.iter().all(|s| *s == 0.01), "{typed}: the bar's 0.01 pt minimum is kept: {sizes:?}");
        let reports = reports.borrow();
        assert_eq!(reports.len(), 1, "{typed}: one report");
        assert_eq!(reports[0].kept, 0.01, "{typed}: the report names the kept value");
    }
}

#[trial]
fn an_in_range_size_sets_without_a_report() {
    for typed in ["64", "1296"] {
        let (edits, reports) = (Rc::new(RefCell::new(vec![])), Rc::new(RefCell::new(vec![])));
        let mut fixture = bar(20.0, DocUnit::points(), &edits, &reports);
        fixture.idle(10);
        type_into(&mut fixture, "Set font size", typed);
        let sizes = bar_sizes(&edits);
        let kept: f32 = typed.parse().unwrap();
        assert!(!sizes.is_empty() && sizes.iter().all(|s| *s == kept), "{typed}: set as typed: {sizes:?}");
        assert!(reports.borrow().is_empty(), "{typed}: no report, no alert");
    }
}

/// photocraft#28398: a size typed with more decimals than the bar shows sets the two it shows, and it is rounded before
/// its range is checked, so 0.006 is the 0.01 pt minimum with no report. In another unit the typed size stays whole.
/// `d` stands for the env's decimal mark.
#[trial]
fn a_typed_size_is_rounded_to_two_decimals_before_its_range_is_checked() {
    let inches = DocUnit::new(UnitKind::Inches, 72.0);
    let cases = [
        (DocUnit::points(), "12d345", 12.35, 0),
        (DocUnit::points(), "0d006", 0.01, 0),
        (DocUnit::points(), "1296d004", 1296.0, 0),
        (DocUnit::points(), "0d004", 0.01, 1),
        (DocUnit::points(), "1296d006", 1296.0, 1),
        (inches, "0d1234", 0.1234 * 72.0, 0),
    ];
    for (unit, typed, kept, reported) in cases {
        let (edits, reports) = (Rc::new(RefCell::new(vec![])), Rc::new(RefCell::new(vec![])));
        let mark = Rc::new(Cell::new('.'));
        let seen = mark.clone();
        Fixture::new(move |ui| seen.set(Env::of(ui).units().reader(None).decimal_separator())).idle(1);
        let mut fixture = bar(20.0, unit, &edits, &reports);
        fixture.idle(10);
        type_into(&mut fixture, "Set font size", &typed.replace('d', &mark.get().to_string()));
        let sizes = bar_sizes(&edits);
        assert!(!sizes.is_empty() && sizes.iter().all(|size| (f64::from(*size) - kept).abs() < 1e-5), "{typed}: the size becomes {kept}: {sizes:?}");
        assert_eq!(reports.borrow().len(), reported, "{typed}: range reports");
    }
}

#[trial]
fn the_character_panel_size_field_keeps_its_own_minimum() {
    let edits = Rc::new(RefCell::new(vec![]));
    let mut fixture = panel(14.0, &edits);
    fixture.idle(10);
    type_into(&mut fixture, "Font size", "0");
    let sizes = panel_sizes(&edits);
    assert!(!sizes.is_empty() && sizes.iter().all(|s| *s == 0.1), "the panel keeps its own 0.1 pt minimum, clamped as it is today: {sizes:?}");
}

/// The bar's size field after a size below its minimum was typed and clamped, over a host that takes the bar's
/// edits as they come: the field paints the 0.01 it kept, written as the env's own formatter writes it at two
/// decimals, and not the 0 the unit's own one decimal rounds it to. The expected text comes from that formatter,
/// so the trial pins the digits and their count, not this machine's decimal mark.
#[trial]
fn the_size_field_paints_the_kept_minimum_and_not_zero() {
    let (reports, expected, size) = (Rc::new(RefCell::new(vec![])), Rc::new(RefCell::new(String::new())), Rc::new(Cell::new(20.0f32)));
    let (families, styles) = (families(), families());
    let (shown_reports, shown_expected, shown_size) = (reports.clone(), expected.clone(), size.clone());
    let mut fixture = Fixture::new(move |ui| {
        let character = CharacterValues { size: Some(shown_size.get()), ..Default::default() };
        let paragraph = ParagraphValues::default();
        let out = TypeBar::new(&character, &paragraph, &families, &styles).show(ui);
        shown_reports.borrow_mut().extend(out.size_out_of_range);
        for edit in out.edits {
            if let Some(TypeBarChange::Character(CharacterChange::Size(size))) = edit.value() {
                shown_size.set(*size);
            }
        }
        *shown_expected.borrow_mut() = written(ui, 0.01, 2, true);
    });
    fixture.room(vec2(1200.0, 200.0));
    fixture.idle(10);
    type_into(&mut fixture, "Set font size", "0");
    assert_eq!(reports.borrow().len(), 1, "the clamp was reported, so the field holds the kept value");
    assert_eq!(size.get(), 0.01, "the host took the kept value");
    let expected = expected.borrow().clone();
    let painted: Vec<String> = fixture.texts().iter().map(|text| text.text.clone()).collect();
    assert!(
        painted.iter().any(|text| text.contains(&*expected)),
        "the field paints {expected}, the two-decimal writing of the 0.01 pt it kept: {painted:?}"
    );
}

/// The same clamp in another unit: the report carries the bar's range in that unit and names its ends at the
/// decimals that unit writes them at, and says they are not whole. The trial pins that data, which is what the
/// host's message is built from; it does not build the sentence here.
#[trial]
fn a_clamped_size_is_reported_in_the_unit_the_field_shows() {
    let (edits, reports) = (Rc::new(RefCell::new(vec![])), Rc::new(RefCell::new(vec![])));
    let mut fixture = bar(20.0, DocUnit::new(UnitKind::Inches, 72.0), &edits, &reports);
    fixture.idle(10);
    type_into(&mut fixture, "Set font size", "0");
    let sizes = bar_sizes(&edits);
    assert!(
        !sizes.is_empty() && sizes.iter().all(|s| (f64::from(*s) - 0.01).abs() < 1e-6),
        "the bar keeps its 0.01 pt minimum in inches too: {sizes:?}"
    );
    let reports = reports.borrow();
    assert_eq!(reports.len(), 1, "one report");
    let report = &reports[0];
    assert_eq!(report.unit_kind, Some(UnitKind::Inches), "the report names the unit the field shows");
    let (start, end, kept) = (*report.range.start(), *report.range.end(), report.kept);
    assert!((start - 0.01 / 72.0).abs() < 1e-9 && (end - 18.0).abs() < 1e-9, "the ends are the bar's range, in inches: {start} to {end}");
    assert!((kept - start).abs() < 1e-12, "the kept value is that minimum: {kept}");
    let places = *report.decimals.end();
    assert_eq!(report.decimals, places..=places, "both ends are named at one count of decimals");
    assert!(places >= 3, "at least the unit's own decimals: {places}");
    let shown_min = (start * 10f64.powi(places as i32)).round() / 10f64.powi(places as i32);
    assert!(shown_min > 0.0, "the minimum does not write as 0 at {places} decimals: {start}");
    assert!(shown_min >= start * (1.0 - 1e-9), "the written minimum ({shown_min}) is not below the range it names ({start})");
    assert!(!report.whole, "the ends are fractions, so a message built on this data does not say whole numbers");
}

/// The two decimals the bar's range needs are the most the size field writes, not a fixed count: a whole size paints
/// as the env's formatter writes it without decimals ("12"), never with trailing zeros ("12.00").
#[trial]
fn a_whole_size_paints_without_trailing_zeros() {
    let (whole, padded) = (Rc::new(RefCell::new(String::new())), Rc::new(RefCell::new(String::new())));
    let (families, styles) = (families(), families());
    let (shown_whole, shown_padded) = (whole.clone(), padded.clone());
    let mut fixture = Fixture::new(move |ui| {
        let character = CharacterValues { size: Some(12.0), ..Default::default() };
        let paragraph = ParagraphValues::default();
        let _ = TypeBar::new(&character, &paragraph, &families, &styles).show(ui);
        *shown_whole.borrow_mut() = written(ui, 12.0, 2, false);
        *shown_padded.borrow_mut() = written(ui, 12.0, 2, true);
    });
    fixture.room(vec2(1200.0, 200.0));
    fixture.idle(10);
    let (whole, padded) = (whole.borrow().clone(), padded.borrow().clone());
    assert_ne!(whole, padded, "the two writings differ");
    let painted: Vec<String> = fixture.texts().iter().map(|text| text.text.clone()).collect();
    assert!(painted.iter().any(|text| text.contains(&*whole)), "the field paints the size {whole}: {painted:?}");
    assert!(!painted.iter().any(|text| text.contains(&*padded)), "no trailing zeros ({padded}): {painted:?}");
}

/// The bar in pixels at 600 ppi, where its 0.01 pt minimum is 0.08333... px: the size field paints the sizes it shows
/// at two decimals, as it does at 300 ppi, and not at the ten decimals that would write the minimum inside its range.
/// Only the clamp report names its ends at a count that keeps both inside the range.
#[trial]
fn the_size_field_in_pixels_at_600_ppi_paints_two_decimals() {
    let unit = DocUnit::new(UnitKind::Pixels, 600.0);
    for (size, text) in [(10.0, "83.33"), (11.0, "91.67"), (14.0, "116.67")] {
        let (edits, reports) = (Rc::new(RefCell::new(vec![])), Rc::new(RefCell::new(vec![])));
        let mut fixture = bar(size, unit, &edits, &reports);
        fixture.idle(10);
        let painted: Vec<String> = fixture.texts().iter().map(|text| text.text.clone()).collect();
        assert!(painted.iter().any(|painted| painted == text), "{size} pt paints as {text} px, at two decimals: {painted:?}");
    }
}

/// The same bar's clamp report, in pixels at 600 ppi: both ends are named at one count of decimals that writes each
/// inside the range, which is more than the two the field paints.
#[trial]
fn a_clamped_size_in_pixels_at_600_ppi_is_reported_inside_its_range() {
    let (edits, reports) = (Rc::new(RefCell::new(vec![])), Rc::new(RefCell::new(vec![])));
    let mut fixture = bar(10.0, DocUnit::new(UnitKind::Pixels, 600.0), &edits, &reports);
    fixture.idle(10);
    type_into(&mut fixture, "Set font size", "0");
    let reports = reports.borrow();
    assert_eq!(reports.len(), 1, "one report");
    let report = &reports[0];
    let places = *report.decimals.end();
    assert_eq!(report.decimals, places..=places, "both ends are named at one count of decimals");
    let start = *report.range.start();
    let scale = 10f64.powi(places as i32);
    assert!((start * scale).round() / scale >= start * (1.0 - 1e-9), "the minimum {start} written at {places} decimals is not below the range");
    assert!(!report.whole, "an end is a fraction");
}

/// storytold/photocraft#16814: a drag on the bar's size field selects its text and leaves the size; a drag on its
/// tT glyph scrubs. The Character panel's size field still scrubs from its body.
#[trial]
fn only_the_glyph_scrubs_the_bar_s_size() {
    let (edits, reports) = (Rc::new(RefCell::new(vec![])), Rc::new(RefCell::new(vec![])));
    let mut fixture = bar(20.0, DocUnit::points(), &edits, &reports);
    fixture.idle(10);
    let field = fixture.by_label("Set font size").expect("the bar's size field");
    fixture.drag_at(field.center(), vec2(30.0, 0.0)).idle(4);
    fixture.key(Key::Escape, Modifiers::NONE).idle(4);
    assert!(bar_sizes(&edits).is_empty(), "a drag on the field sets no size: {:?}", bar_sizes(&edits));
    let glyph = fixture.texts().iter().find(|text| text.text == "tT").expect("the size glyph").rect;
    fixture.drag_at(glyph.center(), vec2(30.0, 0.0)).idle(4);
    assert!(bar_sizes(&edits).iter().any(|size| *size > 20.0), "a drag on the glyph scrubs: {:?}", bar_sizes(&edits));

    let panel_edits = Rc::new(RefCell::new(vec![]));
    let mut fixture = panel(20.0, &panel_edits);
    fixture.idle(10);
    let field = fixture.by_label("Font size").expect("the panel's size field");
    fixture.drag_at(field.center(), vec2(30.0, 0.0)).idle(4);
    assert!(panel_sizes(&panel_edits).iter().any(|size| *size > 20.0), "the panel's field scrubs: {:?}", panel_sizes(&panel_edits));
}

/// photocraft#19767: the bar's size reads the region's decimal mark only. A size typed with the other mark keeps the
/// number in front of it and is reported as an invalid entry over the bar's range, never as a thousands mark; the
/// region's own mark is a decimal with no report. `d` is the env's decimal mark and `o` the other of dot and comma.
#[trial]
fn a_size_with_the_other_decimal_mark_keeps_its_leading_number_and_reports_an_invalid_entry() {
    for (typed, kept, invalid) in [("12d5", 12.5, false), ("12o5", 12.0, true), ("1o000", 1.0, true)] {
        let (edits, reports) = (Rc::new(RefCell::new(vec![])), Rc::new(RefCell::new(vec![])));
        let invalids = Rc::new(RefCell::new(Vec::<RangeAlert>::new()));
        let decimal = Rc::new(Cell::new('.'));
        let character = CharacterValues { size: Some(50.0), ..Default::default() };
        let paragraph = ParagraphValues::default();
        let (families, styles) = (families(), families());
        let (seen, ranges, wrong, mark) = (edits.clone(), reports.clone(), invalids.clone(), decimal.clone());
        let mut fixture = Fixture::new(move |ui| {
            mark.set(Env::of(ui).units().reader(None).decimal_separator());
            let out = TypeBar::new(&character, &paragraph, &families, &styles).unit(DocUnit::points()).show(ui);
            ranges.borrow_mut().extend(out.size_out_of_range);
            wrong.borrow_mut().extend(out.size_invalid_entry);
            seen.borrow_mut().extend(out.edits);
        });
        fixture.room(vec2(1200.0, 200.0));
        fixture.idle(10);
        let other = if decimal.get() == '.' { ',' } else { '.' };
        let typed = typed.replace('d', &decimal.get().to_string()).replace('o', &other.to_string());
        type_into(&mut fixture, "Set font size", &typed);
        let sizes = bar_sizes(&edits);
        assert!(!sizes.is_empty() && sizes.iter().all(|s| *s == kept), "{typed}: the size becomes {kept}: {sizes:?}");
        let invalids = invalids.borrow();
        assert_eq!(invalids.len(), usize::from(invalid), "{typed}: an invalid entry is reported once, or never");
        if let Some(report) = invalids.first() {
            assert_eq!((*report.range.start(), *report.range.end()), (0.01, 1296.0), "{typed}: the report names the bar's range");
            assert_eq!(report.decimals, 2..=2, "{typed}: at the bar's two decimals");
        }
        assert!(reports.borrow().is_empty(), "{typed}: no range report");
    }
}

/// What the bar's size field reads for a stored `size` in `unit` at `point_size`, as a number.
fn shown_size(size: f32, unit: DocUnit, point_size: PointSize) -> f64 {
    let (edits, reports) = (Rc::new(RefCell::new(vec![])), Rc::new(RefCell::new(vec![])));
    let mut fixture = bar(size, unit, &edits, &reports);
    fixture.root_value(point_size).idle(10);
    let field = fixture.by_label("Set font size").expect("the bar's size field");
    let texts = fixture.texts().iter().filter(|text| field.rect.contains(text.rect.center()));
    texts.filter_map(|text| text.text.replace(',', ".").parse().ok()).next().expect("the size field paints a number")
}

/// photocraft#26009: with stored PostScript points, traditional points show and take their own number, at two decimals,
/// a preset row stores what typing its number does, and pixels and millimetres read the same at either point size.
#[trial]
fn stored_postscript_points_show_and_take_traditional_points() {
    let stored = |unit: DocUnit| unit.stored_points(UnitKind::POINTS_PER_INCH);
    let points = stored(DocUnit::points());
    assert_eq!(shown_size(24.0, points, PointSize::PostScript), 24.0);
    assert_eq!(shown_size(24.0, points, PointSize::Traditional), 24.09);
    let minimum = 0.01 * 72.27 / 72.0;
    let shown = shown_size(0.01, points, PointSize::Traditional);
    assert!(shown >= minimum, "the smallest size does not show below the field's own minimum {minimum}: {shown}");
    for kind in [UnitKind::Pixels, UnitKind::Millimetres] {
        let unit = stored(DocUnit::new(kind, 300.0));
        assert_eq!(shown_size(24.0, unit, PointSize::Traditional), shown_size(24.0, unit, PointSize::PostScript), "{kind:?}");
    }

    let (edits, reports) = (Rc::new(RefCell::new(vec![])), Rc::new(RefCell::new(vec![])));
    let mut fixture = bar(20.0, points, &edits, &reports);
    fixture.root_value(PointSize::Traditional).idle(10);
    type_into(&mut fixture, "Set font size", "24");
    let typed = *bar_sizes(&edits).last().expect("the typed size is set");
    assert_eq!(typed, 23.91, "24 traditional points, at the two stored decimals the bar keeps");

    edits.borrow_mut().clear();
    let field = fixture.room(vec2(1200.0, 1000.0)).idle(4).by_label("Set font size").expect("the bar's size field");
    fixture.click(&field).key(Key::ArrowDown, Modifiers::ALT).idle(10);
    let row = fixture.texts().iter().find(|text| text.text.starts_with("24 ")).expect("a whole 24 pt row").rect;
    fixture.click_at(row.center()).idle(4);
    assert_eq!(bar_sizes(&edits), [typed], "the 24 row stores what typing 24 does");
}

/// How a trial ends the edit of the size field.
#[derive(Clone, Copy, Debug)]
enum End {
    Key(Key),
    /// A press on empty room below the bar.
    PressElsewhere,
}

/// What the size field shows and reports after a trial ends the edit of letters typed over it.
#[derive(Debug, PartialEq)]
struct Left {
    /// The field still shows the typed text.
    text_stays: bool,
    /// The field shows the 50 pt size it had.
    size_back: bool,
    /// The invalid-entry reports of the bar.
    reports: usize,
    /// The field reads invalid to the access tree.
    invalid: bool,
}

/// Types `typed` over a 50 pt size in a bar in `unit` and ends the edit with `end`: what the field shows and reports.
/// No case makes a size edit or a range report.
fn letters_typed(typed: &str, unit: DocUnit, end: End) -> Left {
    let edits = Rc::new(RefCell::new(vec![]));
    let invalids = Rc::new(RefCell::new(Vec::<RangeAlert>::new()));
    let character = CharacterValues { size: Some(50.0), ..Default::default() };
    let paragraph = ParagraphValues::default();
    let (families, styles) = (families(), families());
    let (seen, wrong) = (edits.clone(), invalids.clone());
    let mut fixture = Fixture::new(move |ui| {
        let out = TypeBar::new(&character, &paragraph, &families, &styles).unit(unit).show(ui);
        assert!(out.size_out_of_range.is_none(), "no range report");
        wrong.borrow_mut().extend(out.size_invalid_entry);
        seen.borrow_mut().extend(out.edits);
    });
    fixture.room(vec2(1200.0, 200.0));
    fixture.idle(10);
    let shows = |fixture: &Fixture, text: &str| fixture.texts().iter().any(|painted| painted.text.contains(text));
    let field = fixture.by_label("Set font size").expect("the bar's size field");
    fixture.click(&field).idle(2);
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.type_text(typed).idle(2);
    let (id, _) = fixture.focused_stop().expect("the size field has the focus while it takes text");
    assert!(shows(&fixture, typed), "{typed}: the field shows the typed text");
    match end {
        End::Key(key) => fixture.key(key, Modifiers::NONE).idle(4),
        End::PressElsewhere => fixture.click_at(field.center() + vec2(0.0, 120.0)).idle(4),
    };
    assert!(bar_sizes(&edits).is_empty(), "{typed}, {end:?}: no size edit: {:?}", bar_sizes(&edits));
    let reports = invalids.borrow().len();
    Left { text_stays: shows(&fixture, typed), size_back: shows(&fixture, "50"), reports, invalid: fixture.tree().invalid(id) }
}

/// photocraft#28396: Enter over text that is no number puts the size back in the field and reports the entry once,
/// without a size edit. Leaving the field with such text, with Tab or a press elsewhere, puts the size back with no
/// report. In a unit other than points Enter leaves the text in the field and reports nothing, unless the unit has no usable
/// resolution and shows points.
#[trial]
fn enter_over_letters_in_the_size_puts_it_back_and_reports_an_invalid_entry() {
    let points = DocUnit::points();
    let (pixels, millimetres) = (DocUnit::new(UnitKind::Pixels, 72.0), DocUnit::new(UnitKind::Millimetres, 72.0));
    // Pixels with no resolution fall back to showing points, so Enter puts the size back as it does in points.
    let no_resolution = DocUnit::new(UnitKind::Pixels, 0.0);
    // The size comes back in the field, or the letters stay and the field reads invalid.
    let back = |reports| Left { text_stays: false, size_back: true, reports, invalid: false };
    let stays = || Left { text_stays: true, size_back: false, reports: 0, invalid: true };
    let cases = [
        ("abc", points, End::Key(Key::Enter), back(1)),
        ("a7b", points, End::Key(Key::Enter), back(1)),
        ("abc", points, End::Key(Key::Tab), back(0)),
        ("abc", points, End::PressElsewhere, back(0)),
        ("abc", pixels, End::Key(Key::Enter), stays()),
        ("abc", millimetres, End::Key(Key::Enter), stays()),
        ("abc", no_resolution, End::Key(Key::Enter), back(1)),
    ];
    for (typed, unit, end, expected) in cases {
        assert_eq!(letters_typed(typed, unit, end), expected, "{typed}, {end:?}: what the field shows and reports");
    }
}

/// photocraft#28401: Enter over an emptied size takes the bar's smallest size with no report; leaving the emptied
/// field, and Enter over a selection of several sizes, set nothing. The last is refused as an invalid entry.
#[trial]
fn enter_over_an_emptied_size_takes_the_smallest_without_a_report() {
    for (size, end, want) in [(Some(50.0), Key::Enter, Some(0.01)), (Some(50.0), Key::Tab, None), (None, Key::Enter, None)] {
        let edits = Rc::new(RefCell::new(vec![]));
        let character = CharacterValues { size, ..Default::default() };
        let paragraph = ParagraphValues::default();
        let (families, styles) = (families(), families());
        let seen = edits.clone();
        let mut fixture = Fixture::new(move |ui| {
            let out = TypeBar::new(&character, &paragraph, &families, &styles).unit(DocUnit::points()).show(ui);
            assert!(out.size_out_of_range.is_none(), "no range report");
            assert!(size.is_none() || out.size_invalid_entry.is_none(), "no invalid-entry report over a single size");
            seen.borrow_mut().extend(out.edits);
        });
        fixture.room(vec2(1200.0, 200.0));
        fixture.idle(10);
        let field = fixture.by_label("Set font size").expect("the bar's size field");
        fixture.click(&field).idle(2);
        fixture.type_text("7");
        fixture.key(Key::A, Modifiers::COMMAND);
        fixture.key(Key::Backspace, Modifiers::NONE);
        fixture.key(end, Modifiers::NONE);
        fixture.idle(4);
        let sizes = bar_sizes(&edits);
        assert_eq!(sizes.last().copied(), want, "{size:?}, {end:?}: {sizes:?}");
    }
}
