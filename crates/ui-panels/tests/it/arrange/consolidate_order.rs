//! Consolidate All to Tabs, with the host's opt-in to pane order.

use craft_behavior::dock::{Arrangement, DocumentGroup, DocumentWindows};
use craft_ui::docking::{ArrangeCommands, ArrangeSpace, Arranged, arrange};
use craft_ui::testing::trial;

use super::AREA;

fn windows(docked: &[&[u32]], floating: &[u32], layout: Option<Arrangement>) -> DocumentWindows<u32> {
    let mut windows = DocumentWindows::default();
    windows.docked = docked.iter().enumerate().map(|(id, tabs)| DocumentGroup::new(id as u64, tabs.to_vec())).collect();
    windows.floating = floating.iter().enumerate().map(|(i, id)| (DocumentGroup::new((i + docked.len()) as u64, vec![*id]), AREA)).collect();
    windows.arrangement = layout;
    windows
}

fn check(mut windows: DocumentWindows<u32>, active: u32, expected: &[u32]) {
    let space = ArrangeSpace::new(AREA, AREA.size() * 0.5, 24.0, Some(active)).consolidate_in_pane_order();
    assert_eq!(arrange(&mut windows, ArrangeCommands::ConsolidateAllToTabs, &space), Arranged::Windows);
    assert!(windows.floating.is_empty());
    assert_eq!(windows.arrangement, None);
    assert_eq!(windows.docked.len(), 1);
    assert_eq!(windows.docked[0].documents, expected);
    assert_eq!(windows.docked[0].shown, Some(active), "the same document remains active where it landed");
}

#[trial]
fn consolidating_leads_with_the_active_pane_and_preserves_each_panes_tabs() {
    let tiled: &[&[u32]] = &[&[1], &[2], &[3], &[4], &[5], &[6]];
    check(windows(tiled, &[], Some(Arrangement::TileAllVertically)), 1, &[1, 2, 3, 4, 5, 6]);
    check(windows(tiled, &[], Some(Arrangement::TileAllVertically)), 4, &[4, 1, 2, 3, 5, 6]);

    let three: &[&[u32]] = &[&[1, 2, 3, 4], &[6], &[5]];
    check(windows(three, &[], Some(Arrangement::ThreeUpVertical)), 3, &[1, 2, 3, 4, 6, 5]);
    check(windows(three, &[], Some(Arrangement::ThreeUpVertical)), 6, &[6, 1, 2, 3, 4, 5]);

    let two: &[&[u32]] = &[&[3, 1, 5, 6], &[2, 4]];
    check(windows(two, &[], Some(Arrangement::TwoUpVertical)), 3, &[3, 1, 5, 6, 2, 4]);
    check(windows(&[&[3, 2, 1]], &[], None), 2, &[3, 2, 1]);
}

#[trial]
fn consolidating_four_and_six_up_walks_down_each_column() {
    // The framework's grid stores panes row by row, with the active pane first only when consolidated.
    let four: &[&[u32]] = &[&[1, 2, 3], &[5], &[6], &[4]];
    check(windows(four, &[], Some(Arrangement::FourUp)), 1, &[1, 2, 3, 6, 5, 4]);
    check(windows(four, &[], Some(Arrangement::FourUp)), 4, &[4, 1, 2, 3, 6, 5]);

    let six: &[&[u32]] = &[&[5], &[4], &[2], &[1], &[3], &[6]];
    check(windows(six, &[], Some(Arrangement::SixUp)), 5, &[5, 1, 4, 3, 2, 6]);
    let six_from_tabs: &[&[u32]] = &[&[1], &[5], &[3], &[6], &[4], &[2]];
    check(windows(six_from_tabs, &[], Some(Arrangement::SixUp)), 1, &[1, 6, 5, 4, 3, 2]);
}

