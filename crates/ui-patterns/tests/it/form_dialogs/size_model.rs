//! The size model of the size dialogs: linked fields and units.

use craft_behavior::PixelSize;
use craft_ui::patterns::form_dialogs::LinkedSize;
use craft_ui::runtime::env::{ColumnSize, UnitKind};
use craft_ui::testing::trial;

fn document() -> LinkedSize {
    LinkedSize::new(PixelSize::new(1200, 800))
}

fn pixels(size: &LinkedSize) -> (u32, u32) {
    (size.pixels().width, size.pixels().height)
}

/// With the lock on a side scales the other by the opening ratio, in pixels and in a unit; with it off the other side
/// stays, and a size is at least one pixel.
#[trial]
fn the_lock_scales_the_other_side_by_the_opening_ratio() {
    let mut size = document();
    size.set_width(600.0);
    assert_eq!(pixels(&size), (600, 400));
    size.set_height(200.0);
    assert_eq!(pixels(&size), (300, 200));
    assert!(size.set_unit(UnitKind::Percent));
    size.set_width(50.0);
    assert_eq!(pixels(&size), (600, 400), "a value in a unit goes through the same rule");

    size.lock(false);
    assert!(size.set_unit(UnitKind::Pixels));
    size.set_width(900.0);
    assert_eq!(pixels(&size), (900, 400));
    size.set_height(0.0);
    assert_eq!(pixels(&size).1, 1);
}

/// With Resample off the pixel count is fixed: a size in pixels cannot change, and a physical size changes the
/// resolution.
#[trial]
fn without_resampling_a_physical_size_changes_the_resolution() {
    let mut size = document();
    size.resampling(false);
    assert!(!size.is_editable());
    size.set_width(600.0);
    assert_eq!(pixels(&size), (1200, 800));

    assert!(size.set_unit(UnitKind::Inches));
    assert!(size.is_editable());
    size.set_width(8.0);
    assert_eq!(pixels(&size), (1200, 800));
    assert!((size.pixels_per_inch() - 150.0).abs() < 1e-9);
    assert!((size.height() - 800.0 / 150.0).abs() < 1e-9);
}

/// A physical edit outside the resolution range cannot be replayed as an accepted size.
#[trial]
fn a_resolution_clamp_does_not_report_an_accepted_physical_edit() {
    let mut size = document();
    size.resampling(false);
    assert!(size.set_unit(UnitKind::Inches));
    size.set_height(1000.0);
    assert_eq!(pixels(&size), (1200, 800));
    assert_eq!(size.pixels_per_inch(), 1.0);
    assert!(close(size.height(), 1000.0), "the field retains the typed value");
    assert_eq!(size.accepted_typed(), None);
    // The legacy field API continues to retain the entered value.
    assert_eq!(size.typed().map(|t| t.value), Some(1000.0));
    size.lock(false);
    assert_eq!(size.accepted_typed(), None, "changing the link cannot accept a clamped edit");
    size.lock(true);
    assert_eq!(size.accepted_typed(), None);

    size.set_height(400.0);
    assert_eq!(size.pixels_per_inch(), 2.0);
    assert_eq!(size.accepted_typed().map(|t| (t.width, t.value, t.unit, t.constrained)), Some((false, 400.0, UnitKind::Inches, false)));

    size.set_width(0.001);
    assert_eq!(size.pixels_per_inch(), 30_000.0);
    assert_eq!(size.accepted_typed(), None, "the upper resolution limit also clamps");
}

/// PhotoCraft #9260: a document above the resolution range opens clamped, and the clamped value counts as the opening
/// one, so the app keeps the document's own resolution until the user edits the resolution.
#[trial]
fn an_untouched_resolution_outside_the_range_is_not_reported_as_changed() {
    let mut size = document().opening_resolution(50_000.0);
    assert_eq!(size.pixels_per_inch(), 30_000.0, "the field shows the clamped resolution");
    assert!(!size.resolution_changed(), "an untouched resolution is not a change");
    size.set_width(600.0);
    assert!(!size.resolution_changed(), "a pixel edit with Resample on keeps the resolution");
    size.set_resolution(300.0);
    assert!(size.resolution_changed(), "an edit of the resolution is a change");
}

