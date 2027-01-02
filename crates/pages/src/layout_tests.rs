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

#[trial]
fn columns_flow_from_the_right_when_rtl() {
    let vp = Size::new(1300.0, 700.0);
    let ltr_opts = LayoutOptions { min_columns: 2, ..LayoutOptions::WORD };
    let rtl_opts = LayoutOptions { rtl: true, ..ltr_opts };
    let ltr = place_pages(&[LETTER; 3], 0.7, vp, &ltr_opts, &SPACING);
    let rtl = place_pages(&[LETTER; 3], 0.7, vp, &rtl_opts, &SPACING);
    assert_eq!((ltr.columns, rtl.columns), (2, 2));
    assert_eq!(rtl.size, ltr.size);
    assert_eq!(rtl.rects[0].y0, rtl.rects[1].y0);
    assert!(rtl.rects[0].x0 > rtl.rects[1].x1, "page 1 starts on the right: {:?}", rtl.rects);
    assert_eq!((rtl.rects[0].x0, rtl.rects[1].x0), (ltr.rects[1].x0, ltr.rects[0].x0), "row is mirrored");
    assert!(rtl.rects[2].y0 > rtl.rects[0].y1 && rtl.rects[2].x0 == rtl.rects[0].x0, "short last row sits under the right column: {:?}", rtl.rects);
    for (page, rect) in rtl.rects.iter().enumerate() {
        assert_eq!(page_at(&rtl, rect.center()), Some(page));
    }
    let bad = place_pages(&[Size::new(f64::NAN, f64::INFINITY), Size::new(-1.0, 0.0)], f64::NAN, Size::new(f64::NAN, -1.0), &rtl_opts, &SPACING);
    assert!(bad.size.is_finite() && bad.rects.iter().all(|r| r.min_x().is_finite() && r.max_y().is_finite()), "{:?}", bad.rects);
}

#[trial]
fn two_up_rtl_puts_the_earlier_page_on_the_right() {
    // Widths differ between the pages of a pair, so the right slot is not a swap of origins.
    let sizes = [Size::new(500.0, 700.0), Size::new(300.0, 700.0), LETTER, LETTER, LETTER];
    let ltr = LayoutOptions { display: PageDisplay::TwoUp, continuous: false, ..LayoutOptions::ACROBAT };
    let rtl = LayoutOptions { rtl: true, ..ltr };
    let left_to_right = place_pages(&sizes, 1.0, viewport(), &ltr, &SPACING);
    let right_to_left = place_pages(&sizes, 1.0, viewport(), &rtl, &SPACING);

    // The spread's outer edges are the same in both orders; only the slots' occupants change.
    for row in [0usize..2, 2..4] {
        let ltr_row = row.clone().map(|p| left_to_right.rects[p]).reduce(|a, b| a.union(b));
        let rtl_row = row.clone().map(|p| right_to_left.rects[p]).reduce(|a, b| a.union(b));
        assert_eq!(ltr_row, rtl_row, "row {row:?} keeps its edges");
    }
    // Page 0 sits right of page 1, page 2 right of page 3.
    assert!(right_to_left.rects[0].x0 > right_to_left.rects[1].x0, "page 0 right of page 1");
    assert!(right_to_left.rects[2].x0 > right_to_left.rects[3].x0, "page 2 right of page 3");
    // The right page's left edge starts the gap after the left page's right edge.
    assert_eq!(right_to_left.rects[0].x0, right_to_left.rects[1].x1 + SPACING.gap, "one gap between the pair");
    // A shorter page is still centred vertically on the taller one.
    assert_eq!(right_to_left.rects[0].y0, right_to_left.rects[1].y0, "same height, same top");
    // The last page, alone, is centred in both orders, as the mirror image of a centred page is itself.
    assert_eq!(right_to_left.rects[4], left_to_right.rects[4], "the lone page stays centred");

    // Left-to-right is untouched: page 0 left of page 1.
    assert!(left_to_right.rects[0].x0 < left_to_right.rects[1].x0, "page 0 left of page 1");
}

