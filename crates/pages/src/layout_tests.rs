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

/// A continuous document of one row fits with both margins, so its content is no taller than the view and there is
/// nothing to scroll. With one page more it scrolls.
#[trial]
fn a_continuous_document_of_one_row_fits_without_scrolling() {
    let room = viewport();
    for (display, cover, one_row) in [
        (PageDisplay::Single, false, 1),
        (PageDisplay::TwoUp, false, 1),
        (PageDisplay::TwoUp, false, 2),
        (PageDisplay::TwoUp, true, 1),
        (PageDisplay::Columns, false, 1),
    ] {
        for spacing in [SPACING, PageSpacing { gap: 16.0, margin: 20.0, ..SPACING }] {
            let options = LayoutOptions { display, cover, ..LayoutOptions::ACROBAT };
            let height = |count: usize| {
                let sizes = vec![LETTER; count];
                let scale = fit_scale(&sizes, room, Fit::Height, &options, &spacing, Some(0)).unwrap_or(f64::NAN);
                place_pages(&sizes, scale, room, &options, &spacing).size.height
            };
            assert!((height(one_row) - room.height).abs() < 1e-6, "{display:?}, cover {cover}, {one_row} pages: {}", height(one_row));
            assert!(height(one_row + 2) > room.height, "{display:?}, cover {cover}: more rows scroll");
        }
    }
}

/// Columns puts more pages in a row than its minimum when the view has room for them, and a document that fills one row
/// that way doesn't scroll either.
#[trial]
fn a_wide_view_fits_all_the_columns_of_one_row_without_scrolling() {
    let options = LayoutOptions { display: PageDisplay::Columns, min_columns: 1, ..LayoutOptions::ACROBAT };
    let sizes = [Size::new(400.0, 800.0); 2];
    let height = |width: f64| {
        let room = Size::new(width, 800.0);
        let scale = fit_scale(&sizes, room, Fit::Height, &options, &SPACING, Some(0)).unwrap_or(f64::NAN);
        place_pages(&sizes, scale, room, &options, &SPACING).size.height
    };
    assert!(height(1200.0) <= 800.0 + 1e-6, "both pages in one row: {}", height(1200.0));
    assert!(height(500.0) > 800.0, "one page to a row scrolls: {}", height(500.0));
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