/// The 180 pt / 12 pt column size of the Units preference.
const COLUMNS: ColumnSize = ColumnSize::new(180.0, 12.0);

fn close(actual: f64, expected: f64) -> bool {
    (actual - expected).abs() < 1e-9
}

/// Columns on the width convert through the column size: `n` columns are `n·180 + (n−1)·12` points, at the document's
/// resolution, both ways. A relative change keeps 0 at 0 and its sign, a degenerate column size falls back to
/// 180 pt / 12 pt, the height keeps the shared unit, and with Resample off a Columns width changes the resolution.
#[trial]
fn columns_on_the_width_convert_through_the_column_size() {
    for ppi in [72.0, 144.0] {
        for columns in [1.0, 2.0, 3.0, 0.5] {
            let pixels = (columns * 192.0 - 12.0) * ppi / 72.0;
            let mut typed = document().opening_resolution(ppi).column_size(COLUMNS);
            assert!(typed.set_width_unit(UnitKind::Columns));
            typed.set_width(columns);
            assert_eq!(f64::from(typed.pixels().width), pixels, "{columns} col at {ppi} ppi as pixels");

            let mut read = LinkedSize::new(PixelSize::new(pixels as u32, 800)).opening_resolution(ppi).column_size(COLUMNS);
            assert!(read.set_width_unit(UnitKind::Columns));
            assert!(close(read.width(), columns), "{pixels} px at {ppi} ppi reads {columns} col, not {}", read.width());
        }
    }

    relative_columns();
    degenerate_column_sizes();
    shared_unit();
    resample_off();
}

/// A relative change keeps 0 at 0 and its sign.
fn relative_columns() {
    let mut relative = document().column_size(COLUMNS);
    relative.relative(true);
    relative.lock(false);
    assert!(relative.set_width_unit(UnitKind::Columns));
    assert_eq!(relative.width(), 0.0, "no change reads 0 columns, not the gutter");
    relative.set_width(0.0);
    assert_eq!(pixels(&relative), (1200, 800), "a change of 0 columns changes nothing");
    relative.set_width(-1.0);
    assert_eq!(pixels(&relative).0, 1020, "a change of -1 column takes one column width off");
    assert!(relative.set_width_unit(UnitKind::Pixels));
    relative.set_width(-372.0);
    assert!(relative.set_width_unit(UnitKind::Columns));
    assert!(close(relative.width(), -2.0), "a shrink of two columns reads -2, not {}", relative.width());
}

/// A degenerate or negative column size falls back to 180 pt / 12 pt, a negative gutter counts as none.
fn degenerate_column_sizes() {
    let degenerate = [ColumnSize::new(0.0, f64::NAN), ColumnSize::new(f64::NAN, f64::INFINITY), ColumnSize::new(-5.0, f64::NAN)];
    for column_size in degenerate {
        let mut size = document().column_size(column_size);
        assert!(size.set_width_unit(UnitKind::Columns));
        size.set_width(2.0);
        assert_eq!(pixels(&size).0, 372, "{column_size:?} converts as 180 pt / 12 pt");
        assert!(size.width().is_finite());
    }
    let mut no_gutter = document().column_size(ColumnSize::new(100.0, -4.0));
    assert!(no_gutter.set_width_unit(UnitKind::Columns));
    no_gutter.set_width(2.0);
    assert_eq!(pixels(&no_gutter).0, 200, "a negative gutter counts as none");
}

