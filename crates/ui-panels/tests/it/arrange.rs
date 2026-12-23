//! Window › Arrange over the document windows.

use craft_behavior::dock::{Arrangement, DocumentGroup, DocumentWindows, arrange_rects};
use craft_ui::docking::{ArrangeCommands, ArrangeSpace, Arranged, arrange, arrange_states};
use craft_ui::testing::trial;
use egui::{Pos2, Rect, Vec2};

const AREA: Rect = Rect { min: Pos2::new(0.0, 40.0), max: Pos2::new(900.0, 640.0) };

pub(crate) mod consolidate_order;
pub(crate) mod n_up_placement;

/// Two documents docked in one group and a third in a floating window.
fn windows() -> DocumentWindows<u32> {
    let mut windows = DocumentWindows::default();
    windows.docked = vec![DocumentGroup::new(0, vec![1, 2])];
    windows.floating = vec![(DocumentGroup::new(1, vec![3]), Rect::from_min_size(Pos2::new(50.0, 80.0), Vec2::new(300.0, 200.0)))];
    windows
}

/// Tile All lays every document out in docked cells of the document area, as Tile does: no document is left in (or
/// moved into) a floating window, each gets its own group, and the cells run across or down the area.
#[trial]
fn tile_all_docks_every_document_in_its_own_cell_of_the_document_area() {
    let space = ArrangeSpace::new(AREA, Vec2::new(400.0, 300.0), 24.0, Some(1));
    for (command, arrangement) in [
        (ArrangeCommands::TileAllVertically, Arrangement::TileAllVertically),
        (ArrangeCommands::TileAllHorizontally, Arrangement::TileAllHorizontally),
    ] {
        let mut windows = windows();
        assert_eq!(arrange(&mut windows, command, &space), Arranged::Windows);
        assert!(windows.floating.is_empty(), "{command:?} leaves no floating window: {:?}", windows.floating);
        let groups: Vec<_> = windows.docked.iter().map(|group| group.documents.clone()).collect();
        assert_eq!(groups, [vec![1], vec![2], vec![3]], "{command:?} gives each document its own docked group");
        assert_eq!(windows.arrangement, Some(arrangement), "{command:?} is the arrangement the document area shows");
        let cells = arrange_rects(arrangement, AREA, groups.len()).expect("Tile All has cells for three documents");
        assert!(cells.iter().all(|cell| AREA.contains_rect(*cell)), "the cells lie in the document area: {cells:?}");
        let across = cells.windows(2).all(|pair| pair[1].left() >= pair[0].right() - 0.5);
        let down = cells.windows(2).all(|pair| pair[1].top() >= pair[0].bottom() - 0.5);
        match arrangement {
            Arrangement::TileAllVertically => assert!(across, "Tile All Vertically puts the cells side by side: {cells:?}"),
            _ => assert!(down, "Tile All Horizontally stacks the cells: {cells:?}"),
        }
    }
}

/// The Arrange commands published as enabled with `documents` documents in `groups` docked groups and `floating`
/// floating document windows.
fn enabled_commands(documents: usize, groups: usize, floating: usize) -> Vec<ArrangeCommands> {
    arrange_states(documents, groups, floating).into_iter().filter(|(_, state)| state.is_enabled()).map(|(command, _)| command).collect()
}

fn all_on(list: &[ArrangeCommands], commands: &[ArrangeCommands], with: &str, state: &[ArrangeCommands]) {
    for command in commands {
        assert!(list.contains(command), "{with}: {command:?} is missing from the enabled list: {state:?}");
    }
}

fn all_off(list: &[ArrangeCommands], commands: &[ArrangeCommands], with: &str, state: &[ArrangeCommands]) {
    for command in commands {
        assert!(!list.contains(command), "{with}: {command:?} is in the enabled list, expected greyed: {state:?}");
    }
}

const THREE_UP: [ArrangeCommands; 3] = [ArrangeCommands::ThreeUpHorizontal, ArrangeCommands::ThreeUpVertical, ArrangeCommands::ThreeUpStacked];
const BIG_UP: [ArrangeCommands; 2] = [ArrangeCommands::FourUp, ArrangeCommands::SixUp];

/// An n-up entry greys while its cells could not be filled: 3-up needs three documents, and 4-up and 6-up are
/// measured greyed at two and three documents and enabled at six.
#[trial]
fn an_n_up_entry_greys_until_its_cells_can_be_filled() {
    let two = enabled_commands(2, 1, 0);
    all_on(&two, &[ArrangeCommands::TwoUpHorizontal, ArrangeCommands::TwoUpVertical], "two documents", &two);
    all_off(&two, &THREE_UP, "two documents", &two);
    all_off(&two, &BIG_UP, "two documents", &two);

    let three = enabled_commands(3, 1, 0);
    all_on(&three, &THREE_UP, "three documents", &three);
    all_off(&three, &BIG_UP, "three documents", &three);

    let six = enabled_commands(6, 1, 0);
    all_on(&six, &BIG_UP, "six documents", &six);
}

