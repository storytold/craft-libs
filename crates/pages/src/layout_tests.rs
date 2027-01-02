//! Page placement, fits and spreads.

use craft_ui::testing::trial;
use std::ops::Range;

use kurbo::{Point, Size};

use super::*;

/// Spacing for the tests: the numbers the assertions are written against.
const SPACING: PageSpacing = PageSpacing { gap: 14.0, margin: 28.0, side: 10.0, white_space_pad: 6.0, seam: 1.0 };

const LETTER: Size = Size::new(612.0, 792.0);

fn viewport() -> Size {
    Size::new(1000.0, 800.0)
}

#[trial]
fn spreads_follow_the_cover_rule() {
    let options = LayoutOptions { display: PageDisplay::TwoUp, cover: true, ..LayoutOptions::ACROBAT };
    let laid = place_pages(&[LETTER; 5], 0.5, viewport(), &options, &SPACING);
    assert!(laid.rects[0].x0 >= 500.0);
    assert_eq!(laid.rects[1].y0, laid.rects[2].y0);
    assert!(laid.rects[3].y0 > laid.rects[1].y0);

    let rows = |cover| -> Vec<Range<usize>> {
        let options = LayoutOptions { cover, ..options };
        (0..5).map(|p| shown_row(5, p, &options)).collect()
    };
    assert_eq!(rows(true), [0..1, 1..3, 1..3, 3..5, 3..5]);
    assert_eq!(rows(false), [0..2, 0..2, 2..4, 2..4, 4..5]);
    for cover in [true, false] {
        for (page, row) in rows(cover).iter().enumerate() {
            assert_eq!(row.start, spread_first(page, cover));
        }
    }
    assert_eq!(shown_row(0, 0, &options), 0..0);
}

#[trial]
fn hide_white_space_cuts_margins_and_keeps_coordinates() {
    let mut laid = place_pages(&[LETTER; 3], 1.0, viewport(), &LayoutOptions::ACROBAT, &SPACING);
    let before = laid.rects[1].size();
    laid.hide_white_space(&[(72.0, 720.0); 3], 1.0, 800.0, &SPACING);
    assert_eq!(laid.bands, [(0.0, 726.0), (66.0, 726.0), (66.0, 792.0)]);
    assert_eq!(laid.rects[1].size(), before);
    assert_eq!(laid.rects[1].y0 + 66.0, laid.rects[0].y0 + 726.0 + SPACING.seam);

    let centre = 400.0;
    assert_eq!(page_at(&laid, Point::new(centre, 1000.0)), Some(1));
    assert_eq!(page_at(&laid, Point::new(centre, 754.5)), None);
    assert!(laid.on_page_gap(Point::new(centre, 754.5)));
    assert!(!laid.on_page_gap(Point::new(centre, 1000.0)));
}

#[trial]
fn hide_white_space_records_an_uncut_bottom_as_the_moved_rects_height() {
    let sizes = [Size::new(100.0, 101.0); 4];
    let mut laid = place_pages(&sizes, 1.0, viewport(), &LayoutOptions::ACROBAT, &SPACING);
    laid.hide_white_space(&[(10.3, 90.1); 4], 1.0, 80.0, &SPACING);
    let last = laid.rects.len() - 1;
    assert_eq!(laid.bands[last].1, laid.rects[last].height(), "the last page's bottom is uncut");
    assert_eq!(laid.bands[0].0, 0.0, "the first page's top is uncut");
    for (rect, band) in laid.rects.iter().zip(&laid.bands).skip(1).take(last - 1) {
        assert!(band.1 < rect.height(), "a cut bottom stays a cut");
    }
}

#[trial]
fn a_page_fit_two_up_row_fits_the_spread_with_and_without_a_cover() {
    let sizes = [LETTER; 5];
    let room = viewport();
    for cover in [false, true] {
        let options = LayoutOptions { display: PageDisplay::TwoUp, cover, continuous: false, ..LayoutOptions::ACROBAT };
        // Page 1 is in a two-page spread either way: [0, 1] without a cover, [1, 2] with one.
        let row = shown_row(sizes.len(), 1, &options);
        assert_eq!(row.len(), 2, "cover {cover}: a spread of two");
        let fits = |scale: f64| {
            let laid = place_pages(&sizes, scale, room, &options, &SPACING);
            let spread = row.clone().map(|page| laid.rects[page]).reduce(|a, b| a.union(b));
            spread.is_some_and(|spread| {
                spread.width() <= room.width - 2.0 * SPACING.side + 1e-6 && spread.height() <= room.height - 2.0 * SPACING.margin + 1e-6
            })
        };
        let Some(scale) = fit_scale(&sizes, room, Fit::Page, &options, &SPACING, Some(1)) else { panic!("cover {cover}: a page fit has a scale") };
        assert!(fits(scale), "cover {cover}: the whole spread shows at the fitted scale {scale}");
        assert!(!fits(scale * 1.01), "cover {cover}: the fitted scale {scale} is the largest that shows it");
    }
}