/// The height keeps the shared unit; another unit turns Columns off.
fn shared_unit() {
    let mut shared = document();
    assert!(!shared.set_width_unit(UnitKind::Columns), "without a column size the width offers no Columns");
    assert_eq!(shared.width_unit(), UnitKind::Pixels);
    let mut shared = shared.column_size(COLUMNS);
    assert!(shared.set_unit(UnitKind::Inches));
    assert!(shared.set_width_unit(UnitKind::Columns));
    assert_eq!((shared.width_unit(), shared.unit()), (UnitKind::Columns, UnitKind::Inches), "the height keeps the shared unit");
    assert!(close(shared.height(), 800.0 / 72.0), "the height still reads in inches");
    assert!(shared.set_width_unit(UnitKind::Pixels));
    assert_eq!((shared.width_unit(), shared.unit()), (UnitKind::Pixels, UnitKind::Pixels), "another unit turns Columns off and sets both");
}

/// With Resample off a Columns width changes the resolution.
fn resample_off() {
    let mut fixed = document().column_size(COLUMNS);
    fixed.resampling(false);
    assert!(fixed.set_width_unit(UnitKind::Columns));
    assert!(!fixed.is_editable(), "the height in pixels takes no input with Resample off");
    assert!(fixed.is_width_editable(), "a Columns width is a physical size");
    fixed.set_width(2.0);
    assert_eq!(pixels(&fixed), (1200, 800), "the pixel count stays");
    assert!(close(fixed.pixels_per_inch(), 72.0 * 1200.0 / 372.0), "the resolution follows the width");
    assert!(fixed.resolution_changed());
}

/// PhotoCraft #14797: Image Size's checkbox turned off switches pixels and percent to the physical unit it is given, the
/// pixels stay and the sides take input; a physical unit already shown, a Columns width or a kind that is not a
/// physical length keep the unit; back on keeps it; `resampling(false)` alone keeps Pixels.
#[trial]
fn the_resample_checkbox_switches_pixels_and_percent_to_a_physical_unit() {
    let off = |mut size: LinkedSize, physical: UnitKind| {
        size.check_resampling(false, physical);
        (size.unit(), size.width_unit(), size.is_editable(), pixels(&size))
    };
    let mut percent = document();
    assert!(percent.set_unit(UnitKind::Percent));
    assert_eq!(off(document(), UnitKind::Inches), (UnitKind::Inches, UnitKind::Inches, true, (1200, 800)), "Pixels to Inches");
    assert_eq!(off(percent, UnitKind::Points), (UnitKind::Points, UnitKind::Points, true, (1200, 800)), "Percent to Points");
    for kind in [UnitKind::Pixels, UnitKind::Percent, UnitKind::PixelsPerInch, UnitKind::Columns] {
        assert_eq!(off(document(), kind).0, UnitKind::Pixels, "{kind:?} is not a physical length");
    }
    let mut shown = document();
    assert!(shown.set_unit(UnitKind::Millimetres));
    assert_eq!(off(shown, UnitKind::Inches).0, UnitKind::Millimetres, "a physical unit already shown stays");
    let mut columns = document().column_size(COLUMNS);
    assert!(columns.set_width_unit(UnitKind::Columns));
    assert_eq!(off(columns, UnitKind::Inches), (UnitKind::Pixels, UnitKind::Columns, false, (1200, 800)), "Columns keeps the shared unit");

    let mut back = document();
    back.check_resampling(false, UnitKind::Centimetres);
    back.check_resampling(true, UnitKind::Inches);
    assert_eq!((back.unit(), back.is_resampling()), (UnitKind::Centimetres, true), "back on keeps the physical unit");

    let mut plain = document();
    plain.resampling(false);
    assert_eq!((plain.unit(), plain.is_editable()), (UnitKind::Pixels, false), "resampling(false) alone keeps Pixels");
}