/// 4-up and 6-up count document windows, one per document here: four and five documents enable 4-up only, 6-up waits
/// for the sixth.
#[trial]
fn four_and_five_documents_enable_four_up_but_not_six_up() {
    for documents in [4_usize, 5] {
        let state = enabled_commands(documents, 1, 0);
        all_on(&state, &[ArrangeCommands::FourUp], &format!("{documents} documents"), &state);
        all_off(&state, &[ArrangeCommands::SixUp], &format!("{documents} documents"), &state);
    }
}

/// Consolidate All to Tabs and every Match entry work from one document (Match Rotation then changes nothing,
/// photocraft#19791); Cascade waits for a floating document window.
#[trial]
fn one_tabbed_document_greys_only_cascade() {
    let one = enabled_commands(1, 1, 0);
    all_on(
        &one,
        &[
            ArrangeCommands::ConsolidateAllToTabs,
            ArrangeCommands::MatchZoom,
            ArrangeCommands::MatchLocation,
            ArrangeCommands::MatchRotation,
            ArrangeCommands::MatchAll,
        ],
        "one tabbed document",
        &one,
    );
    all_off(&one, &[ArrangeCommands::Cascade], "one tabbed document", &one);

    let floated = enabled_commands(1, 0, 1);
    all_on(&floated, &[ArrangeCommands::Cascade, ArrangeCommands::ConsolidateAllToTabs], "one floating document window", &floated);
    // Consolidate All to Tabs puts that window back into the one tab group, and Cascade goes grey again.
    let consolidated = enabled_commands(1, 1, 0);
    all_off(&consolidated, &[ArrangeCommands::Cascade], "after Consolidate All to Tabs", &consolidated);
}

/// The window entries keep their own rules: with no document every entry is greyed, and Float in Window waits for a
/// docked document while Tile, Tile All, Float All and New Window work from one document on.
#[trial]
fn the_window_entries_keep_their_own_rules() {
    assert!(enabled_commands(0, 0, 0).is_empty(), "with no document every Arrange entry is greyed");
    let docked = enabled_commands(1, 1, 0);
    all_on(
        &docked,
        &[
            ArrangeCommands::FloatInWindow,
            ArrangeCommands::FloatAllInWindows,
            ArrangeCommands::Tile,
            ArrangeCommands::TileAllVertically,
            ArrangeCommands::NewWindowForDocument,
        ],
        "one tabbed document",
        &docked,
    );
    let floating = enabled_commands(2, 0, 2);
    all_off(&floating, &[ArrangeCommands::FloatInWindow], "every document in a floating window", &floating);
    all_on(&floating, &[ArrangeCommands::Cascade, ArrangeCommands::FloatAllInWindows], "every document in a floating window", &floating);
}

fn n_up(windows: &mut DocumentWindows<u32>, command: ArrangeCommands, active: u32) {
    let space = ArrangeSpace::new(AREA, Vec2::new(400.0, 300.0), 24.0, Some(active)).n_up_in_pane_order();
    assert_eq!(arrange(windows, command, &space), Arranged::Windows);
}

fn document_groups(windows: &DocumentWindows<u32>) -> Vec<&[u32]> {
    windows.docked.iter().map(|group| group.documents.as_slice()).collect()
}

#[trial]
fn n_up_splits_the_last_non_active_tabs_and_uses_column_slots() {
    let mut windows = DocumentWindows::default();
    windows.docked = vec![DocumentGroup::new(0, vec![1, 2, 3, 4, 5, 6])];
    let mut six = windows.clone();
    n_up(&mut six, ArrangeCommands::SixUp, 1);
    assert_eq!(document_groups(&six), [&[1][..], &[5], &[3], &[6], &[4], &[2]]);

    n_up(&mut windows, ArrangeCommands::FourUp, 1);
    assert_eq!(document_groups(&windows), [&[1, 2, 3][..], &[5], &[6], &[4]]);
    assert_eq!(windows.docked[0].shown, Some(1));

    n_up(&mut windows, ArrangeCommands::ThreeUpVertical, 1);
    assert_eq!(document_groups(&windows), [&[1, 2, 3, 4][..], &[6], &[5]]);
    assert_eq!(windows.docked[0].shown, Some(1));
}