#[trial]
fn continuous_fit_shows_one_whole_page_without_the_next() {
    let sizes = [LETTER; 3];
    let room = viewport();
    let spacings = [
        ("margin = 2 * gap", SPACING),
        ("gap < margin < 2 * gap", PageSpacing { gap: 16.0, margin: 20.0, ..SPACING }),
        ("margin = gap", PageSpacing { gap: 18.0, margin: 18.0, ..SPACING }),
    ];
    let alone = |laid: &PagedLayout, page: usize, top: f64, label: &str| {
        let bottom = top + room.height;
        let shown = laid.rects[page];
        assert!(shown.y0 >= top - 1e-6 && shown.y1 <= bottom + 1e-6, "{label}: page {page} fits whole: {shown:?} in {top}..{bottom}");
        for (other, r) in laid.rects.iter().enumerate() {
            if other != page {
                assert!(r.y1 <= top + 1e-6 || r.y0 >= bottom - 1e-6, "{label}: page {other} stays out of sight: {r:?} in {top}..{bottom}");
            }
        }
    };
    for (name, spacing) in spacings {
        for fit in [Fit::Page, Fit::Height] {
            let options = LayoutOptions { continuous: true, ..LayoutOptions::ACROBAT };
            let Some(scale) = fit_scale(&sizes, room, fit, &options, &spacing, Some(0)) else {
                panic!("{name} {fit:?}: a fit has a scale");
            };
            let laid = place_pages(&sizes, scale, room, &options, &spacing);
            // At the top of the document, page 0 starts `margin` below 0.
            alone(&laid, 0, 0.0, &format!("{name} {fit:?} at top"));
            // Going to page 1 puts its top one `gap` below the viewport top (where page 0 ends).
            let goto_page_1 = laid.rects[1].y0 - spacing.gap;
            alone(&laid, 1, goto_page_1, &format!("{name} {fit:?} at page 1"));

            // One page on its own keeps `margin` above and below it.
            let single = LayoutOptions { continuous: false, ..options };
            let Some(single_scale) = fit_scale(&sizes, room, fit, &single, &spacing, Some(0)) else {
                panic!("{name} {fit:?}: a single-page fit has a scale");
            };
            let single_laid = place_pages(&sizes, single_scale, room, &single, &spacing);
            assert!(single_laid.rects[0].height() <= room.height - 2.0 * spacing.margin + 1e-6, "{name} {fit:?}: single-page fit keeps both margins");
            if spacing.margin > spacing.gap {
                assert!(scale > single_scale, "{name} {fit:?}: continuous fits larger ({scale}) than single-page ({single_scale})");
            } else {
                assert!((scale - single_scale).abs() < 1e-9, "{name} {fit:?}: equal gap and margin keep the same scale");
            }
        }
    }
    // With page gaps hidden, continuous Fit::Page still leaves room for the top margin so page 0 fits whole at the top.
    let gapless = LayoutOptions { continuous: true, page_gaps: false, ..LayoutOptions::ACROBAT };
    let Some(scale) = fit_scale(&sizes, room, Fit::Page, &gapless, &SPACING, Some(0)) else {
        panic!("gapless: Fit::Page has a scale");
    };
    let laid = place_pages(&sizes, scale, room, &gapless, &SPACING);
    alone(&laid, 0, 0.0, "gapless at top");
}

// Every zoom the view offers lays out as shown: 6400 % is not cut to a smaller scale.

// An `end` that is not a usable zoom counts as the end of `ZOOM_RANGE`, in both public layout functions.
#[trial]
fn a_layout_end_that_is_not_a_zoom_counts_as_the_end_of_the_zoom_range() {
    let sizes = [LETTER; 3];
    let bodies = [(10.0, 700.0); 3];
    let place = |end| place_pages_within(&sizes, 1.0e9, viewport(), &LayoutOptions::ACROBAT, &SPACING, end);
    let base = place(*ZOOM_RANGE.end());
    let widest = LETTER.width * ZOOM_RANGE.end() * SCREEN_POINTS_PER_POINT;
    assert!((base.rects[0].width() - widest).abs() < 1e-6, "the base end cuts a huge scale to {}", base.rects[0].width());
    for end in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0, 0.0, ZOOM_RANGE.start() / 2.0] {
        assert_eq!(place(end), base, "end {end}");
        let mut hidden = base.clone();
        hidden.hide_white_space_within(&bodies, 1.0e9, 800.0, &SPACING, end);
        let mut expected = base.clone();
        expected.hide_white_space(&bodies, 1.0e9, 800.0, &SPACING);
        assert_eq!(hidden, expected, "hide white space, end {end}");
    }
    // A usable `end` still applies, down to the start of the range.
    let at_start = place(*ZOOM_RANGE.start());
    assert!((at_start.rects[0].width() - LETTER.width * ZOOM_RANGE.start() * SCREEN_POINTS_PER_POINT).abs() < 1e-6);
}

// A scale that is no number counts as 100 %, kept within the zoom range up to `end`.
#[trial]
fn a_scale_that_is_no_number_stays_within_the_end_of_the_layout() {
    let sizes = [LETTER; 3];
    let bodies = [(10.0, 700.0); 3];
    let end = 0.08;
    let capped_scale = end * SCREEN_POINTS_PER_POINT;
    let capped = LETTER.width * capped_scale;
    for scale in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let laid = place_pages_within(&sizes, scale, viewport(), &LayoutOptions::ACROBAT, &SPACING, end);
        assert!((laid.rects[0].width() - capped).abs() < 1e-6, "place, scale {scale}: {}", laid.rects[0].width());
        let mut hidden = laid.clone();
        hidden.hide_white_space_within(&bodies, scale, 800.0, &SPACING, end);
        let mut expected = laid.clone();
        expected.hide_white_space_within(&bodies, capped_scale, 800.0, &SPACING, end);
        assert_eq!(hidden, expected, "hide, scale {scale}");
        let full = place_pages_within(&sizes, scale, viewport(), &LayoutOptions::ACROBAT, &SPACING, *ZOOM_RANGE.end());
        assert!(
            (full.rects[0].width() - LETTER.width * SCREEN_POINTS_PER_POINT).abs() < 1e-6,
            "an end of 6400 % keeps 100 %: {}",
            full.rects[0].width()
        );
    }
}