/// PhotoCraft #24996: a percentage typed into either side makes both sides that percentage of their opening size, as
/// a recorded percentage replays, not the other side scaled from the typed side's rounded pixels. A pixel side still
/// scales the other from its whole pixels.
#[trial]
fn a_typed_percentage_scales_both_sides_by_itself() {
    // 1.5 % of 100 x 10000 is 1.5 x 150; 89 % of 11 x 50 is 9.79 x 44.5, a half pixel on the side not typed.
    for (opening, percent, want) in [((100, 10_000), 1.5, (2, 150)), ((11, 50), 89.0, (10, 45))] {
        for width in [true, false] {
            let mut size = LinkedSize::new(PixelSize::new(opening.0, opening.1));
            assert!(size.set_unit(UnitKind::Percent));
            if width {
                size.set_width(percent);
            } else {
                size.set_height(percent);
            }
            assert_eq!(pixels(&size), want, "{percent} % of {opening:?} typed into the {}", if width { "width" } else { "height" });
        }
    }
    let mut size = LinkedSize::new(PixelSize::new(100, 10_000));
    size.set_width(2.0);
    assert_eq!(pixels(&size), (2, 200), "2 px keeps the opening ratio");
}

/// PhotoCraft #11722, #15451, #11721: the side typed last is reported, with the value as typed, while the size it made
/// stands, so a recorded step can keep what the user asked for. A value in pixels or percent stands through a
/// resolution change, which keeps the pixels; another side, another unit, Resample off or Reset ends it.
#[trial]
fn the_side_typed_last_stands_until_the_size_changes_otherwise() {
    let typed = |size: &LinkedSize| size.typed().map(|t| (t.width, t.value, t.unit));
    let mut size = document();
    assert_eq!(typed(&size), None, "nothing typed yet");
    size.set_width(600.0);
    assert_eq!(typed(&size), Some((true, 600.0, UnitKind::Pixels)));
    size.set_resolution(144.0);
    assert_eq!(typed(&size), Some((true, 600.0, UnitKind::Pixels)), "a resolution change keeps the pixels");
    size.set_height(200.0);
    assert_eq!(typed(&size), Some((false, 200.0, UnitKind::Pixels)), "the height typed after it");

    // A percentage is reported as typed, not worked back from the rounded pixels.
    assert!(size.set_unit(UnitKind::Percent));
    size.set_width(33.3);
    // 33.3 % of each side, as a recorded percentage replays: 399.6 and 266.4 px (#24996).
    assert_eq!(pixels(&size), (400, 266));
    assert_eq!(typed(&size), Some((true, 33.3, UnitKind::Percent)));
    assert!(size.set_unit(UnitKind::Pixels));
    assert_eq!(typed(&size), None, "shown in another unit, the field no longer holds what was typed");

    size.set_width(600.0);
    size.resampling(false);
    assert_eq!(typed(&size), None, "Resample off puts back the opening size");
    size.resampling(true);
    assert_eq!(typed(&size), None);
    size.set_width(600.0);
    size.reset();
    assert_eq!(typed(&size), None, "Reset");

    // A physical size needs the resolution it was typed at: with Resample on a new resolution moves the pixels.
    assert!(size.set_unit(UnitKind::Inches));
    size.set_width(5.0);
    assert_eq!(typed(&size), Some((true, 5.0, UnitKind::Inches)));
    size.set_resolution(144.0);
    assert_eq!(typed(&size), None, "the pixels followed the resolution");

    // A value outside the side's range is clamped to the limit; it no longer describes the size, so it is not reported.
    let mut size = document();
    size.set_width(400_000.0);
    assert_eq!(size.pixels().width, 300_000, "the width is clamped to the limit");
    assert_eq!(typed(&size), None, "a value over the limit is not what was applied");
    size.set_width(0.0);
    assert_eq!(size.pixels().width, 1, "the width is clamped to one pixel");
    assert_eq!(typed(&size), None, "a value under the range is not what was applied");
    size.lock(false);
    size.set_height(300_000.0);
    assert_eq!(typed(&size), Some((false, 300_000.0, UnitKind::Pixels)), "the limit itself is in range, with the sides apart");

    // With the sides linked, the other side is scaled from the opening ratio and clamped on its own: 300,000 high
    // would make the 1200 × 800 image 450,000 wide, so the size is not what the typed side describes.
    let mut size = document();
    size.set_height(300_000.0);
    assert_eq!(pixels(&size), (300_000, 300_000), "the linked width is clamped to the limit");
    assert_eq!(typed(&size), None, "the typed height no longer describes the clamped size");
    size.set_height(400.0);
    assert_eq!(typed(&size), Some((false, 400.0, UnitKind::Pixels)), "a linked side within range is reported");
}