#[trial]
fn n_up_keeps_panes_when_counts_match_and_merges_into_the_active_pane() {
    let mut windows = DocumentWindows::default();
    windows.docked = (1..=6).map(|doc| DocumentGroup::new(u64::from(doc), vec![doc])).collect();
    windows.arrangement = Some(Arrangement::TileAllVertically);
    n_up(&mut windows, ArrangeCommands::ThreeUpVertical, 4);
    assert_eq!(document_groups(&windows), [&[4, 3, 5, 6][..], &[1], &[2]]);
    assert_eq!(windows.docked[0].id, 4);

    // As many panes as the layout needs: 2-up Vertical to 2-up Horizontal keeps every pane and tab, even with the
    // active document in the second pane.
    let mut two = DocumentWindows::default();
    two.docked = vec![DocumentGroup::new(0, vec![4, 2, 3, 5, 6]), DocumentGroup::new(1, vec![1])];
    two.arrangement = Some(Arrangement::TwoUpVertical);
    let panes = two.docked.clone();
    n_up(&mut two, ArrangeCommands::TwoUpHorizontal, 1);
    assert_eq!(two.docked, panes);
    assert_eq!(two.arrangement, Some(Arrangement::TwoUpHorizontal));
}

/// 3-up Horizontal from split panes keeps them as 3-up Vertical does (storytold/photocraft#28394).
#[trial]
fn three_up_horizontal_keeps_split_panes() {
    let mut two = DocumentWindows::default();
    two.docked = vec![DocumentGroup::new(0, vec![1, 3, 4, 5, 6]), DocumentGroup::new(1, vec![2])];
    two.arrangement = Some(Arrangement::TwoUpVertical);
    n_up(&mut two, ArrangeCommands::ThreeUpHorizontal, 1);
    assert_eq!(document_groups(&two), [&[1, 3, 4, 5][..], &[2], &[6]]);

    let mut six = DocumentWindows::default();
    six.docked = (1..=6).map(|doc| DocumentGroup::new(u64::from(doc), vec![doc])).collect();
    six.arrangement = Some(Arrangement::TileAllVertically);
    n_up(&mut six, ArrangeCommands::ThreeUpHorizontal, 4);
    assert_eq!(document_groups(&six), [&[4, 3, 5, 6][..], &[1], &[2]]);
    assert_eq!(six.docked[0].shown, Some(4));
}

/// 3-up Stacked was not measured from split panes, so it keeps joining and cutting the documents into even runs there,
/// with the host's opt-in too.
#[trial]
fn three_up_stacked_from_split_panes_keeps_the_even_runs() {
    let mut split = DocumentWindows::default();
    split.docked = (1..=6).map(|doc| DocumentGroup::new(u64::from(doc), vec![doc])).collect();
    split.arrangement = Some(Arrangement::TileAllVertically);
    let mut legacy = split.clone();
    let space = ArrangeSpace::new(AREA, Vec2::new(400.0, 300.0), 24.0, Some(4));
    arrange(&mut legacy, ArrangeCommands::ThreeUpStacked, &space);
    n_up(&mut split, ArrangeCommands::ThreeUpStacked, 4);
    assert_eq!(split, legacy);
}

#[trial]
fn n_up_splits_from_the_last_eligible_pane_and_keeps_the_active_tab() {
    let mut windows = DocumentWindows::default();
    windows.docked = vec![DocumentGroup::new(0, vec![3, 1, 5, 6]), DocumentGroup::new(1, vec![2, 4])];
    windows.docked[1].shown = Some(4);
    windows.arrangement = Some(Arrangement::TwoUpVertical);
    n_up(&mut windows, ArrangeCommands::ThreeUpVertical, 3);
    assert_eq!(document_groups(&windows), [&[3, 1, 5, 6][..], &[2], &[4]]);
    assert_eq!(windows.docked[1].shown, Some(2));

    n_up(&mut windows, ArrangeCommands::FourUp, 4);
    assert_eq!(document_groups(&windows), [&[3, 1, 5][..], &[4], &[2], &[6]]);
    assert_eq!(windows.docked[2].shown, Some(2));
}

#[trial]
fn n_up_reads_floating_windows_after_docked_panes_and_preserves_custom_split_fallback() {
    let mut floating = DocumentWindows::default();
    floating.docked = vec![DocumentGroup::new(0, vec![2, 3, 4, 5, 6])];
    floating.floating = vec![(DocumentGroup::new(1, vec![1]), AREA)];
    n_up(&mut floating, ArrangeCommands::ThreeUpVertical, 1);
    assert_eq!(document_groups(&floating), [&[2, 3, 4, 5][..], &[1], &[6]]);
    assert_eq!(floating.docked[1].shown, Some(1));

    let mut custom = DocumentWindows::default();
    custom.docked = vec![DocumentGroup::new(0, vec![1, 3, 5]), DocumentGroup::new(1, vec![2, 4, 6])];
    let mut legacy = custom.clone();
    let command = ArrangeCommands::ThreeUpVertical;
    let space = ArrangeSpace::new(AREA, Vec2::new(400.0, 300.0), 24.0, Some(3));
    arrange(&mut legacy, command, &space);
    n_up(&mut custom, command, 3);
    assert_eq!(custom, legacy);
}
