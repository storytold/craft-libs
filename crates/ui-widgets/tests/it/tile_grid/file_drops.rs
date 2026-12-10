//! OS files hovering over a tile grid in a short view: the gap under the still pointer, and the rows' scroll.

use craft_behavior::keyed;
use craft_ui::contract::{DropKind, DropPlace, OsFiles, PendingDrop, Role, ShowCollection as _};
use craft_ui::testing::layout::in_region;
use craft_ui::testing::{Frames, pointer, trial};
use craft_ui::tile_grid::{ColumnRule, Tile, TileGrid};
use egui::{Pos2, Rect, Ui, Vec2};
use std::cell::RefCell;

/// The gap a pending OS file drop names.
fn gap(pending: &Option<PendingDrop<usize>>) -> Option<usize> {
    match pending {
        Some(PendingDrop::Drop(craft_ui::contract::DropAt::Gap { insert, .. })) => Some(*insert),
        _ => None,
    }
}

/// Hovering files from the operating system over the top half of the second tile of a three-tile grid, in a view
/// two tiles tall, scrolls nothing while the pointer is still: the gap under the pointer stays where it was.
#[trial]
fn hovering_os_files_over_a_short_grid_keeps_the_gap_under_the_still_pointer() {
    let keys: Vec<usize> = (0..3).collect();
    let source = keyed(&keys, |key| *key);
    let gaps = RefCell::new(Vec::new());
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(300.0, 500.0)), |ui| {
            let out = TileGrid::new("Pages")
                .max_rows(2)
                .column_rule(ColumnRule::Exactly(1))
                .takes_drop(DropKind::new(DropPlace::Between, |_: &OsFiles, _| true))
                .show_items(ui, &source, &mut |key, _| Tile::new(format!("Tile {key}")));
            gaps.borrow_mut().push(gap(&out.response.pending_drop));
        });
    };
    frames.idle(3, &mut show);
    let tree = frames.tree();
    let second = tree
        .with_role(Role::LIST_ITEM)
        .into_iter()
        .find(|key| tree.name_of(*key) == Some("Tile 1"))
        .and_then(|key| tree.bounds_of(key))
        .expect("the second tile shows");
    let at = second.center() - Vec2::new(0.0, second.height() * 0.25);
    frames.hover_files(&["a.pdf"]);
    frames.frame(vec![pointer::moved(at)], &mut show);
    gaps.borrow_mut().clear();
    let mut tops = Vec::new();
    for _ in 0..30 {
        frames.idle(1, &mut show);
        let tree = frames.tree();
        tops.push(
            tree.with_role(Role::LIST_ITEM)
                .into_iter()
                .find(|key| tree.name_of(*key) == Some("Tile 1"))
                .and_then(|key| tree.bounds_of(key))
                .expect("the second tile stays shown")
                .top(),
        );
    }
    let gaps = gaps.borrow();
    assert!(gaps.first().is_some_and(Option::is_some), "the files hover a gap: {gaps:?}");
    assert!(gaps.iter().all(|seen| *seen == gaps[0]), "the gap under the still pointer changes as the rows scroll: {gaps:?}");
    assert!(tops.windows(2).all(|pair| (pair[0] - pair[1]).abs() < 0.5), "the rows scroll under the still pointer: {tops:?}");
}