/// A recorded single-side edit is constrained only when its edit was accepted with Resample and the link on.
#[trial]
fn a_typed_side_remembers_whether_its_edit_was_constrained() {
    let mut size = document();
    size.set_width(600.0);
    assert_eq!(size.accepted_typed().map(|typed| typed.constrained), Some(true));

    // The accepted size still exposes the current link separately. Toggling it later does not rewrite the history
    // of the accepted width, and turning it back on cannot make an unlocked edit constrained retroactively.
    size.lock(false);
    assert_eq!(size.accepted_typed().map(|typed| typed.constrained), Some(true));
    size.set_width(500.0);
    assert_eq!(size.accepted_typed().map(|typed| typed.constrained), Some(false));
    size.lock(true);
    assert!(size.is_linked());
    assert_eq!(size.accepted_typed().map(|typed| typed.constrained), Some(false));

    size.set_height(400.0);
    assert_eq!(size.accepted_typed().map(|typed| typed.constrained), Some(false), "explicit edits to both sides remain a two-value answer");

    size.reset();
    size.set_height(400.0);
    assert_eq!(size.accepted_typed().map(|typed| typed.constrained), Some(true), "Reset starts a new dimension-edit sequence");

    // Seeded sizes and edits made while Resample is off do not represent a constrained pixel-size edit.
    assert_eq!(document().accepted_typed(), None);
    let mut fixed = document();
    fixed.resampling(false);
    fixed.set_unit(UnitKind::Inches);
    fixed.set_width(5.0);
    assert_eq!(fixed.accepted_typed().map(|typed| typed.constrained), Some(false));
}

/// craft-libs #8894: a dialog reports the typed side together with `is_linked()`, and a recorded step replays the
/// two. So the typed side stands only while the lock is as it was when the side was typed: a width of 600 typed with
/// the sides apart made 600 × 800, and replayed as a linked width it would make 600 × 400.
#[trial]
fn the_side_typed_last_stands_only_while_the_lock_is_as_it_was_typed() {
    let typed = |size: &LinkedSize| size.typed().map(|t| (t.width, t.value, t.unit));
    let mut size = document();
    size.lock(false);
    size.set_width(600.0);
    assert_eq!(pixels(&size), (600, 800));
    assert_eq!(typed(&size), Some((true, 600.0, UnitKind::Pixels)));
    size.lock(true);
    assert_eq!(pixels(&size), (600, 800), "the lock alone leaves the size");
    assert_eq!(typed(&size), None, "typed with the sides apart, reported as linked");
    size.lock(false);
    assert_eq!(typed(&size), Some((true, 600.0, UnitKind::Pixels)), "apart again, as when it was typed");

    // The other way round: a linked width of 600 made 600 × 400, and a width alone would leave the height at 800.
    let mut size = document();
    size.set_width(600.0);
    assert_eq!(pixels(&size), (600, 400));
    size.lock(false);
    assert_eq!(typed(&size), None, "typed with the sides linked, reported as apart");

    // The field still shows the value as typed: 5.03 in at 72 ppi is 362 pixels, which converted back reads less.
    let mut size = document();
    assert!(size.set_unit(UnitKind::Inches));
    size.lock(false);
    size.set_width(5.03);
    size.lock(true);
    assert_eq!(size.width(), 5.03, "the lock does not change what the field shows");

    // Resample off links the sides whatever the lock, and Resample on again does not change the lock: 8 in typed at
    // the opening pixels replays to those pixels either way, so it stands.
    let mut size = document();
    size.lock(false);
    size.resampling(false);
    assert!(size.set_unit(UnitKind::Inches));
    size.set_width(8.0);
    size.resampling(true);
    assert_eq!(typed(&size), Some((true, 8.0, UnitKind::Inches)), "the lock is as it was");
}

