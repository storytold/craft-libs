use crate::imposition::{
    Binding, BookletSheet, Face, ImposeError, MAX_IMPOSED_PAGES, Params, Spread, Style, booklet_sheets, creep_shift, cut_stack_position,
    drop_blank_sheets, impose,
};
use craft_ui::testing::trial;

#[trial]
fn booklet_keeps_padding_on_its_own_side_and_mirrors_right_binding() {
    let map = |pages: &[usize], sheet: BookletSheet| [sheet.front, sheet.back].map(|slots| slots.map(|slot| slot.map(|i| pages[i])));
    // A nonconsecutive selection containing a repeated page.
    let pages = [7, 4, 9, 4, 2];
    let left: Vec<_> = booklet_sheets(pages.len(), Binding::Left).map(|s| map(&pages, s)).collect();
    assert_eq!(left, [[[None, Some(7)], [Some(4), None]], [[None, Some(9)], [Some(4), Some(2)]]]);
    let right: Vec<_> = booklet_sheets(pages.len(), Binding::Right).map(|s| map(&pages, s)).collect();
    assert_eq!(right, [[[Some(7), None], [None, Some(4)]], [[Some(9), None], [Some(2), Some(4)]]]);
    assert_eq!(booklet_sheets(0, Binding::Left).len(), 0);
    let first = booklet_sheets(usize::MAX, Binding::Left).next().unwrap();
    assert_eq!(first.front, [None, Some(0)]);
    assert_eq!(first.back, [Some(1), Some(usize::MAX - 1)]);
}

#[trial]
fn cut_stack_restores_reading_order_without_filling_empty_cells() {
    let row = |sheet| [0, 1, 2, 3].map(|cell| cut_stack_position(10, 4, sheet, cell));
    assert_eq!(row(0), [Some(0), Some(3), Some(6), Some(9)]);
    assert_eq!(row(1), [Some(1), Some(4), Some(7), None]);
    assert_eq!(row(2), [Some(2), Some(5), Some(8), None]);
    assert_eq!(row(3), [None; 4]);
    assert_eq!(cut_stack_position(0, 4, 0, 0), None);
    assert_eq!(cut_stack_position(10, 0, 0, 0), None);
    assert_eq!(cut_stack_position(10, 4, 0, 4), None);
    assert_eq!(cut_stack_position(usize::MAX, usize::MAX - 1, 1, usize::MAX - 2), None);
}

#[trial]
fn reading_the_folded_booklet_or_cut_piles_recovers_the_selection() {
    for count in 0..=128 {
        let expected: Vec<_> = (0..count).collect();
        for binding in [Binding::Left, Binding::Right] {
            let sheets: Vec<_> = booklet_sheets(count, binding).collect();
            let (left, right) = if binding == Binding::Left { (0, 1) } else { (1, 0) };
            let first_half = sheets.iter().flat_map(|sheet| [sheet.front[right], sheet.back[left]]);
            let second_half = sheets.iter().rev().flat_map(|sheet| [sheet.back[right], sheet.front[left]]);
            assert_eq!(first_half.chain(second_half).flatten().collect::<Vec<_>>(), expected);
        }
        for cells in [1, 2, 3, 4, 6, 9, 16] {
            let piles = (0..cells).flat_map(|cell| (0..count.div_ceil(cells)).filter_map(move |sheet| cut_stack_position(count, cells, sheet, cell)));
            assert_eq!(piles.collect::<Vec<_>>(), expected);
        }
    }
}

/// What a reader sees turning through the finished job: each signature folded down the middle and
/// laid after the one before it, or the one-sided spreads in turn.
fn read_back(spreads: &[Spread], binding: Binding) -> Vec<Option<usize>> {
    let (near, far) = if binding == Binding::Left { (0, 1) } else { (1, 0) };
    let mut pages = Vec::new();
    for signature in spreads.chunk_by(|a, b| a.face.is_some() && a.signature == b.signature) {
        if signature[0].face.is_none() {
            let row = signature[0].cells.iter().copied();
            if binding == Binding::Left {
                pages.extend(row);
            } else {
                pages.extend(row.rev());
            }
            continue;
        }
        let sheets: Vec<_> = signature.chunks(2).collect();
        for (at, sheet) in sheets.iter().enumerate() {
            assert_eq!((sheet[0].sheet, sheet[1].sheet), (at, at));
            assert_eq!((sheet[0].face, sheet[1].face), (Some(Face::Front), Some(Face::Back)));
        }
        // The far leaf of each sheet, from the outside in, and then the near leaves back out.
        pages.extend(sheets.iter().flat_map(|sheet| [sheet[0].cells[far], sheet[1].cells[near]]));
        pages.extend(sheets.iter().rev().flat_map(|sheet| [sheet[1].cells[far], sheet[0].cells[near]]));
    }
    pages
}