#[trial]
fn two_up_rtl_keeps_the_cover_on_its_own() {
    let options = LayoutOptions { display: PageDisplay::TwoUp, cover: true, rtl: true, continuous: false, ..LayoutOptions::ACROBAT };
    let laid = place_pages(&[LETTER; 5], 0.5, viewport(), &options, &SPACING);
    // The cover sits alone left of the centre line, the mirror of left-to-right's right slot.
    assert!(laid.rects[0].x1 <= 500.0, "cover left of the centre line");
    // The first spread is (1, 2) with page 1 on the right, on one row.
    assert_eq!(laid.rects[1].y0, laid.rects[2].y0, "the first spread shares a row");
    assert!(laid.rects[1].x0 > laid.rects[2].x0, "page 1 right of page 2");
    assert_eq!(laid.rects[1].x0, laid.rects[2].x1 + SPACING.gap, "one gap between the pair");
    // Rows group as left-to-right does: the right-to-left order changes slots, not spreads.
    assert_eq!(shown_row(5, 1, &options), 1..3);
    assert_eq!(shown_row(5, 3, &options), 3..5);
}

#[trial]
fn two_up_rtl_mirrors_left_to_right_and_stays_inside_the_content() {
    // A wide odd last page, and zooms far past the viewport where a row is wider than it. A cover wider than half the
    // widest spread, and the only page as a cover past the viewport, still keep their side of the centre line.
    let wide_last = [LETTER, LETTER, Size::new(1400.0, 600.0)];
    let wide_cover = [Size::new(1400.0, 600.0), LETTER, LETTER];
    let cases: [(&[Size], f64, bool); 9] = [
        (&[LETTER], 6.0, false),
        (&wide_last, 6.0, false),
        (&wide_last, 6.0, true),
        (&wide_last, 0.5, false),
        (&wide_last, 0.5, true),
        (&[LETTER; 5], 0.5, true),
        (&[LETTER; 4], 0.5, true),
        (&wide_cover, 1.0, true),
        (&[LETTER], 3.0, true),
    ];
    for (sizes, scale, cover) in cases {
        let ltr = LayoutOptions { display: PageDisplay::TwoUp, cover, ..LayoutOptions::ACROBAT };
        let rtl = LayoutOptions { rtl: true, ..ltr };
        let left_to_right = place_pages(sizes, scale, viewport(), &ltr, &SPACING);
        let right_to_left = place_pages(sizes, scale, viewport(), &rtl, &SPACING);
        let width = right_to_left.size.width;
        assert_eq!(right_to_left.size, left_to_right.size, "{} pages at {scale}, cover {cover}: same content", sizes.len());
        for (page, (r, l)) in right_to_left.rects.iter().zip(&left_to_right.rects).enumerate() {
            assert!(r.x0 >= 0.0 && r.x1 <= width + 1e-6, "page {page} of {} at {scale}, cover {cover}: {r:?} inside 0..{width}", sizes.len());
            // The mirror image about the content's centre line, on the same row.
            assert!(
                (r.x0 - (width - l.x1)).abs() < 1e-6 && (r.x1 - (width - l.x0)).abs() < 1e-6,
                "page {page} at {scale}, cover {cover}: {r:?} mirrors {l:?}"
            );
            assert_eq!((r.y0, r.y1), (l.y0, l.y1), "page {page} keeps its row");
        }
        for (order, layout) in [("ltr", &left_to_right), ("rtl", &right_to_left)] {
            for (page, rect) in layout.rects.iter().enumerate() {
                assert!(rect.x0 >= 0.0 && rect.x1 <= width + 1e-6, "{order} page {page} at {scale}, cover {cover}: {rect:?} inside 0..{width}");
            }
        }
        if cover {
            // The cover keeps the slot of a spread's second page, clear of the centre line.
            let (centre, gap) = (width / 2.0, SPACING.gap);
            let (r, l) = (right_to_left.rects[0], left_to_right.rects[0]);
            assert!(r.x1 <= centre - gap / 2.0 + 1e-6, "{} pages at {scale}: the rtl cover {r:?} stays left of the centre {centre}", sizes.len());
            assert!(l.x0 >= centre + gap / 2.0 - 1e-6, "{} pages at {scale}: the ltr cover {l:?} stays right of the centre {centre}", sizes.len());
        }
    }
}

// Every zoom the view offers lays out as shown: 6400 % is not cut to a smaller scale.