/// A size rounded from a paper shows the paper exactly in a physical unit while its pixels stand: A3 at 300 ppi is
/// 3508 x 4961 pixels, which converted back would read 297.01 x 420.03 mm. A side whose pixels move off the paper
/// shows its pixels converted again, and a paper the pixels do not round from is ignored.
#[trial]
fn a_paper_size_shows_exactly_while_its_pixels_stand() {
    let a3 = [297.0 / 25.4, 420.0 / 25.4];
    let mut size = LinkedSize::new(PixelSize::new(3508, 4961)).opening_resolution(300.0).chain(false).paper(Some(a3));
    size.set_unit(UnitKind::Millimetres);
    assert!(close(size.width(), 297.0) && close(size.height(), 420.0), "{} x {} mm", size.width(), size.height());
    assert_eq!(size.paper_size(), Some(a3));
    size.set_unit(UnitKind::Pixels);
    assert_eq!((size.width(), size.height()), (3508.0, 4961.0), "pixels stay pixels");
    size.set_unit(UnitKind::Millimetres);
    // At 150 ppi 420 mm rounds to 2480 pixels, where halving 4961 pixels rounds up to 2481.
    size.set_resolution(150.0);
    assert!(close(size.width(), 297.0) && close(size.height(), 420.0), "at 150 ppi: {} x {} mm", size.width(), size.height());
    size.set_width(250.0);
    assert!(close(size.height(), 420.0), "the untouched side keeps its paper");
    assert_eq!(size.paper_size(), Some(a3), "the height still rounds from the paper");
    size.set_resolution(300.0);
    assert!(close(size.height(), 420.0), "the untouched side keeps its paper at another resolution");
    size.set_height(400.0);
    assert_eq!(size.paper_size(), None, "neither side rounds from the paper");

    // At 20000 ppi 420 mm is over the greatest side: the capped height is shorter than the paper.
    let mut capped = LinkedSize::new(PixelSize::new(3508, 4961)).opening_resolution(300.0).chain(false).paper(Some(a3));
    capped.set_unit(UnitKind::Millimetres);
    capped.set_resolution(20_000.0);
    assert!(capped.height() < 420.0, "a capped side shows its pixels: {} mm", capped.height());

    let stray = LinkedSize::new(PixelSize::new(3000, 4000)).opening_resolution(300.0).paper(Some(a3));
    assert_eq!(stray.paper_size(), None, "pixels that do not round from the paper ignore it");
}

/// A dialog's own side limit bounds the fields and the sizes typed, the other side still in proportion; without one
/// the fields keep the engine's 300,000 pixels (photocraft#26477: Save for Web stops at 8192, Image Size does not).
#[trial]
fn a_side_limit_bounds_the_fields_and_the_default_keeps_the_engines() {
    let mut open = document();
    open.set_width(9000.0);
    assert_eq!(pixels(&open), (9000, 6000), "without a limit of its own a side passes 8192");
    assert!(*open.width_range().end() > 9000.0);

    let mut limited = document().max_side(8192.0);
    assert!(*limited.width_range().end() < 9000.0);
    assert!(*limited.height_range().end() < 9000.0);
    limited.set_width(9000.0);
    let (width, height) = pixels(&limited);
    assert_eq!(width, 8192, "the typed side stops at the limit");
    assert!(height < width && height > 1, "the other side follows in proportion: {height}");
    // 20,000 high would make the 1200 x 800 document 30,000 wide: the width stops at the limit and the height is
    // made smaller with it, so the 3:2 proportions stay.
    limited.set_height(20_000.0);
    let (width, height) = pixels(&limited);
    assert_eq!(width, 8192, "the scaled side stops at the limit");
    assert!((i64::from(width) * 2 - i64::from(height) * 3).abs() <= 3, "the typed side keeps the proportions: {width} x {height}");
}