#[trial]
fn every_style_reads_back_in_order_with_blanks_only_at_the_end() {
    let folded = [4, 8, 12, 16, 1024].map(|size| (Style::PerfectBound, size, size));
    let others = [(Style::SaddleStitch, 4), (Style::TwoUpConsecutive, 2), (Style::ThreeUpConsecutive, 3), (Style::FourUpConsecutive, 4)];
    for (style, size, fill) in others.map(|(style, fill)| (style, 16, fill)).into_iter().chain(folded) {
        for count in 1..=70 {
            for binding in [Binding::Left, Binding::Right] {
                let spreads = impose(count, &Params::new(style).binding(binding).signature_size(size)).unwrap();
                assert!(spreads.iter().all(|s| s.cells.len() == style.pages_per_spread()));
                let expected: Vec<_> = (0..count.next_multiple_of(fill)).map(|p| (p < count).then_some(p)).collect();
                assert_eq!(read_back(&spreads, binding), expected, "{style:?} {binding:?} {size} {count}");
            }
        }
    }
}

#[trial]
fn saddle_stitch_spreads_are_the_faces_of_the_booklet_sheets() {
    for count in [1, 4, 5, 8, 9] {
        for binding in [Binding::Left, Binding::Right] {
            let spreads = impose(count, &Params::new(Style::SaddleStitch).binding(binding)).unwrap();
            let faces: Vec<_> = booklet_sheets(count, binding).flat_map(|sheet| [sheet.front.to_vec(), sheet.back.to_vec()]).collect();
            assert_eq!(spreads.into_iter().map(|s| s.cells).collect::<Vec<_>>(), faces);
        }
    }
}

#[trial]
fn dropping_blank_sheets_keeps_both_faces_of_a_sheet_with_a_page() {
    // Ten pages in signatures of 8: the last signature's outer sheet has pages, its inner one none.
    let spreads = impose(10, &Params::new(Style::PerfectBound).signature_size(8)).unwrap();
    let kept = drop_blank_sheets(spreads.clone());
    assert_eq!(kept, spreads[..6]);
    // One page: the outer sheet's back is blank and stays.
    let one = drop_blank_sheets(impose(1, &Params::new(Style::PerfectBound).signature_size(8)).unwrap());
    assert_eq!(one.iter().map(|s| s.cells.clone()).collect::<Vec<_>>(), [[None, Some(0)], [None, None]]);
    let rows = impose(5, &Params::new(Style::FourUpConsecutive)).unwrap();
    assert_eq!(drop_blank_sheets(rows.clone()), rows);
}

#[trial]
fn creep_moves_inner_sheets_in_or_outer_sheets_out() {
    let shifts = |creep| [0, 1, 2, 3].map(|sheet| creep_shift(creep, 4, sheet).unwrap());
    let near = |a: [f64; 4], b: [f64; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9);
    assert!(near(shifts(-24.0), [0.0, 4.0, 8.0, 12.0]));
    assert!(near(shifts(24.0), [-12.0, -8.0, -4.0, 0.0]));
    assert_eq!(creep_shift(-24.0, 1, 0), Ok(0.0));
    assert_eq!(creep_shift(24.0, 1, 0), Ok(0.0));
}

#[trial]
fn imposition_refuses_hostile_input() {
    for style in [Style::SaddleStitch, Style::PerfectBound, Style::TwoUpConsecutive, Style::ThreeUpConsecutive, Style::FourUpConsecutive] {
        assert_eq!(impose(0, &Params::new(style)), Err(ImposeError::NoPages));
        for count in [MAX_IMPOSED_PAGES + 1, usize::MAX] {
            assert_eq!(impose(count, &Params::new(style)), Err(ImposeError::TooManyPages));
        }
    }
    for size in [0, 2, 6, 1028, usize::MAX - 3, usize::MAX] {
        assert_eq!(impose(20, &Params::new(Style::PerfectBound).signature_size(size)), Err(ImposeError::SignatureSize));
    }
    for creep in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(creep_shift(creep, 4, 1), Err(ImposeError::Creep));
    }
    for (sheets, sheet) in [(0, 0), (4, 4), (4, usize::MAX)] {
        assert_eq!(creep_shift(-24.0, sheets, sheet), Err(ImposeError::Sheet));
    }
    assert!(creep_shift(-f64::MAX, usize::MAX, usize::MAX - 1).unwrap().is_finite());
}