#[trial]
fn tiling_then_consolidating_reads_the_actual_tile_columns() {
    for (docs, active, expected) in [(&[1, 2, 3, 4][..], 1, &[1, 3, 2, 4][..]), (&[1, 2, 3, 4, 5][..], 4, &[4, 1, 2, 5, 3][..])] {
        let mut tiled = windows(&[docs], &[], None);
        let space = ArrangeSpace::new(AREA, AREA.size() * 0.5, 24.0, Some(active));
        assert_eq!(arrange(&mut tiled, ArrangeCommands::Tile, &space), Arranged::Windows);
        assert_eq!(tiled.arrangement, Some(Arrangement::Tile));
        assert_eq!(tiled.docked.len(), docs.len());
        assert!(tiled.docked.iter().zip(docs).all(|(pane, doc)| pane.documents.as_slice() == std::slice::from_ref(doc)));
        check(tiled, active, expected);
    }
}

#[trial]
fn grouped_floating_tabs_and_an_absent_active_pane_keep_ordinary_order() {
    let mut grouped = windows(&[&[1, 2]], &[], None);
    grouped.floating.push((DocumentGroup::new(1, vec![3, 4]), AREA));
    check(grouped, 3, &[1, 2, 3, 4]);

    for active in [None, Some(99)] {
        let mut tiled = windows(&[&[1], &[2], &[3], &[4]], &[], Some(Arrangement::Tile));
        let mut ordinary = tiled.clone();
        let space = ArrangeSpace::new(AREA, AREA.size() * 0.5, 24.0, active);
        arrange(&mut ordinary, ArrangeCommands::ConsolidateAllToTabs, &space);
        arrange(&mut tiled, ArrangeCommands::ConsolidateAllToTabs, &space.consolidate_in_pane_order());
        assert_eq!(tiled, ordinary);
    }
}

#[trial]
fn consolidating_floating_tabs_uses_the_hosts_back_to_front_order() {
    for (stack, active, tabs) in [
        ([2, 3, 4, 5, 6, 1], 1, [1, 2, 3, 4, 5, 6]),
        ([3, 5, 6, 1, 4, 2], 2, [2, 3, 5, 6, 1, 4]),
        ([1, 2, 4, 5, 6, 3], 3, [3, 1, 2, 4, 5, 6]),
        ([2, 3, 4, 6, 5, 1], 1, [1, 2, 3, 4, 6, 5]),
    ] {
        check(windows(&[], &stack, None), active, &tabs);
    }
    let docked: &[&[u32]] = &[&[2, 3, 4, 5, 6]];
    check(windows(docked, &[1], None), 1, &[1, 2, 3, 4, 5, 6]);
    check(windows(docked, &[1], None), 3, &[2, 3, 4, 5, 6, 1]);
}

#[trial]
fn pane_order_opt_in_leaves_tile_and_unmeasured_consolidation_cases_alone() {
    // Custom panes, mixed multi-pane windows and second views keep the existing order.
    check(windows(&[&[1, 2], &[3, 4]], &[], None), 4, &[1, 2, 3, 4]);
    check(windows(&[&[1], &[2]], &[3, 4], Some(Arrangement::TwoUpVertical)), 4, &[1, 2, 3, 4]);
    check(windows(&[&[1, 2, 3]], &[2], None), 2, &[1, 2, 3]);

    let mut windows = windows(&[&[1, 2], &[3]], &[], Some(Arrangement::TwoUpVertical));
    let space = ArrangeSpace::new(AREA, AREA.size() * 0.5, 24.0, Some(3));
    arrange(&mut windows, ArrangeCommands::ConsolidateAllToTabs, &space);
    assert_eq!(windows.docked[0].documents, [1, 2, 3], "hosts without the opt-in keep the existing order");

    let opt_in = space.consolidate_in_pane_order();
    arrange(&mut windows, ArrangeCommands::TileAllVertically, &opt_in);
    let groups: Vec<_> = windows.docked.iter().map(|pane| pane.documents.as_slice()).collect();
    assert_eq!(groups, [&[1][..], &[2], &[3]], "Tile keeps the ordinary order even with the opt-in");
}
