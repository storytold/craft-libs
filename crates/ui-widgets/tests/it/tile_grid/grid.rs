//! The tile grid's layout: justified rows fill the width with whole cards (picture and what the tile adds around it);
//! a bound zoom that keeps the tile under the pointer in place; a drag whose tiles leave; insert gaps by display
//! position.

use craft_behavior::{Selection, keyed};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, CollectionEvent, Props as _, ReorderRule, Show as _, ShowCollection as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::list::{ThumbAspect, ToggleState};
use craft_ui::runtime::env::{Direction, Env, Label, Scale};
use craft_ui::testing::{Fixture, Target, pointer};
use craft_ui::tile_grid::{
    Around, ArrangeSpacing, CaptionPlace, ColumnRule, GridEvent, GridZoom, GroupHeads, HeaderScroll, PictureEdge, TailRow, Tile, TileGrid,
    TileGridOutput, TileGroup, TileZoom, Tiling, ZoomStep, arrange,
};
use egui::{Key, Modifiers, Pos2, Rect, Vec2};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

#[craft_ui::testing::trial]
fn a_marquee_selects_the_tiles_it_sweeps() {
    let selection = Rc::new(RefCell::new(craft_behavior::Selection::<usize>::default()));
    let held = selection.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key);
        let mut selected = held.borrow_mut();
        let _ = TileGrid::new("Library")
            .marquee(true)
            .selection(Bind::bound(&mut *selected))
            .show_items(ui, &source, &mut |key, _| Tile::new(format!("Tile {key}")));
    });
    fixture.room(Vec2::new(600.0, 400.0)).settle();
    let first = fixture.by_label("Tile 0").expect("first tile").rect;
    let second = fixture.by_label("Tile 1").expect("second tile").rect;
    let from = first.left_top() - Vec2::splat(2.0);
    fixture.drag_at(from, second.center() - from).settle();
    let selected = selection.borrow();
    assert!(selected.items.contains(&0) && selected.items.contains(&1));
    assert!(!selected.items.contains(&2));
}

/// A marquee held over the tiles shows its rectangle: a shape spans the swept rectangle, which no tile does.
#[craft_ui::testing::trial]
fn a_held_marquee_draws_its_rectangle_over_the_tiles() {
    let selection = Rc::new(RefCell::new(craft_behavior::Selection::<usize>::default()));
    let held = selection.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key);
        let mut selected = held.borrow_mut();
        let _ = TileGrid::new("Library")
            .marquee(true)
            .selection(Bind::bound(&mut *selected))
            .show_items(ui, &source, &mut |key, _| Tile::new(format!("Tile {key}")));
    });
    fixture.room(Vec2::new(600.0, 400.0)).settle();
    let first = fixture.by_label("Tile 0").expect("first tile").rect;
    let second = fixture.by_label("Tile 1").expect("second tile").rect;
    let from = first.left_top() - Vec2::splat(2.0);
    let to = second.center() + Vec2::new(3.3, 2.7);
    let swept = Rect::from_two_pos(from, to);
    let mut drawn = false;
    fixture.drag_at_pausing(from, to - from, |fixture| {
        fixture.frame(Vec::new());
        drawn = fixture.shape_bounds().iter().any(|bounds| bounds.expand(3.0).contains_rect(swept) && swept.expand(3.0).contains_rect(*bounds));
    });
    assert!(drawn, "no shape spans the held marquee's rectangle");
}

#[craft_ui::testing::trial]
fn escape_mid_drag_puts_the_thumbnail_slider_back() {
    let value = Rc::new(Cell::new(1.0));
    let cancelled = Rc::new(Cell::new(false));
    let held = value.clone();
    let seen = cancelled.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut current = held.get();
        let out = craft_ui::tile_grid::ThumbnailSlider::new("Size", Bind::bound(&mut current), TileZoom::Ladder).show(ui);
        seen.set(seen.get() || out.events.iter().any(|event| matches!(event, craft_behavior::EditEvent::Cancel { .. })));
        held.set(current);
    });
    fixture.settle();
    let slider = fixture.by_role(craft_ui::contract::Role::SLIDER).first().expect("slider").rect;
    let from = slider.center();
    let to = egui::pos2(slider.right() - slider.width() * 0.1, from.y);
    fixture.frame(vec![pointer::moved(from)]);
    fixture.frame(vec![pointer::press(from)]);
    fixture.frame(vec![pointer::moved(to)]);
    assert_ne!(value.get(), 1.0, "the drag changes the value before cancellation");
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.frame(vec![pointer::release(to)]).settle();
    assert_eq!(value.get(), 1.0, "Escape restores the starting value");
    assert!(cancelled.get(), "the edit reports cancellation");
}

/// With a given value the host writes only at the commit, the slider shows the drag's latest value while the press is
/// held: the in-flight value is the gesture's, not the host's.
#[craft_ui::testing::trial]
fn a_given_thumbnail_slider_shows_its_drag_value_while_held() {
    let committed = Rc::new(Cell::new(1.0));
    let held = committed.clone();
    let mut fixture = Fixture::new(move |ui| {
        let out = craft_ui::tile_grid::ThumbnailSlider::new("Size", Bind::given(held.get()), TileZoom::Ladder).show(ui);
        for event in &out.events {
            if let craft_behavior::EditEvent::Commit { after, .. } = event {
                held.set(*after);
            }
        }
    });
    fixture.settle();
    let slider = *fixture.by_role(craft_ui::contract::Role::SLIDER).first().expect("slider");
    let before = fixture.tree().value_of(slider.node).map(str::to_owned);
    let from = slider.rect.center();
    let to = egui::pos2(slider.rect.right() - slider.rect.width() * 0.1, from.y);
    fixture.frame(vec![pointer::moved(from)]);
    fixture.frame(vec![pointer::press(from)]);
    fixture.frame(vec![pointer::moved(to)]);
    fixture.idle(2);
    let during = fixture.tree().value_of(slider.node).map(str::to_owned);
    assert_eq!(committed.get(), 1.0, "nothing is committed while the press is held");
    assert_ne!(during, before, "the held slider shows the drag's value");
    fixture.frame(vec![pointer::release(to)]).settle();
    assert_ne!(committed.get(), 1.0, "the release commits the dragged value");
    assert_eq!(fixture.tree().value_of(slider.node).map(str::to_owned), during, "the committed value is the one shown");
}

const WIDTH: f32 = 400.0;
const ROW: f32 = 100.0;
const GAP: f32 = 8.0;
const INSET: f32 = 4.0;
const HEADER: f32 = 30.0;
const EPS: f32 = 0.01;

/// The cap counts complete visual rows, including their measured captions, and keeps the remaining tiles reachable
/// through the collection's scroll owner. Counting item indices instead clips the second row in multiple columns.
#[craft_ui::testing::trial]
fn a_tile_grid_caps_visual_rows_and_scrolls_to_later_tiles() {
    use craft_ui::contract::Sizing;
    let reveal = Rc::new(Cell::new(None));
    let requested = reveal.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys: Vec<usize> = (0..12).collect();
        let source = keyed(&keys, |key| *key);
        let grid = TileGrid::new("Library").sizing(Sizing::Content).column_rule(ColumnRule::Exactly(2)).zoom(GridZoom::Fixed(0.25)).max_rows(2);
        let grid = if let Some(key) = requested.get() { grid.reveal(key) } else { grid };
        let _ = grid.show_items(ui, &source, &mut |key, _| Tile::new(format!("Tile {key}")));
        Button::new("After grid").show(ui);
    });
    fixture.room(Vec2::new(500.0, 900.0)).settle();
    let first = fixture.by_label("Tile 0").expect("first row").rect;
    let second = fixture.by_label("Tile 3").expect("second row").rect;
    let after = fixture.by_label("After grid").expect("following control").rect;
    assert!(second.top() > first.top() && second.bottom() <= after.top(), "two whole rows precede the next control");
    assert!(fixture.by_label("Tile 11").is_none(), "later rows are outside the capped viewport");
    reveal.set(Some(11));
    fixture.settle();
    let last = fixture.by_label("Tile 11").expect("revealed last row").rect;
    assert!(last.bottom() <= after.top(), "the grid scrolls the revealed row into its capped viewport");
}

/// Pointer and keyboard requests for a group share the collection's held request, so a host can keep building the
/// menu after the triggering event has gone, and forget its group when the menu closes.
#[craft_ui::testing::trial]
fn a_group_menu_keeps_its_key_until_the_menu_closes() {
    use craft_ui::contract::{Entry, Role};
    use craft_ui::menu::Menu;
    let request = Rc::new(Cell::new(None));
    let held = request.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0usize, 1];
        let source = keyed(&keys, |key| *key);
        let groups = [TileGroup::new(100, 0, 2, "Album")];
        let out = TileGrid::new("Library").groups(&groups).show_items(ui, &source, &mut |key, _| Tile::new(format!("Tile {key}")));
        held.set(out.response.menu.as_ref().map(|request| request.key));
        if out.response.menu.is_some() {
            Menu::context("Group", &out.response.response).pick(ui, &[Entry::new("inspect".to_owned(), "Inspect group")]);
        }
    });
    fixture.room(Vec2::new(500.0, 500.0)).settle();
    let header = fixture.by_label("Album").expect("group header");
    assert_eq!(fixture.tree().level_of(header.node), Some(0), "a group header is a top-level heading, 0 as AccessKit counts");
    fixture.frame(vec![pointer::moved(header.center()), pointer::secondary(header.center(), true)]);
    fixture.frame(vec![pointer::secondary(header.center(), false)]).settle();
    assert_eq!(request.get(), Some(100), "the held request names the group key");
    assert!(!fixture.by_role(Role::MENU).is_empty(), "the request opens the real context menu");
    fixture.idle(3);
    assert_eq!(request.get(), Some(100), "later passes retain the group while the menu is open");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(fixture.by_role(Role::MENU).is_empty() && request.get().is_none(), "closing the menu clears the held group");
    fixture.click(&header).key(Key::F10, Modifiers::SHIFT).settle();
    assert_eq!(request.get(), Some(100), "keyboard requests use the same lifecycle");
}

/// The grid reports where each header in view lies, so a menu the app opens for a group without a gesture can hang from
/// it: each header sits above its group's first tile and below the tiles of the group before it.
#[craft_ui::testing::trial]
fn the_output_names_each_shown_header_and_its_rect() {
    let headers = Rc::new(RefCell::new(Vec::new()));
    let held = headers.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0usize, 1, 2, 3];
        let source = keyed(&keys, |key: &usize| *key);
        let groups = [TileGroup::new(100, 0, 2, "Morning"), TileGroup::new(101, 2, 2, "Evening")];
        let out = TileGrid::new("Library")
            .column_rule(ColumnRule::Exactly(1))
            .groups(&groups)
            .show_items(ui, &source, &mut |key, _| Tile::new(format!("Tile {key}")));
        *held.borrow_mut() = out.headers;
    });
    fixture.room(Vec2::new(300.0, 2000.0)).settle();
    let tile = |key: usize| fixture.by_label(&format!("Tile {key}")).expect("tile shown").rect;
    let headers = headers.borrow().clone();
    assert_eq!(headers.iter().map(|(group, _)| *group).collect::<Vec<_>>(), vec![0, 1], "both headers are in view");
    let evening = headers[1].1;
    assert!(evening.bottom() <= tile(2).top() + EPS && evening.top() >= tile(1).bottom() - EPS, "{evening:?} lies between its groups");
    assert!(headers[0].1.bottom() <= tile(0).top() + EPS, "the first header lies above the first tile");
}

/// Scrolled to the end of a long group, its header stays pinned at the top of the view, unless the headers scroll with
/// their tiles, when it has left the view with the first tiles.
#[craft_ui::testing::trial]
fn a_header_that_scrolls_with_its_tiles_leaves_the_view() {
    let shown = |scroll: HeaderScroll| {
        let headers = Rc::new(RefCell::new(Vec::new()));
        let held = headers.clone();
        let mut fixture = Fixture::new(move |ui| {
            let keys: Vec<usize> = (0..12).collect();
            let source = keyed(&keys, |key: &usize| *key);
            let groups = [TileGroup::new(100, 0, 12, "Morning")];
            let out = TileGrid::new("Library").column_rule(ColumnRule::Exactly(1)).groups(&groups).header_scroll(scroll).reveal(11).show_items(
                ui,
                &source,
                &mut |key, _| Tile::new(format!("Tile {key}")),
            );
            *held.borrow_mut() = out.headers;
        });
        fixture.room(Vec2::new(200.0, 300.0)).settle();
        assert!(fixture.by_label("Tile 0").is_none_or(|tile| tile.rect.bottom() <= 0.0), "the grid scrolled past the first tile");
        let groups: Vec<usize> = headers.borrow().iter().map(|(group, _)| *group).collect();
        groups
    };
    assert_eq!(shown(HeaderScroll::Pinned), vec![0], "a pinned header stays in view");
    assert!(shown(HeaderScroll::WithTiles).is_empty(), "a header that scrolls with its tiles leaves the view");
}

/// The title edit goes through the section's F2 path and the real text field; rejected drafts never reach the host.
#[craft_ui::testing::trial]
fn a_renamed_group_header_reports_its_title_once() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let held = events.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0usize, 1];
        let source = keyed(&keys, |key: &usize| *key);
        let groups = [TileGroup::new(100, 0, 2, "Album")];
        let out =
            TileGrid::new("Library").groups(&groups).can_rename_groups().show_items(ui, &source, &mut |key, _| Tile::new(format!("Tile {key}")));
        if !out.events.is_empty() {
            craft_ui::runtime::frame::discard_pass(ui.ctx(), "show the host after a group edit");
        }
        held.borrow_mut().extend(out.events);
    });
    fixture.room(Vec2::new(600.0, 400.0));
    fixture.settle();
    let header = fixture.by_label("Album").expect("titled heading");
    fixture.click(&header).key(Key::F2, Modifiers::NONE).settle();
    let title = "Edited album";
    fixture.type_text(&format!("  {title}  ")).key(Key::Enter, Modifiers::NONE).settle();
    let committed = || {
        events
            .borrow()
            .iter()
            .filter_map(|event| match event {
                GridEvent::GroupRenamed { group, title, .. } => Some((*group, title.clone())),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(committed(), vec![(0, title.to_owned())], "trimmed commit reports once across the frame's passes");
    for (draft, end) in [("Cancelled", Key::Escape), ("   ", Key::Enter), ("Album", Key::Enter)] {
        fixture.key(Key::F2, Modifiers::NONE).settle();
        fixture.type_text(draft).key(end, Modifiers::NONE).settle();
        assert_eq!(committed().len(), 1, "a cancelled, empty or unchanged draft reports nothing");
    }
    fixture.idle(40);
    fixture.click(&header).click(&header).settle();
    fixture.type_text("Double click title");
    let tile = fixture.by_label("Tile 0").expect("tile beside the editor");
    fixture.click(&tile).settle();
    assert_eq!(committed().len(), 2, "double click uses the same lifecycle and blur commits once");
}

/// Only this grid's header drag may land in its group gaps; clicks, a return to the original gap and Escape are quiet.
#[craft_ui::testing::trial]
fn a_dragged_group_header_reports_its_move_once() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let held = events.clone();
    let mut fixture = Fixture::new(move |ui| {
        for name in ["Library", "Other library"] {
            let keys = [0usize, 1, 2];
            let source = keyed(&keys, |key: &usize| *key);
            let groups = [
                TileGroup::new(100, 0, 1, format!("{name} first")),
                TileGroup::new(101, 1, 1, format!("{name} second")),
                TileGroup::new(102, 2, 1, format!("{name} third")),
            ];
            let out = TileGrid::new(name).id_salt(name).groups(&groups).can_move_groups().zoom(GridZoom::Fixed(0.25)).max_rows(20).show_items(
                ui,
                &source,
                &mut |key, _| Tile::new(format!("{name} tile {key}")),
            );
            if !out.events.is_empty() {
                craft_ui::runtime::frame::discard_pass(ui.ctx(), "show a group move");
            }
            held.borrow_mut().extend(out.events.into_iter().filter(|event| matches!(event, GridEvent::GroupMoved { .. })));
        }
    });
    fixture.room(Vec2::new(600.0, 1000.0));
    fixture.settle();
    let first = fixture.by_label("Library first").expect("first header").rect;
    let third = fixture.by_label("Library third").expect("third header").rect;
    fixture.click_at(first.center()).settle();
    assert!(events.borrow().is_empty(), "a click never starts a move");
    fixture.drag_at(first.center(), third.center_top() - first.center()).settle();
    assert!(matches!(&events.borrow()[..], [GridEvent::GroupMoved { group: 0, to: 1, .. }]), "destination excludes the moved group");
    fixture.drag_at(first.center(), Vec2::new(30.0, 0.0)).settle();
    assert_eq!(events.borrow().len(), 1, "a drop back in place reports nothing");
    fixture
        .drag_at_pausing(first.center(), third.center_top() - first.center(), |fixture| {
            fixture.key(Key::Escape, Modifiers::NONE);
        })
        .settle();
    assert_eq!(events.borrow().len(), 1, "Escape cancels before release");
    let other = fixture.by_label("Other library second").expect("other grid header").rect;
    fixture.drag_at(first.center(), other.center() - first.center()).settle();
    assert_eq!(events.borrow().len(), 1, "another grid refuses the payload");
}

/// The collection suppresses an unchanged tile order before any host receives a reorder or creates an undo step.
#[craft_ui::testing::trial]
fn a_drop_where_the_tiles_are_reports_no_reorder() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let selected = Rc::new(RefCell::new(Selection::new(vec![1usize, 2], Some(1), Some(1))));
    let (held, picks) = (events.clone(), selected.clone());
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0usize, 1, 2, 3];
        let source = keyed(&keys, |key: &usize| *key);
        let groups = [TileGroup::new(100, 0, keys.len(), "Slides")];
        let tails = [TailRow::new(101, "Add slide")];
        let mut picked = picks.borrow_mut();
        let grid = TileGrid::new("Library")
            .groups(&groups)
            .tail(&tails)
            .reorder(ReorderRule::new().copy_with(craft_behavior::CopyKeys::Alt))
            .selection(Bind::bound(&mut *picked));
        let out = grid.show_items(ui, &source, &mut |key, _| Tile::new(format!("Tile {key}")));
        for event in out.response.events {
            if let CollectionEvent::Reorder(edit) = event
                && let Some(movement) = edit.value()
            {
                // The real pointer path supplies full-outline indices, including the leading header and tail.
                let converter = TileGrid::new("Library").groups(&groups).tail(&tails);
                held.borrow_mut().push((movement.clone(), converter.tile_reorder(&source, movement).expect("tile payload")));
            }
        }
    });
    fixture.room(Vec2::new(800.0, 500.0));
    fixture.settle();
    let first = fixture.by_label("Tile 1").expect("selected tile").rect;
    let second = fixture.by_label("Tile 2").expect("selected tile").rect;
    let last = fixture.by_label("Tile 3").expect("last tile").rect;
    let after = |rect: Rect| Pos2::new(rect.right() - rect.width() / 8.0, rect.center().y);
    fixture.drag_at(first.center(), after(second) - first.center()).settle();
    assert!(events.borrow().is_empty(), "the selected run stays in place");
    fixture.drag_at(first.center(), after(last) - first.center()).settle();
    let moved = {
        let events = events.borrow();
        let (outline, tiles) = events.last().expect("a later drop moves the selected run");
        assert!(outline.to > tiles.to, "the projection removes the header from the destination");
        assert_eq!(tiles.to, [0usize, 3].len(), "the unselected first and last tiles precede the moved run");
        assert_eq!(outline.keys, tiles.keys);
        assert_eq!(outline.key, tiles.key);
        assert_eq!(outline.copy, tiles.copy);
        tiles.clone()
    };
    fixture.hold(Modifiers::ALT).drag_at(first.center(), after(last) - first.center()).settle();
    let events = events.borrow();
    let (outline, tiles) = events.last().expect("copy drop");
    assert!(outline.copy && tiles.copy, "copy intent survives projection");
    assert_eq!(tiles.to, moved.to, "copy destinations also count without every dragged key");
    assert_eq!(tiles.keys, moved.keys);
}

/// Column rules use the offered width consistently across zoom and room changes, including zero's one-column normalization.
#[craft_ui::testing::trial]
fn a_column_rule_shares_the_width_between_its_columns() {
    let rule = Rc::new(Cell::new(ColumnRule::Exactly(1)));
    let zoom = Rc::new(Cell::new(0.5));
    let shown = Shown::shared();
    let (policy, factor, held) = (rule.clone(), zoom.clone(), shown.clone());
    let mut fixture = Fixture::new(move |ui| {
        let keys: Vec<_> = (0usize..48).collect();
        let source = keyed(&keys, |key: &usize| *key);
        held.borrow_mut().tiles.clear();
        let out = TileGrid::new("Library").rows_stamp(1).column_rule(policy.get()).zoom(GridZoom::Fixed(factor.get())).show_items(
            ui,
            &source,
            &mut |key, cx| {
                held.borrow_mut().tiles.insert(*key, cx.rect);
                Tile::new(format!("Tile {key}"))
            },
        );
        held.borrow_mut().take(ui, &out);
    });
    for width in [480.0, 840.0] {
        fixture.room(Vec2::new(width, 700.0));
        for factor in [0.5, 0.8] {
            zoom.set(factor);
            for columns in [0, 1, 2] {
                rule.set(ColumnRule::Exactly(columns));
                fixture.settle();
                let seen = shown.borrow();
                let first = seen.tile(0);
                assert!(seen.tiles.values().all(|rect| rect.left() >= seen.view.left() - EPS && rect.right() <= seen.view.right() + EPS));
                if columns <= 1 {
                    assert!(seen.tiles.values().all(|rect| (rect.left() - first.left()).abs() < EPS), "one shared column");
                    seen.assert_ends_at_the_edge_or_the_bar(48);
                } else {
                    let second = seen.tile(1);
                    assert!((first.top() - second.top()).abs() < EPS && second.left() >= first.right(), "two tiles share the first row");
                    assert!(seen.tile(2).top() >= first.bottom(), "the next tile starts the next row");
                }
            }
            rule.set(ColumnRule::FillRow);
            fixture.settle();
            shown.borrow().assert_ends_at_the_edge_or_the_bar(48);
        }
    }
    rule.set(ColumnRule::Zoom);
    fixture.room(Vec2::new(480.0, 700.0)).settle();
    let narrow = shown.borrow().tile(0).size();
    fixture.room(Vec2::new(840.0, 700.0)).settle();
    assert!((shown.borrow().tile(0).size() - narrow).length() < 1.0, "Zoom keeps the same card size in either width");
}

/// Shows a grid named `label` of two groups of six tiles in three columns, and keeps in `shown` where they lie.
fn two_groups(ui: &mut egui::Ui, label: &'static str, shown: &RefCell<Shown>) {
    let keys: Vec<usize> = (0..12).collect();
    let source = keyed(&keys, |key: &usize| *key);
    let groups = [TileGroup::new(100, 0, 6, "Morning"), TileGroup::new(101, 6, 6, "Evening")];
    shown.borrow_mut().tiles.clear();
    let grid = TileGrid::new(label).column_rule(ColumnRule::Exactly(3)).caption(CaptionPlace::None);
    let out = grid.groups(&groups).header_scroll(HeaderScroll::WithTiles).show_items(ui, &source, &mut |key, cx| {
        shown.borrow_mut().tiles.insert(*key, cx.rect);
        Tile::new(format!("{label} {key}"))
    });
    shown.borrow_mut().take(ui, &out);
}

/// Whatever the height of the view, the scroll bar covers no tile, and the tiles stand still: the narrower tiles beside
/// the bar are lower, so near the height where they fit the grid could change its mind every frame.
#[craft_ui::testing::trial]
fn the_scroll_bar_covers_no_tile_of_columns_that_share_the_width() {
    let shown = Shown::shared();
    let held = shown.clone();
    let mut fixture = Fixture::new(move |ui| two_groups(ui, "Tile", &held));
    fixture.room(Vec2::new(300.0, 2000.0)).settle();
    let whole = {
        let seen = shown.borrow();
        assert!(seen.fits(12) && seen.end_room().abs() < EPS, "tiles that fit take the whole width");
        assert_eq!(seen.headers.len(), 2, "both headers are in view");
        seen.assert_headers_meet_their_tiles(&[0, 6]);
        seen.tile(11).bottom() - seen.view.top()
    };
    fixture.room(Vec2::new(300.0, whole - 0.25)).settle();
    assert!(shown.borrow().end_room().abs() < EPS, "an overflow of less than half a point leaves the whole width");
    let mut beside_and_fitting = false;
    for less in [0.0_f32, 1.0, 4.0, 40.0, 200.0] {
        fixture.room(Vec2::new(300.0, whole - less)).settle();
        let before = shown.borrow().tiles.clone();
        {
            let seen = shown.borrow();
            seen.assert_ends_at_the_edge_or_the_bar(12);
            seen.assert_headers_meet_their_tiles(&[0, 6]);
            assert_eq!(seen.end_room().abs() < EPS, less == 0.0, "only tiles that fit across the width take it ({less} less)");
            beside_and_fitting |= less > 0.0 && seen.fits(12);
        }
        fixture.idle(3);
        assert_eq!(shown.borrow().tiles, before, "the tiles stand still ({less} less)");
    }
    assert!(beside_and_fitting, "one height holds the tiles only beside the bar");
}

/// Under right-to-left the bar shows at the left edge, and the tiles leave its width there.
#[craft_ui::testing::trial]
fn the_scroll_bar_covers_no_tile_from_right_to_left() {
    let shown = Shown::shared();
    let held = shown.clone();
    let mut fixture = Fixture::new(move |ui| two_groups(ui, "Tile", &held));
    for scale in [1.0, 2.0] {
        fixture.scale(Scale::new(scale)).direction(Direction::Rtl).room(Vec2::new(300.0, 200.0) * scale).settle();
        let seen = shown.borrow();
        let left = seen.tiles.values().map(Rect::left).fold(f32::INFINITY, f32::min);
        assert!((left - seen.view.left() - seen.bar).abs() < EPS, "the tiles start {left} in {:?} at {scale}", seen.view);
        assert!(seen.end_room().abs() < EPS, "and reach the right edge at {scale}");
    }
}

/// The scroll bar takes no column from cards that fill their rows, whatever the width: a grid with a cap on its rows
/// shows that many rows of the columns it has without the cap, and scrolls the rest.
#[craft_ui::testing::trial]
fn a_full_row_keeps_its_columns_beside_the_scroll_bar() {
    use craft_ui::contract::Sizing;
    let shown = Shown::shared();
    let rows = Rc::new(Cell::new(None));
    let (held, cap) = (shown.clone(), rows.clone());
    let mut fixture = Fixture::new(move |ui| {
        let keys: Vec<usize> = (0..24).collect();
        let source = keyed(&keys, |key: &usize| *key);
        held.borrow_mut().tiles.clear();
        let grid = TileGrid::new("Library").column_rule(ColumnRule::FillRow).sizing(Sizing::FillWidth).caption(CaptionPlace::None);
        let grid = if let Some(rows) = cap.get() { grid.min_rows(rows).max_rows(rows) } else { grid };
        let out = grid.show_items(ui, &source, &mut |key, cx| {
            held.borrow_mut().tiles.insert(*key, cx.rect);
            Tile::new(format!("Tile {key}"))
        });
        held.borrow_mut().take(ui, &out);
    });
    let columns = |shown: &Shown| shown.tiles.values().filter(|rect| (rect.top() - shown.tile(0).top()).abs() < EPS).count();
    let mut counts = std::collections::BTreeSet::new();
    // Steps narrower than the bar, over more than a column's width, so some widths hold a column only without the bar.
    for width in (200..420).step_by(5) {
        rows.set(None);
        fixture.room(Vec2::new(width as f32, 20_000.0)).settle();
        let across = columns(&shown.borrow());
        rows.set(Some(2));
        fixture.settle();
        let seen = shown.borrow();
        assert_eq!(columns(&seen), across, "the columns at {width}");
        let (end, row) = (seen.view.bottom(), seen.tile(across).bottom());
        assert!((end - row).abs() < egui::emath::GUI_ROUNDING, "the grid ends at {end} and its second row at {row} at {width}");
        assert!((seen.end_room() - seen.bar).abs() < EPS, "the bar covers no tile at {width}");
        counts.insert(across);
    }
    assert!(counts.len() > 1, "the widths cross a column's width: {counts:?}");
}

/// Two grids that share a stack's height each get less than the room they were measured in: tiles that fit that room but
/// not their share stay clear of the bar, and their headers lie with them.
#[craft_ui::testing::trial]
fn the_scroll_bar_covers_no_tile_of_a_grid_that_shares_its_height() {
    let (first, second) = (Shown::shared(), Shown::shared());
    let (one, two) = (first.clone(), second.clone());
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill().show(ui, |ui, _| {
            two_groups(ui, "One", &one);
            two_groups(ui, "Two", &two);
        });
    });
    fixture.room(Vec2::new(300.0, 2000.0)).settle();
    let whole = first.borrow().tile(11).bottom() - first.borrow().view.top();
    fixture.room(Vec2::new(300.0, whole * 1.5)).settle();
    for shown in [first, second] {
        let seen = shown.borrow();
        assert!(!seen.fits(12), "the grid scrolls");
        seen.assert_ends_at_the_edge_or_the_bar(12);
        seen.assert_headers_meet_their_tiles(&[0, 6]);
    }
}

/// A grid sized by its rows keeps its width when it scrolls, and still ends on a whole row; the body below the tiles
/// counts too, so tiles that fit alone make room for the bar once that body runs past the view.
#[craft_ui::testing::trial]
fn a_grid_sized_by_its_rows_keeps_its_width_beside_the_scroll_bar() {
    use craft_ui::contract::Sizing;
    let shown = Shown::shared();
    let (rows, body) = (Rc::new(Cell::new(None)), Rc::new(Cell::new(false)));
    let (held, cap, below) = (shown.clone(), rows.clone(), body.clone());
    let mut fixture = Fixture::new(move |ui| {
        let keys: Vec<usize> = (0..12).collect();
        let source = keyed(&keys, |key: &usize| *key);
        held.borrow_mut().tiles.clear();
        let grid = TileGrid::new("Library").column_rule(ColumnRule::Exactly(3)).sizing(Sizing::FillWidth).caption(CaptionPlace::None);
        let grid = if let Some(rows) = cap.get() { grid.max_rows(rows) } else { grid };
        let grid = grid.tail_body(|ui| {
            if below.get() {
                Button::new("Load more").show(ui);
            }
        });
        let out = grid.show_items(ui, &source, &mut |key, cx| {
            held.borrow_mut().tiles.insert(*key, cx.rect);
            Tile::new(format!("Tile {key}"))
        });
        held.borrow_mut().take(ui, &out);
    });
    fixture.room(Vec2::new(300.0, 2000.0)).settle();
    let (width, whole) = (shown.borrow().view.width(), shown.borrow().view.height());
    assert!(shown.borrow().end_room().abs() < EPS, "tiles that fit take the whole width");

    rows.set(Some(2));
    fixture.settle();
    {
        let seen = shown.borrow();
        assert!((seen.view.width() - width).abs() < EPS, "the grid keeps its width");
        assert!((seen.view.bottom() - seen.tile(3).bottom()).abs() < EPS, "it ends on its second row: {:?}", seen.view);
        seen.assert_ends_at_the_edge_or_the_bar(12);
        assert!(!seen.fits(12), "the grid scrolls");
    }

    rows.set(None);
    fixture.room(Vec2::new(300.0, whole - 1.0)).settle();
    {
        let seen = shown.borrow();
        assert!(seen.fits(12), "all tiles fit beside the bar");
        assert!((seen.end_room() - seen.bar).abs() < EPS, "the tiles leave room for the bar");
        assert!((seen.view.bottom() - seen.tile(11).bottom()).abs() < EPS, "the grid ends on its last tile");
    }

    body.set(true);
    fixture.room(Vec2::new(300.0, whole + 2.0)).settle();
    let seen = shown.borrow();
    assert!((seen.end_room() - seen.bar).abs() < EPS, "the body below the tiles runs past the view, so the bar shows");
}

/// A body below the tiles keeps the width beside the bar's room when the narrower tiles need no bar: a body that is
/// taller across the whole width would else bring the bar back, and hide it again, every other frame.
#[craft_ui::testing::trial]
fn a_body_below_the_tiles_does_not_bring_the_scroll_bar_back_and_forth() {
    let shown = Shown::shared();
    let widths = Rc::new(RefCell::new(Vec::new()));
    let (held, seen) = (shown.clone(), widths.clone());
    let mut fixture = Fixture::new(move |ui| {
        let keys: Vec<usize> = (0..12).collect();
        let source = keyed(&keys, |key: &usize| *key);
        held.borrow_mut().tiles.clear();
        let whole = ui.available_width();
        let grid = TileGrid::new("Library").column_rule(ColumnRule::Exactly(3)).caption(CaptionPlace::None).tail_body(|ui| {
            let width = ui.available_width();
            seen.borrow_mut().push(width);
            let height = if width < whole - 1.0 { 1.0 } else { 40.0 };
            ui.allocate_space(Vec2::new(width, height));
        });
        let out = grid.show_items(ui, &source, &mut |key, cx| {
            held.borrow_mut().tiles.insert(*key, cx.rect);
            Tile::new(format!("Tile {key}"))
        });
        held.borrow_mut().take(ui, &out);
    });
    fixture.room(Vec2::new(300.0, 2000.0)).settle();
    let tiles = shown.borrow().tile(11).bottom() - shown.borrow().view.top();
    fixture.room(Vec2::new(300.0, tiles - 2.0)).settle();
    widths.borrow_mut().clear();
    fixture.idle(4);
    let seen = shown.borrow();
    assert!(seen.fits(12) && (seen.end_room() - seen.bar).abs() < EPS, "the tiles fit beside the bar's room");
    let widths = widths.borrow();
    let first = *widths.first().expect("the body shows");
    assert!(widths.iter().all(|width| (width - first).abs() < EPS), "the body keeps its width: {widths:?}");
    assert!((seen.view.width() - first - seen.bar).abs() < EPS, "beside the bar's room: {first} of {:?}", seen.view);
}

/// Fitting uses the visible grouped arrangement and tails, rebuilds on room changes and retains pointer hit geometry.
#[craft_ui::testing::trial]
fn fit_to_view_tiles_stay_in_view_and_fewer_tiles_are_larger() {
    let count = Rc::new(Cell::new(7usize));
    let folded = Rc::new(Cell::new(false));
    let maximum = Rc::new(Cell::new(8usize));
    let selected = Rc::new(RefCell::new(Selection::default()));
    let shown = Shown::shared();
    let (total, closed, most, picks, held) = (count.clone(), folded.clone(), maximum.clone(), selected.clone(), shown.clone());
    let mut fixture = Fixture::new(move |ui| {
        let count = total.get();
        let keys: Vec<_> = (0..count).collect();
        let source = keyed(&keys, |key: &usize| *key);
        let split = count / 2;
        let groups = [TileGroup::new(1000, 0, split, "First"), TileGroup::new(1001, split, count - split, "Second").open(!closed.get())];
        let tails = [TailRow::new(1002, "Add photo")];
        held.borrow_mut().tiles.clear();
        let out = TileGrid::new("Library")
            .rows_stamp(1)
            .groups(&groups)
            .tail(&tails)
            .column_rule(ColumnRule::fit_to_view(most.get()))
            .selection(Bind::bound(&mut *picks.borrow_mut()))
            .show_items(ui, &source, &mut |key, cx| {
                held.borrow_mut().tiles.insert(*key, cx.rect);
                Tile::new(format!("Tile {key}"))
            });
        held.borrow_mut().view = out.response.response.rect;
    });
    let check = |shown: &Rc<RefCell<Shown>>, visible: usize| {
        let seen = shown.borrow();
        assert_eq!(seen.tiles.len(), visible, "every unfolded tile is in view");
        let rects: Vec<_> = seen.tiles.values().copied().collect();
        for (at, rect) in rects.iter().enumerate() {
            assert!(seen.view.expand(1.0).contains_rect(*rect), "fitted tile {rect:?} stays inside {:?}", seen.view);
            for other in &rects[at + 1..] {
                let overlap = rect.intersect(*other);
                assert!(overlap.width() <= EPS || overlap.height() <= EPS, "tiles do not overlap");
            }
        }
        seen.tile(0).width()
    };
    fixture.room(Vec2::new(720.0, 540.0)).settle();
    let few = check(&shown, count.get());
    count.set(48);
    fixture.settle();
    let many = check(&shown, count.get());
    assert!(few > many, "fewer tiles leave room for larger pictures");
    let tile = shown.borrow().tile(13);
    fixture.click_at(tile.center()).settle();
    assert!(selected.borrow().contains(&13), "hit testing picks the fitted tile under the pointer");
    fixture.room(Vec2::new(460.0, 360.0)).settle();
    let smaller = check(&shown, count.get());
    assert!(smaller < many, "the same rows stamp still refits to the current room");
    folded.set(true);
    fixture.settle();
    assert!(check(&shown, count.get() / 2) > smaller, "folded groups contribute their header, without hidden tile rows");
    let view = shown.borrow().view;
    assert!(view.expand(1.0).contains_rect(fixture.by_label("Add photo").expect("tail remains reachable").rect));
    count.set(2);
    maximum.set(0);
    folded.set(false);
    fixture.room(Vec2::new(200.0, 240.0)).settle();
    check(&shown, count.get());
    assert!(
        (shown.borrow().tile(0).left() - shown.borrow().tile(1).left()).abs() < EPS,
        "zero's normalized column cap keeps both groups in one column"
    );
}

fn spacing() -> ArrangeSpacing {
    ArrangeSpacing::new(GAP, INSET, HEADER)
}

#[craft_ui::testing::trial]
fn a_justified_row_but_the_last_fills_the_width_exactly() {
    let aspects = [1.5; 9];
    let around = Around::new(6.0, 2.0, 3.0, 20.0);
    let laid = arrange::<usize>(&aspects, &[], WIDTH, Tiling::justified(ROW), spacing(), around);
    assert!(laid.rows.len() > 1, "nine wide tiles do not fit one row");
    let content = WIDTH - 2.0 * INSET;
    for row in &laid.rows[..laid.rows.len() - 1] {
        let (first, last) = (laid.tiles[row.tiles.start], laid.tiles[row.tiles.end - 1]);
        let span = (last.right() + around.end) - (first.left() - around.start);
        assert!((span - content).abs() < EPS, "a full row of cards spans the content width");
        assert!(row.height >= ROW + around.height() - EPS, "scaling a full row up never shrinks it below the row height");
    }
    let last = laid.rows.last().expect("rows");
    assert!((last.height - ROW - around.height()).abs() < EPS, "the last row keeps the row height");
}

#[craft_ui::testing::trial]
fn a_leading_group_header_sits_at_the_top_edge_and_ungrouped_tiles_keep_the_inset() {
    let aspects = [1.0; 4];
    let groups = [TileGroup::new(0usize, 0, 4, "Folder")];
    let laid = arrange(&aspects, &groups, WIDTH, Tiling::justified(ROW), spacing(), Around::default());
    let header = laid.headers[0];
    assert!(header.top().abs() < EPS, "no inset above the first header");
    assert!((header.left() - INSET).abs() < EPS && (WIDTH - header.right() - INSET).abs() < EPS, "the header keeps the side insets");
    let loose = arrange::<usize>(&aspects, &[], WIDTH, Tiling::justified(ROW), spacing(), Around::default());
    assert!((loose.rows[0].top - INSET).abs() < EPS, "tiles that open the grid keep the inset above them");
}

/// A divider header that opens the grid takes no height: the first tiles sit the inset below the top edge. A divider
/// between two groups keeps the header height.
#[craft_ui::testing::trial]
fn a_leading_divider_header_takes_no_height() {
    let aspects = [1.0; 6];
    let groups = [TileGroup::new(0usize, 0, 3, "Alpha"), TileGroup::new(1usize, 3, 3, "Beta")];
    let laid = arrange(&aspects, &groups, WIDTH, Tiling::justified(ROW), spacing().ruled(true), Around::default());
    assert!(laid.headers[0].height().abs() < EPS, "the leading divider takes no height: {:?}", laid.headers[0]);
    assert!((laid.rows[0].top - INSET).abs() < EPS, "the first tiles keep the inset above them: {:?}", laid.rows[0]);
    assert!((laid.headers[1].height() - HEADER).abs() < EPS, "a divider between groups keeps its height: {:?}", laid.headers[1]);
}

/// In a grid with `GroupHeads::Rule`, the first tile sits as close to the grid's top as in a grid with no groups.
#[craft_ui::testing::trial]
fn a_rule_grid_starts_its_tiles_at_the_top() {
    let top = |ruled: bool| {
        let mut fixture = Fixture::new(move |ui| {
            let keys: Vec<usize> = (0..6).collect();
            let source = keyed(&keys, |key: &usize| *key);
            let groups = [TileGroup::new(100usize, 0, 3, "Alpha"), TileGroup::new(101usize, 3, 3, "Beta")];
            let grid = TileGrid::new("Library");
            let grid = if ruled { grid.groups(&groups).group_heads(GroupHeads::Rule) } else { grid };
            let _ = grid.show_items(ui, &source, &mut |key, _| Tile::new(format!("Tile {}", key + 1)));
        });
        fixture.room(Vec2::new(600.0, 600.0));
        fixture.settle();
        fixture.by_label("Tile 1").expect("the first tile").rect.top()
    };
    let (ruled, plain) = (top(true), top(false));
    assert!((ruled - plain).abs() < 0.5, "the first tile of a rule grid sits at {ruled}, of a plain grid at {plain}");
}

/// A divider between two groups has the gap below it as well as above it.
#[craft_ui::testing::trial]
fn a_divider_between_groups_has_the_gap_on_both_sides() {
    let aspects = [1.0; 6];
    let groups = [TileGroup::new(0usize, 0, 3, "Alpha"), TileGroup::new(1usize, 3, 3, "Beta")];
    let laid = arrange(&aspects, &groups, WIDTH, Tiling::justified(ROW), spacing().ruled(true), Around::default());
    let (above, divider, below) = (&laid.rows[0], laid.headers[1], &laid.rows[1]);
    let over = divider.top() - (above.top + above.height);
    let under = below.top - divider.bottom();
    assert!((over - GAP).abs() < EPS, "the gap above the divider: {over}");
    assert!((under - GAP).abs() < EPS, "the gap below the divider: {under}");
}

/// In a grid with `GroupHeads::Rule`, each divider is drawn midway between the last tiles of one group and the first
/// tiles of the next, for bare tiles and for framed cards.
#[craft_ui::testing::trial]
fn a_rule_divider_sits_midway_between_the_groups() {
    for card in [false, true] {
        let mut fixture = Fixture::new(move |ui| {
            let keys: Vec<usize> = (0..6).collect();
            let source = keyed(&keys, |key: &usize| *key);
            let groups = [TileGroup::new(100usize, 0, 3, "Alpha"), TileGroup::new(101usize, 3, 3, "Beta")];
            let grid = TileGrid::new("Library").groups(&groups).group_heads(GroupHeads::Rule);
            let grid = if card { grid.card() } else { grid };
            let _ = grid.show_items(ui, &source, &mut |key, _| Tile::new(format!("Tile {}", key + 1)));
        });
        fixture.room(Vec2::new(600.0, 600.0));
        fixture.settle();
        let last = fixture.by_label("Tile 3").expect("the last tile of the first group").rect;
        let next = fixture.by_label("Tile 4").expect("the first tile of the second group").rect;
        let rules: Vec<f32> = fixture
            .frame_shapes()
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::LineSegment { points: [from, to], .. }
                    if (from.y - to.y).abs() < EPS && (to.x - from.x).abs() > last.width() && from.y > last.bottom() && from.y < next.top() =>
                {
                    Some(from.y)
                }
                _ => None,
            })
            .collect();
        let [y] = rules[..] else { panic!("one divider between the groups (card {card}): {rules:?}") };
        let (over, under) = (y - last.bottom(), next.top() - y);
        // The line is snapped to whole physical pixels, which can put it up to one pixel off the middle.
        assert!((over - under).abs() <= 1.0 + EPS, "the divider sits {over} under the first group and {under} over the second (card {card})");
    }
}

/// Under `row_rules` a selected row's fill runs from the divider above it to its own: it reaches past neither, leaves
/// no gap to either, and its own divider paints over it. Between two groups under `GroupHeads::Rule` the divider of
/// the first group's last row is the one above the second group's first row.
#[craft_ui::testing::trial]
fn a_ruled_rows_fill_meets_the_dividers_above_and_below_it() {
    for grouped in [false, true] {
        // The selected row: the second, or the first of the second group.
        let selected = if grouped { 2usize } else { 1 };
        let mut fixture = Fixture::new(move |ui| {
            let keys = [0usize, 1, 2, 3];
            let source = keyed(&keys, |key: &usize| *key);
            let groups = [TileGroup::new(100usize, 0, 2, "Alpha"), TileGroup::new(101usize, 2, 2, "Beta")];
            let mut selection = Selection::single(selected);
            let grid = TileGrid::new("Styles")
                .column_rule(ColumnRule::Exactly(1))
                .caption(CaptionPlace::None)
                .aspect(6.0)
                .picture_edge(PictureEdge::Fill)
                .row_rules()
                .selection(Bind::bound(&mut selection));
            let grid = if grouped { grid.groups(&groups).group_heads(GroupHeads::Rule) } else { grid };
            let _ = grid.show_items(ui, &source, &mut |key, _| Tile::new(format!("Style {key}")).glyph("Aa"));
        });
        fixture.room(Vec2::new(400.0, 400.0)).settle();
        let row = fixture.by_label(&format!("Style {selected}")).expect("the selected row").rect;
        let shapes = fixture.frame_shapes();
        let (filled_at, fill) = shapes
            .iter()
            .enumerate()
            .filter_map(|(at, shape)| match shape {
                egui::Shape::Rect(rect) if rect.fill.a() > 0 && rect.rect.width() >= row.width() - 1.0 && rect.rect.contains(row.center()) => {
                    Some((at, rect))
                }
                _ => None,
            })
            .min_by(|a, b| a.1.rect.area().total_cmp(&b.1.rect.area()))
            .expect("the selection fill across the row");
        // Each divider across the row: where it was painted, and the bottom of the band its stroke covers.
        let rules: Vec<(usize, f32)> = shapes
            .iter()
            .enumerate()
            .filter_map(|(at, shape)| match shape {
                egui::Shape::LineSegment { points: [from, to], stroke }
                    if (from.y - to.y).abs() < EPS && (to.x - from.x).abs() >= row.width() - 1.0 =>
                {
                    Some((at, from.y + stroke.width / 2.0))
                }
                _ => None,
            })
            .collect();
        // Within half a point: the dividers are snapped to whole pixels, the fill is not.
        const NEAR: f32 = 0.5;
        let above = rules.iter().find(|(_, bottom)| fill.rect.top() >= bottom - NEAR && fill.rect.top() - bottom <= NEAR);
        assert!(above.is_some(), "the fill starts at {} with no divider just above it (grouped {grouped}): {rules:?}", fill.rect.top());
        let own = rules.iter().find(|(_, bottom)| fill.rect.bottom() <= bottom + NEAR && bottom - fill.rect.bottom() <= NEAR);
        let Some(&(closed_at, _)) = own else { panic!("the fill ends at {} on no divider (grouped {grouped}): {rules:?}", fill.rect.bottom()) };
        assert!(closed_at > filled_at, "the row's divider paints over its fill (grouped {grouped})");
        assert_eq!(fill.corner_radius, egui::CornerRadius::ZERO, "the fill meets the dividers with square corners (grouped {grouped})");
    }
}

/// Under `GroupHeads::Rule` a head is a divider: it paints no title, a click on it reports no group event, and a group
/// declared closed still shows its tiles; the group's title stays the heading's name.
#[craft_ui::testing::trial]
fn rule_group_heads_take_no_title_no_tab_stop_and_never_close() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let held = events.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys: Vec<usize> = (0..9).collect();
        let source = keyed(&keys, |key: &usize| *key);
        let groups =
            [TileGroup::new(100usize, 0, 3, "Alpha"), TileGroup::new(101usize, 3, 3, "Beta").open(false), TileGroup::new(102usize, 6, 3, "Gamma")];
        let out = TileGrid::new("Library")
            .groups(&groups)
            .collapsible()
            .group_heads(GroupHeads::Rule)
            .show_items(ui, &source, &mut |key, _| Tile::new(format!("Tile {}", key + 1)));
        held.borrow_mut().extend(out.events);
    });
    fixture.room(Vec2::new(600.0, 600.0));
    fixture.settle();
    assert!(!fixture.texts().iter().any(|text| text.text == "Beta"), "a rule head paints no title");
    assert!(fixture.by_label("Tile 4").is_some(), "a group declared closed is open under Rule");
    let head = fixture.by_label("Beta").expect("the heading keeps its name").rect;
    fixture.click_at(head.center()).settle();
    let grouped = events
        .borrow()
        .iter()
        .any(|event| matches!(event, GridEvent::GroupOpen { .. } | GridEvent::GroupPicked { .. } | GridEvent::GroupMenu { .. }));
    assert!(!grouped, "a click on a rule reports no group event: {:?}", events.borrow());
}

/// The position the tile content reads is the tile's in the source the app gave: the headers, a closed group and the
/// tail rows do not shift it. `row_index` counts the headers.
#[craft_ui::testing::trial]
fn a_grouped_tile_reads_its_position_among_the_tiles() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [10_usize, 11, 12, 13, 14, 15];
        let source = keyed(&keys, |key: &usize| *key);
        let groups = [TileGroup::new(100, 0, 2, "Alpha"), TileGroup::new(101, 2, 2, "Beta").open(false), TileGroup::new(102, 4, 2, "Gamma")];
        let tail = [TailRow::new(200, "Add")];
        let mut built = Vec::new();
        let _ = TileGrid::new("Library").groups(&groups).tail(&tail).collapsible().show_items(ui, &source, &mut |key, cx| {
            built.push((*key, cx.at, cx.row_index));
            Tile::new(format!("Tile {key}"))
        });
        *held.borrow_mut() = built;
    });
    fixture.room(Vec2::new(600.0, 900.0)).settle();
    let seen = seen.borrow();
    let shown: Vec<(usize, usize)> = seen.iter().map(|&(key, at, _)| (key, at)).collect();
    assert_eq!(shown, [(10, 0), (11, 1), (14, 4), (15, 5)], "every tile shown reads its position in the source");
    let headers: Vec<usize> = seen.iter().map(|&(_, at, row)| row - at).collect();
    assert_eq!(headers, [1, 1, 3, 3], "the row index also counts the headers above the tile");
}

const DETAIL: &str = "128 tiles";
const MORE: &str = "More tiles";

/// A grid of `tiles` tiles in the group "Alpha", followed by the tail row "More tiles", in a room `width` points wide
/// and 400 points high.
fn headed_grid(tiles: usize, width: f32) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        let keys: Vec<usize> = (0..tiles).collect();
        let source = keyed(&keys, |key: &usize| *key);
        let groups = [TileGroup::new(1000usize, 0, tiles, "Alpha").detail(DETAIL)];
        let tail = [TailRow::new(2000usize, MORE)];
        let _ = TileGrid::new("Library").groups(&groups).tail(&tail).show_items(ui, &source, &mut |key, _| Tile::new(format!("Tile {key}")));
    });
    fixture.room(Vec2::new(width, 400.0));
    fixture.settle();
    fixture
}

/// Where a group header's detail is painted and the header's heading node lies, in a grid of `tiles` tiles in a room
/// 300 points wide and 400 points high.
fn header_detail(tiles: usize) -> (Rect, Rect) {
    let fixture = headed_grid(tiles, 300.0);
    let detail = fixture.texts().iter().find(|run| run.text == DETAIL).map(|run| run.rect).expect("the header's detail is painted");
    let head = fixture.by_label("Alpha, 128 tiles").expect("the header's heading node").rect;
    (detail, head)
}

/// While the grid scrolls, a group header ends at its scroll bar, so the detail at the header's end stays clear of it.
#[craft_ui::testing::trial]
fn a_group_header_ends_at_the_scroll_bar() {
    let (still, still_head) = header_detail(3);
    let (scrolled, scrolled_head) = header_detail(TILES);
    assert!(scrolled_head.right() < still_head.right() - 1.0, "the header ends before the bar: {scrolled_head:?} against {still_head:?}");
    assert!(scrolled.right() < still.right() - 1.0, "the detail moves clear of the bar: {scrolled:?} against {still:?}");
    assert!(scrolled.right() <= scrolled_head.right() + 0.5, "and stays inside its header: {scrolled:?} in {scrolled_head:?}");
}

/// While the grid scrolls, a header's face and a tail row's face are cut at the scroll bar, so text laid out past the
/// row's end is not painted under the bar.
#[craft_ui::testing::trial]
fn header_and_tail_faces_are_cut_at_the_scroll_bar() {
    let mut fixture = headed_grid(TILES, 300.0);
    let head = fixture.by_label("Alpha, 128 tiles").expect("the header's heading node").rect;
    let detail = fixture.texts().iter().find(|run| run.text == DETAIL).map(|run| run.clip).expect("the header's detail is painted");
    assert!(detail.right() <= head.right() + 0.5, "the detail's clip ends at the header's end: {detail:?} in {head:?}");
    let center = fixture.shown().center();
    fixture.frame(vec![pointer::moved(center), pointer::wheel(-100_000.0)]);
    fixture.settle();
    let row = fixture.by_label(MORE).expect("the tail row is in view at the end").rect;
    let label = fixture.texts().iter().find(|run| run.text == MORE).map(|run| run.clip).expect("the tail row's label is painted");
    assert!(label.right() <= row.right() + 0.5, "the tail row's clip ends at the row's end: {label:?} in {row:?}");
}

/// In a grid too narrow to hold a header beside its scroll bar, the header and the tail row take no part, so no
/// press lands on an empty row.
#[craft_ui::testing::trial]
fn a_grid_too_narrow_for_its_rows_places_no_empty_rows() {
    let mut fixture = headed_grid(TILES, 8.0);
    let empty = |target: Option<Target>| target.is_some_and(|target| target.rect.width() <= 0.0);
    assert!(!empty(fixture.by_label("Alpha, 128 tiles")), "the header is not placed with no width");
    fixture.frame(vec![pointer::moved(fixture.shown().center()), pointer::wheel(-100_000.0)]);
    fixture.settle();
    assert!(!empty(fixture.by_label(MORE)), "the tail row is not placed with no width");
}

/// A grid in a stack beside another takes its rows' height in the row's measuring run, so the stack holds the whole
/// grid and what follows it: a button under the grid takes clicks.
#[craft_ui::testing::trial]
fn a_grid_in_a_measured_stack_keeps_its_rows_and_what_follows_them() {
    let clicked = Rc::new(Cell::new(false));
    let held = clicked.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys: Vec<u64> = (0..3).collect();
        let source = keyed(&keys, |key: &u64| *key);
        Row::new().show(ui, |ui, _| {
            Stack::new().show(ui, |ui, _| {
                let _ = TileGrid::new("Boards").checks(true).max_rows(3).show_items(ui, &source, &mut |key, _| {
                    Tile::new(format!("Board {key}")).check(ToggleState::Off).thumb(ThumbAspect::SQUARE, |_, _| {})
                });
                if Button::new("Clear").show(ui).clicked() {
                    held.set(true);
                }
            });
            Stack::new().show(ui, |ui, _| {
                Text::new("Options").show(ui);
            });
        });
    });
    fixture.room(Vec2::new(800.0, 600.0));
    fixture.settle();
    let (tile, clear) = (fixture.by_label("Board 2").expect("tile").rect, fixture.by_label("Clear").expect("button"));
    assert!(clear.rect.top() >= tile.bottom(), "the button follows the grid's rows: {tile:?} {:?}", clear.rect);
    fixture.click(&clear).settle();
    assert!(clicked.get(), "the button under the grid takes a click");
}

/// `max_rows` counts a grid's rows, not its tiles: a wide grid capped at two rows is as tall as its first two rows of
/// tiles, so what follows it starts below its second row and above its third (#4026).
#[craft_ui::testing::trial]
fn a_grid_s_max_rows_counts_rows_of_tiles() {
    const BOARDS: u64 = 60;
    let mut fixture = Fixture::new(|ui| {
        let keys: Vec<u64> = (0..BOARDS).collect();
        let source = keyed(&keys, |key: &u64| *key);
        Stack::new().fill_width().show(ui, |ui, _| {
            let _ = TileGrid::new("Boards")
                .max_rows(2)
                .show_items(ui, &source, &mut |key, _| Tile::new(format!("Board {key}")).thumb(ThumbAspect::SQUARE, |_, _| {}));
            let _ = Button::new("After").show(ui);
        });
    });
    fixture.room(Vec2::new(800.0, 600.0));
    fixture.settle();
    let first = fixture.by_label("Board 0").expect("the first tile").rect;
    let below =
        (1..BOARDS).find_map(|key| fixture.by_label(&format!("Board {key}")).map(|node| node.rect).filter(|rect| rect.top() >= first.bottom()));
    let second = below.expect("the grid shows a second row of tiles");
    let after = fixture.by_label("After").expect("the button").rect;
    let pitch = second.top() - first.top();
    assert!(after.top() >= second.bottom(), "the button follows the grid's second row: {second:?} {after:?}");
    assert!(after.top() < first.top() + 2.0 * pitch + first.height() / 2.0, "the grid stops before its third row: {first:?} {after:?}");
}

/// Regression: a host had no size of the grid's cells, so it sized a pane around the grid or asked for its pictures
/// from a guess. In a column `column_width` wide the grid shows one column of cards whose pictures are
/// `cell_picture_side`; a narrower column shrinks them.
#[craft_ui::testing::trial]
fn a_column_of_the_grids_column_width_holds_one_card_at_its_picture_side() {
    let shown = Shown::shared();
    let sizes = Rc::new(Cell::new((0.0_f32, 0.0_f32)));
    let (held, held_sizes) = (shown.clone(), sizes.clone());
    let mut fixture = Fixture::new(move |ui| {
        let keys: Vec<usize> = (0..4).collect();
        let source = keyed(&keys, |key: &usize| *key);
        held.borrow_mut().tiles.clear();
        let grid = TileGrid::new("Library").zoom(GridZoom::Fixed(1.5));
        held_sizes.set((grid.column_width(ui), grid.cell_picture_side(ui)));
        let _ = grid.show_items(ui, &source, &mut |key, icx| {
            held.borrow_mut().tiles.insert(*key, icx.rect);
            Tile::new(format!("Tile {key}")).thumb(ThumbAspect::SQUARE, |_, _| {})
        });
    });
    fixture.room(Vec2::new(800.0, 2000.0));
    fixture.settle();
    let (column, side) = sizes.get();
    assert!(column > side && side > 0.0, "a column holds a card's picture and what the tile adds: {column} {side}");

    fixture.room(Vec2::new(column, 2000.0));
    fixture.settle();
    let (first, second) = (shown.borrow().tile(0), shown.borrow().tile(1));
    assert!(second.top() >= first.bottom(), "one card per row: {first:?} {second:?}");
    assert!(first.width() >= side - EPS, "the card keeps its picture side: {first:?} {side}");

    fixture.room(Vec2::new(column - 2.0 * GAP, 2000.0));
    fixture.settle();
    let narrow = shown.borrow().tile(0);
    assert!(narrow.width() < first.width(), "a narrower column shrinks the card: {narrow:?} {first:?}");
}

/// A grid with a padding asks for a column that holds the padding beside a card at its full size.
#[craft_ui::testing::trial]
fn the_grids_column_width_holds_its_padding() {
    use craft_ui::tile_grid::TileGridStyle;
    static PADDED: craft_ui::style::Adjust<TileGridStyle> = craft_ui::style::Adjust::new("test.grid-padding", |style, _| {
        style.metrics.padding = craft_behavior::Insets::new(30.0, 20.0, 0.0, 0.0);
    });
    let seen = Rc::new(Cell::new([Vec2::ZERO; 2]));
    let out = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let show = |ui: &mut egui::Ui, padded: bool| {
            let grid = || if padded { TileGrid::new("Library").adjust(&PADDED) } else { TileGrid::new("Library") };
            let room = Vec2::new(grid().column_width(ui), 300.0);
            let mut card = Vec2::ZERO;
            ui.allocate_ui(room, |ui| {
                let _ = grid().id_salt(padded).show_items(ui, &keyed(&[0_usize], |key: &usize| *key), &mut |_, icx| {
                    card = icx.rect.size();
                    Tile::new("Card")
                });
            });
            card
        };
        seen.set([show(ui, false), show(ui, true)]);
    });
    fixture.room(Vec2::new(800.0, 800.0)).settle();
    let [plain, padded] = out.get();
    assert!(plain.x > 50.0 && (plain - padded).abs().max_elem() < 0.5, "the card is {padded:?} beside the padding, {plain:?} without");
}

/// Tiles of the shown grids: enough rows to scroll several views.
const TILES: usize = 120;

/// What a grid showed in its latest pass: each tile's rect, the grid's rect, and what it reported in every pass.
struct Shown {
    tiles: HashMap<usize, Rect>,
    view: Rect,
    grid: Vec<GridEvent<usize>>,
    /// The width of a floating scroll bar's track.
    bar: f32,
    headers: Vec<(usize, Rect)>,
}

impl Shown {
    /// Nothing shown yet, shared between a fixture's frames and the trial.
    fn shared() -> Rc<RefCell<Self>> {
        Rc::new(RefCell::new(Shown { tiles: HashMap::new(), view: Rect::NOTHING, grid: Vec::new(), bar: 0.0, headers: Vec::new() }))
    }

    /// Keeps where the grid of `out` and its headers lie, and how wide its scroll bar is.
    fn take(&mut self, ui: &egui::Ui, out: &TileGridOutput<usize>) {
        self.view = out.response.response.rect;
        self.bar = Env::of(ui).tokens.size.handle.sm;
        self.headers.clone_from(&out.headers);
    }

    /// Whether all `count` tiles lie whole in the view.
    fn fits(&self, count: usize) -> bool {
        self.tiles.len() == count && self.tiles.values().all(|rect| self.view.expand(EPS).contains_rect(*rect))
    }

    /// The room between the tiles and the end edge of the view.
    fn end_room(&self) -> f32 {
        self.view.right() - self.tiles.values().map(Rect::right).fold(f32::NEG_INFINITY, f32::max)
    }

    /// The tiles leave the scroll bar's width at the end while the grid scrolls its `count` tiles. Tiles that all fit
    /// take the whole width, or keep the room of the bar when they fit only beside it.
    fn assert_ends_at_the_edge_or_the_bar(&self, count: usize) {
        let room = self.end_room();
        let beside = (room - self.bar).abs() < EPS;
        assert!(self.bar > 0.0 && (beside || self.fits(count) && room.abs() < EPS), "{room} of room for a bar {} wide", self.bar);
    }

    /// The header of every group in view ends where the group's first tile starts, so headers and tiles come from one
    /// layout.
    fn assert_headers_meet_their_tiles(&self, starts: &[usize]) {
        for (group, header) in &self.headers {
            let first = self.tiles.get(&starts[*group]);
            assert!(first.is_none_or(|tile| (tile.top() - header.bottom()).abs() < EPS), "{header:?} over {first:?}");
        }
    }

    /// The tile whose centre is nearest `at`, and its rect.
    fn nearest(&self, at: Pos2) -> (usize, Rect) {
        let nearest = self.tiles.iter().min_by(|a, b| a.1.center().distance(at).total_cmp(&b.1.center().distance(at)));
        nearest.map(|(key, rect)| (*key, *rect)).expect("the grid shows tiles")
    }

    /// The rect tile `key` has now.
    fn tile(&self, key: usize) -> Rect {
        self.tiles.get(&key).copied().expect("the tile stays in view")
    }
}

/// A Ctrl/Cmd+wheel zoom and a Cmd/Ctrl+= step reflow the grid into another column count, and the tile under the
/// pointer keeps its top through both.
#[craft_ui::testing::trial]
fn a_wheel_zoom_keeps_the_tile_under_the_pointer_in_place() {
    let zoom = Rc::new(Cell::new(TileZoom::Ladder.default_value()));
    let shown = Shown::shared();
    let (held_zoom, held) = (zoom.clone(), shown.clone());
    let mut fixture = Fixture::new(move |ui| {
        let keys: Vec<usize> = (0..TILES).collect();
        let source = keyed(&keys, |key: &usize| *key);
        let mut value = held_zoom.get();
        held.borrow_mut().tiles.clear();
        let grid = TileGrid::new("Library").zoom(GridZoom::Bound(Bind::bound(&mut value), TileZoom::Ladder));
        let out = grid.show_items(ui, &source, &mut |key, icx| {
            held.borrow_mut().tiles.insert(*key, icx.rect);
            Tile::new(format!("Tile {key}"))
        });
        held_zoom.set(value);
        held.borrow_mut().view = out.response.response.rect;
    });
    fixture.room(Vec2::new(600.0, 400.0));
    fixture.settle();
    let view = shown.borrow().view;
    // A scrolled grid, so the kept tile has room to move either way.
    fixture.frame(vec![pointer::moved(view.center())]);
    fixture.frame(vec![pointer::wheel_lines(-2.0)]).settle();

    let (key, before) = shown.borrow().nearest(view.center());
    fixture.frame(vec![pointer::moved(before.center())]);
    let start = zoom.get();
    fixture.frame(vec![pointer::zoom_wheel(120.0)]).settle();
    assert!(zoom.get() != start, "the wheel zoom moved the bound value from {start}");
    let after = shown.borrow().tile(key);
    assert!((after.top() - before.top()).abs() <= 1.0, "the tile under the pointer keeps its top: {before:?} to {after:?}");

    let (key, _) = shown.borrow().nearest(view.center());
    let lead = shown.borrow().tile(key);
    fixture.click_at(lead.center()).settle();
    let before = shown.borrow().tile(key);
    let start = zoom.get();
    fixture.key(Key::Equals, Modifiers::COMMAND).settle();
    // Keeping the tile in place reruns the key's pass inside its frame; the rerun takes no input, so one step.
    assert_eq!(zoom.get(), TileZoom::Ladder.step(start, ZoomStep::In), "Cmd/Ctrl+= raised the bound value one step from {start}");
    let after = shown.borrow().tile(key);
    assert!((after.top() - before.top()).abs() <= 1.0, "the lead tile under the pointer keeps its top: {before:?} to {after:?}");
}

/// A drag whose tiles leave the grid's source while it is held ends with no reorder; the same drag with its tiles
/// still there reorders.
#[craft_ui::testing::trial]
fn a_drag_whose_tiles_leave_ends_without_a_reorder() {
    let keys = Rc::new(RefCell::new((0..6_usize).collect::<Vec<_>>()));
    let reorders = Rc::new(Cell::new(0_usize));
    let (held_keys, held_reorders) = (keys.clone(), reorders.clone());
    let mut fixture = Fixture::new(move |ui| {
        let keys = held_keys.borrow().clone();
        let source = keyed(&keys, |key: &usize| *key);
        let grid = TileGrid::new("Library").reorder(ReorderRule::new());
        let out = grid.show_items(ui, &source, &mut |key, _| Tile::new(format!("Tile {key}")));
        let moved = out.response.events.iter().filter(|event| matches!(event, CollectionEvent::Reorder(_))).count();
        held_reorders.set(held_reorders.get() + moved);
    });
    fixture.room(Vec2::new(600.0, 400.0));
    fixture.settle();
    let rect = |fixture: &Fixture, key: usize| fixture.by_label(&format!("Tile {key}")).expect("the tile has a node").rect;
    let (from, onto) = (rect(&fixture, 1), rect(&fixture, 3));
    let by = onto.center() + Vec2::new(onto.width() / 4.0, 0.0) - from.center();
    fixture.drag_at(from.center(), by).settle();
    assert!(reorders.get() > 0, "a drag of a tile onto a later place reorders");

    fixture.drag_at_pausing(from.center(), by, |fixture| {
        keys.borrow_mut().retain(|key| *key != 1);
        fixture.idle(2);
        reorders.set(0);
    });
    fixture.settle();
    assert_eq!(reorders.get(), 0, "a drag whose tile left the source ends without a reorder");
}

/// With rows scrolled out of view, an insert gap is named by and reports the display position of the tile it
/// precedes, sits on that tile's start edge, and no gap shows for a position out of view or past the tiles in view.
#[craft_ui::testing::trial]
fn insert_gaps_keep_document_positions_when_rows_are_virtualised() {
    let shown = Shown::shared();
    let held = shown.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys: Vec<usize> = (0..TILES).collect();
        let source = keyed(&keys, |key: &usize| *key);
        let name = |at: usize| Label::from(format!("Insert before {}", at + 1));
        held.borrow_mut().tiles.clear();
        let grid = TileGrid::new("Library").insert_gaps(&name);
        let out = grid.show_items(ui, &source, &mut |key, icx| {
            held.borrow_mut().tiles.insert(*key, icx.rect);
            Tile::new(format!("Tile {key}"))
        });
        let mut seen = held.borrow_mut();
        seen.view = out.response.response.rect;
        seen.grid.extend(out.events);
    });
    fixture.room(Vec2::new(600.0, 300.0));
    fixture.settle();
    let first_gap = fixture.by_label("Insert before 1").expect("the first gap").rect;
    let first_tile = shown.borrow().tile(0);
    assert!(first_gap.width() >= first_tile.width() / 8.0, "the insert control must be discoverable: {first_gap:?} beside {first_tile:?}");
    let view = shown.borrow().view;
    fixture.frame(vec![pointer::moved(view.center())]);
    for _ in 0..4 {
        fixture.frame(vec![pointer::wheel_lines(-3.0)]).idle(1);
    }
    fixture.settle();

    let first = {
        let shown = shown.borrow();
        let inside = shown.tiles.iter().filter(|(_, rect)| rect.top() >= view.top() && rect.bottom() <= view.bottom());
        inside.map(|(key, _)| *key).min().expect("whole tiles show in the view")
    };
    assert!(first > 0, "the first rows scrolled out of view");
    assert!(fixture.by_label("Insert before 1").is_none(), "no gap shows before a tile out of view");
    assert!(fixture.by_label(&format!("Insert before {}", TILES + 1)).is_none(), "no end gap shows while the last tile is out of view");
    let gap = fixture.by_label(&format!("Insert before {}", first + 1)).expect("the first whole tile in view has a gap before it");
    let tile = shown.borrow().tile(first);
    let edge = gap.rect.center();
    assert!(
        (edge.x - tile.left()).abs() < tile.width() / 2.0 && tile.y_range().contains(edge.y),
        "the gap sits on the tile's start edge: {:?} beside {tile:?}",
        gap.rect
    );

    shown.borrow_mut().grid.clear();
    fixture.click(&gap).settle();
    let inserts: Vec<usize> =
        shown.borrow().grid.iter().filter_map(|event| if let GridEvent::Insert { at, .. } = event { Some(*at) } else { None }).collect();
    assert_eq!(inserts, [first], "the gap reports the display position it inserts before, not a row index");
}

/// An insert gap at rest is drawn muted: its circle's stroke differs from the one the pointer's gap takes.
#[craft_ui::testing::trial]
fn an_insert_gap_at_rest_is_muted() {
    let mut fixture = Fixture::new(move |ui| {
        let keys: Vec<usize> = (0..4).collect();
        let source = keyed(&keys, |key: &usize| *key);
        let name = |at: usize| Label::from(format!("Insert before {}", at + 1));
        let _ = TileGrid::new("Library").insert_gaps(&name).show_items(ui, &source, &mut |key, _| Tile::new(format!("Tile {key}")));
    });
    fixture.room(Vec2::new(600.0, 300.0));
    fixture.frame(vec![pointer::moved(egui::Pos2::new(590.0, 290.0))]).settle();
    fn strokes(shapes: &[egui::Shape]) -> Vec<egui::Color32> {
        shapes
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Circle(circle) if circle.stroke.width > 0.0 => Some(circle.stroke.color),
                _ => None,
            })
            .collect()
    }
    let rest = strokes(&fixture.frame_shapes());
    assert!(!rest.is_empty(), "the gaps draw their circles");
    let gap = fixture.by_label("Insert before 1").expect("the first gap").rect;
    fixture.frame(vec![pointer::moved(gap.center())]).settle();
    let hovered = strokes(&fixture.frame_shapes());
    assert!(hovered.iter().any(|color| !rest.contains(color)), "the gap under the pointer is drawn in another colour: {rest:?} / {hovered:?}");
}

/// A grid of one row keeps every card on one line and scrolls along it: it builds the cards near its view only, the
/// wheel, End and Home move along the row, a revealed tile scrolls into view, and a bar under the row shows where the
/// view is.
#[craft_ui::testing::trial]
fn a_grid_of_one_row_scrolls_sideways_and_builds_only_the_cards_in_view() {
    let reveal = Rc::new(Cell::new(None));
    let requested = reveal.clone();
    let built = Rc::new(RefCell::new(Vec::<(usize, Rect)>::new()));
    let held = built.clone();
    let view = Rc::new(Cell::new(Rect::NOTHING));
    let shown = view.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys: Vec<usize> = (0..1000).collect();
        let source = keyed(&keys, |key| *key);
        let grid = TileGrid::new("Strip").one_row(true);
        let grid = if let Some(key) = requested.get() { grid.reveal(key) } else { grid };
        held.borrow_mut().clear();
        let out = grid.show_items(ui, &source, &mut |key, icx| {
            held.borrow_mut().push((*key, icx.rect));
            Tile::new(format!("Tile {key}"))
        });
        shown.set(out.response.response.rect);
    });
    fixture.room(Vec2::new(600.0, 300.0)).settle();
    // The tiles whole inside the grid's view, in order, and how many tiles the pass built.
    let seen = || {
        let mut inside: Vec<(usize, Rect)> = built.borrow().iter().copied().filter(|(_, rect)| view.get().expand(1.0).contains_rect(*rect)).collect();
        inside.sort_by_key(|(key, _)| *key);
        inside.dedup_by_key(|(key, _)| *key);
        inside
    };
    let count = || built.borrow().iter().map(|(key, _)| *key).collect::<std::collections::HashSet<_>>().len();

    let first = seen();
    assert_eq!(first.first().map(|(key, _)| *key), Some(0), "the row starts at the first tile");
    assert!(
        first.len() >= 2 && first.windows(2).all(|pair| pair[1].1.top() == pair[0].1.top() && pair[1].1.left() >= pair[0].1.right()),
        "one line: {first:?}"
    );
    assert!(count() < 30, "the grid builds the cards near its view, not all thousand: {}", count());
    // The bar under the row: a track as wide as the view along its bottom edge.
    let track = |shape: &egui::Shape| match shape {
        egui::Shape::Rect(rect) => (rect.rect.width() - view.get().width()).abs() < 1.0 && (rect.rect.bottom() - view.get().bottom()).abs() < 1.0,
        _ => false,
    };
    assert!(fixture.frame_shapes().iter().any(track), "a scroll bar's track lies under the row");
    assert!(first.iter().all(|(_, rect)| rect.bottom() <= view.get().bottom()), "and the cards stand above it");

    // The wheel moves along the row.
    fixture.frame(vec![pointer::moved(view.get().center())]);
    fixture.frame(vec![pointer::wheel_lines(-6.0)]).idle(3);
    let wheeled = seen();
    let from = wheeled.first().map(|(key, _)| *key).expect("tiles show after the wheel");
    assert!(from > 0, "the wheel scrolled the row sideways");
    assert_eq!(wheeled[0].1.top(), first[0].1.top(), "and not down");

    // End and Home go to the row's ends and bring their tiles in.
    fixture.click_at(wheeled[0].1.center()).idle(2);
    fixture.key(Key::End, Modifiers::NONE).idle(3);
    assert_eq!(seen().last().map(|(key, _)| *key), Some(999), "End brings the last tile into view");
    assert!(count() < 30, "still few cards: {}", count());
    fixture.key(Key::Home, Modifiers::NONE).idle(3);
    assert_eq!(seen().first().map(|(key, _)| *key), Some(0), "Home brings the first tile back");

    // A revealed tile scrolls into view along the row.
    reveal.set(Some(500));
    fixture.settle();
    reveal.set(None);
    assert!(seen().iter().any(|(key, _)| *key == 500), "the revealed tile is in view: {:?}", seen().iter().map(|(key, _)| *key).collect::<Vec<_>>());
}

/// A grid of one row is as high as its row and the bar under it, in a room shorter than that too: it has no rows to
/// scroll down to.
#[craft_ui::testing::trial]
fn a_grid_of_one_row_keeps_its_height_in_a_room_too_short_for_it() {
    use craft_ui::contract::Sizing;
    let view = Rc::new(Cell::new(Rect::NOTHING));
    let shown = view.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys: Vec<usize> = (0..1000).collect();
        let source = keyed(&keys, |key| *key);
        let grid = TileGrid::new("Strip").sizing(Sizing::FillWidth).one_row(true);
        let out = grid.show_items(ui, &source, &mut |key, _| Tile::new(format!("Tile {key}")));
        shown.set(out.response.response.rect);
    });
    fixture.room(Vec2::new(600.0, 300.0)).settle();
    let high = view.get().height();
    assert!(high > 40.0 && high < 300.0, "in a tall room the grid is as high as its row and bar: {high}");
    fixture.room(Vec2::new(600.0, 40.0)).settle();
    assert_eq!(view.get().height(), high, "and in a room shorter than the row");
}

/// A grid of one row of a thousand tiles in a 600 by 300 room, built with `with` applied and its zoom bound, and what it
/// shows.
fn one_row(with: impl Fn(TileGrid<'static, usize>) -> TileGrid<'static, usize> + 'static) -> (Fixture, Rc<RefCell<Shown>>, Rc<Cell<f64>>) {
    let zoom = Rc::new(Cell::new(TileZoom::Ladder.default_value()));
    let shown = Shown::shared();
    let (held_zoom, held) = (zoom.clone(), shown.clone());
    let mut fixture = Fixture::new(move |ui| {
        let keys: Vec<usize> = (0..1000).collect();
        let source = keyed(&keys, |key| *key);
        held.borrow_mut().tiles.clear();
        let mut value = held_zoom.get();
        // The zoom's binding lives for the pass, which `with` does not name: the grid takes it last.
        let grid: TileGrid<'_, usize> = with(TileGrid::new("Strip").one_row(true));
        let out = grid.zoom(GridZoom::Bound(Bind::bound(&mut value), TileZoom::Ladder)).show_items(ui, &source, &mut |key, icx| {
            held.borrow_mut().tiles.insert(*key, icx.rect);
            Tile::new(format!("Tile {key}"))
        });
        held_zoom.set(value);
        held.borrow_mut().view = out.response.response.rect;
    });
    fixture.room(Vec2::new(600.0, 300.0)).settle();
    (fixture, shown, zoom)
}

/// The wheel zooms a grid of one row whatever its column rule, which has no effect on it, and the tile under the pointer
/// keeps its left edge.
#[craft_ui::testing::trial]
fn a_wheel_zoom_of_one_row_keeps_the_tile_under_the_pointer_in_place() {
    for fit in [false, true] {
        let rule = if fit { ColumnRule::fit_to_view(4) } else { ColumnRule::Zoom };
        let (mut fixture, shown, zoom) = one_row(move |grid| grid.column_rule(rule));
        let view = shown.borrow().view;
        // A scrolled row, so the tile has room to move either way.
        fixture.frame(vec![pointer::moved(view.center())]);
        fixture.frame(vec![pointer::wheel_lines(-6.0)]).settle();
        let (key, before) = shown.borrow().nearest(view.center());
        assert!(key > 0, "the row is scrolled");
        fixture.frame(vec![pointer::moved(before.center())]);
        let start = zoom.get();
        fixture.frame(vec![pointer::zoom_wheel(120.0)]).settle();
        assert!(zoom.get() != start, "the wheel zoom moved the bound value from {start} (fit: {fit})");
        let after = shown.borrow().tile(key);
        assert!((after.left() - before.left()).abs() <= 1.0, "the tile keeps its left edge (fit: {fit}): {before:?} to {after:?}");
    }
}

/// A tile dragged to either end of the view of one row scrolls the row on past it, so a tile out of view can be the place
/// it is dropped at.
#[craft_ui::testing::trial]
fn a_tile_dragged_to_the_end_of_one_row_scrolls_the_row() {
    let (mut fixture, shown, _) = one_row(|grid| grid.reorder(ReorderRule::new()));
    let view = shown.borrow().view;
    fixture.frame(vec![pointer::moved(view.center())]);
    fixture.frame(vec![pointer::wheel_lines(-9.0)]).settle();
    let first_whole = |shown: &Shown| shown.tiles.iter().filter(|(_, rect)| rect.left() >= view.left()).map(|(key, _)| *key).min();
    let start = first_whole(&shown.borrow());
    let from = shown.borrow().nearest(view.center()).1.center();
    fixture.drag_hold_at(from, egui::pos2(view.right() - 3.0, from.y) - from);
    fixture.idle(90);
    let on = first_whole(&shown.borrow());
    assert!(on > start, "held at the end edge, the row scrolls on: from {start:?} to {on:?}");
    for x in [view.center().x, view.left() + 3.0] {
        fixture.frame(vec![pointer::moved(egui::pos2(x, from.y))]);
    }
    fixture.idle(90);
    let back = first_whole(&shown.borrow());
    assert!(back < on, "held at the start edge, it scrolls back: from {on:?} to {back:?}");
    fixture.release_at(egui::pos2(view.left() + 3.0, from.y));
}

/// Files held at the end edge of one row scroll it, and land in the gap last shown there, not at the one the tiles moved to
/// since. The space between two tiles stops neither.
#[craft_ui::testing::trial]
fn files_dropped_while_one_row_scrolls_land_in_the_gap_last_shown() {
    use craft_ui::contract::{DropAt, DropKind, DropPlace, OsFiles, PendingDrop};
    let mut last = 0;
    for ticks in (3..24).chain([90]) {
        let (pending, dropped, view) = (Rc::new(RefCell::new(None)), Rc::new(RefCell::new(Vec::new())), Rc::new(Cell::new(Rect::NOTHING)));
        let (held, landed, shown) = (pending.clone(), dropped.clone(), view.clone());
        let mut fixture = Fixture::new(move |ui| {
            let keys: Vec<usize> = (0..200).collect();
            let source = keyed(&keys, |key| *key);
            let between = DropKind::new(DropPlace::Between, |_: &OsFiles, _: &DropAt<usize>| true);
            let grid = TileGrid::new("Strip").one_row(true).takes_drop(between);
            let out = grid.show_items(ui, &source, &mut |key, _| Tile::new(format!("Tile {key}")));
            shown.set(out.response.response.rect);
            *held.borrow_mut() = out.response.pending_drop;
            landed.borrow_mut().extend(out.response.events.into_iter().filter_map(|event| match event {
                CollectionEvent::Dropped { at, .. } => Some(at),
                _ => None,
            }));
        });
        fixture.room(Vec2::new(600.0, 300.0)).settle();
        let edge = view.get().right_center() - Vec2::new(5.0, 0.0);
        fixture.hover_files(&["page.pdf"]);
        fixture.frame(vec![pointer::moved(edge)]).idle(ticks);
        let preview = match &*pending.borrow() {
            Some(PendingDrop::Drop(at)) => at.clone(),
            other => panic!("the hovering file has a pending gap at tick {ticks}: {other:?}"),
        };
        fixture.drop_with_bytes("page.pdf", b"%PDF");
        fixture.frame(vec![]).idle(2);
        if let DropAt::Gap { insert, .. } = &preview {
            assert!(*insert >= last, "the row scrolls on: from gap {last} to {insert} at tick {ticks}");
            last = *insert;
        }
        assert_eq!(*dropped.borrow(), [preview], "the gap seen before the release at tick {ticks}");
    }
    assert!(last > 6, "past more than one space between tiles: gap {last}");
}

/// Tiles in groups, justified tiles and a grid with tail rows or a body below the tiles do not stand in one row: `one_row`
/// leaves them wrapped, and the plain wheel scrolls them down.
#[craft_ui::testing::trial]
fn one_row_leaves_groups_tails_and_justified_tiles_wrapped() {
    const KINDS: [&str; 4] = ["groups", "tail", "tail body", "justified"];
    for kind in KINDS {
        for after in [false, true] {
            let shown = Shown::shared();
            let held = shown.clone();
            let mut fixture = Fixture::new(move |ui| {
                let keys: Vec<usize> = (0..200).collect();
                let source = keyed(&keys, |key| *key);
                let groups = [TileGroup::new(1000, 0, keys.len(), "Album")];
                let tails = [TailRow::new(1001, "Add")];
                held.borrow_mut().tiles.clear();
                let grid = TileGrid::new("Library").one_row(!after);
                let grid = match kind {
                    "groups" => grid.groups(&groups),
                    "tail" => grid.tail(&tails),
                    "tail body" => grid.tail_body(|ui| {
                        Text::new("Below the tiles").show(ui);
                    }),
                    _ => grid.justified(),
                };
                let grid = if after { grid.one_row(true) } else { grid };
                let out = grid.show_items(ui, &source, &mut |key, icx| {
                    held.borrow_mut().tiles.insert(*key, icx.rect);
                    Tile::new(format!("Tile {key}"))
                });
                held.borrow_mut().view = out.response.response.rect;
            });
            fixture.room(Vec2::new(600.0, 300.0)).settle();
            let view = shown.borrow().view;
            let tops: std::collections::HashSet<i32> = shown.borrow().tiles.values().map(|rect| rect.top() as i32).collect();
            assert!(tops.len() > 1, "the tiles wrap into rows ({kind}, one_row after: {after})");
            let first = shown.borrow().tiles.keys().copied().min();
            fixture.frame(vec![pointer::moved(view.center())]);
            fixture.frame(vec![pointer::wheel_lines(-9.0)]).settle();
            let scrolled = shown.borrow().tiles.keys().copied().min();
            assert!(scrolled > first, "the wheel scrolls them ({kind}, one_row after: {after}): {first:?} to {scrolled:?}");
        }
    }
}

/// The bar under one row takes a press where it stands after a reveal, without a move of the pointer or another event
/// between: the pass that scrolled the row asks for the one that places the bar.
#[craft_ui::testing::trial]
fn a_reveal_along_one_row_asks_for_the_pass_that_places_its_bar() {
    let reveal = Rc::new(Cell::new(None));
    let requested = reveal.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys: Vec<usize> = (0..1000).collect();
        let source = keyed(&keys, |key| *key);
        let grid = TileGrid::new("Strip").one_row(true);
        let grid = if let Some(key) = requested.take() { grid.reveal(key) } else { grid };
        let _ = grid.show_items(ui, &source, &mut |key, _| Tile::new(format!("Tile {key}")));
    });
    fixture.room(Vec2::new(600.0, 300.0)).settle();
    fixture.idle(3);
    assert!(!fixture.ctx().has_requested_repaint(), "the grid rests");
    reveal.set(Some(500));
    fixture.idle(1);
    assert!(fixture.by_label("Tile 500").is_some(), "the tile is revealed in the pass that asks for it");
    assert!(fixture.ctx().has_requested_repaint(), "and the bar's part follows in the next");
}

/// The space after a card of one row belongs to that card for a drop, also when it is wider than the card, and at any
/// scroll position. A plain hit has none there.
#[craft_ui::testing::trial]
fn the_space_after_a_card_of_one_row_is_that_cards_whatever_its_width() {
    use craft_behavior::{ItemLayout as _, ScrollPos};
    use craft_ui::tile_grid::GridLayout;
    let keys: Vec<usize> = (0..4).collect();
    let source = keyed(&keys, |key| *key);
    for (gap, inset) in [(20.0, 0.0), (20.0, 6.0), (4.0, 0.0), (0.0, 3.0)] {
        let layout = GridLayout::row(&source, inset, Vec2::new(10.0, 10.0), gap);
        for scrolled in [0.0, 7.0, 31.0] {
            let offset = ScrollPos { x: scrolled, y: 0.0 };
            for tenth in 0..1400 {
                let content = tenth as f32 / 10.0 + 0.05;
                let point = egui::pos2(content - scrolled as f32, inset + 5.0);
                let along = content - inset;
                let (card, into) = ((along / (10.0 + gap)).floor(), along.rem_euclid(10.0 + gap));
                let expected = (0.0..4.0).contains(&card).then_some(card as usize);
                let case = format!("{content} of a row with gap {gap}, inset {inset}, scrolled {scrolled}");
                assert_eq!(layout.drop_hit(point, offset), expected, "{case}");
                assert_eq!(layout.hit(point, offset), expected.filter(|_| into < 10.0), "{case}");
            }
            assert_eq!(layout.drop_hit(egui::pos2(inset + 15.0 - scrolled as f32, inset + 11.0), offset), None, "below the row");
        }
    }
}

/// A drop between the tiles of one row lands before or after a tile by the half of its width the pointer is over, with a
/// single tile in the row too. A wrapped grid one tile wide goes by the height.
#[craft_ui::testing::trial]
fn a_drop_beside_the_only_tile_of_one_row_goes_by_its_width() {
    use craft_ui::contract::{DropAt, DropKind, DropPlace, OsFiles, PendingDrop};
    for (one_row, count) in [(true, 1), (true, 2), (false, 1)] {
        for (right, lower) in [(false, false), (false, true), (true, false), (true, true)] {
            let (pending, tile) = (Rc::new(RefCell::new(None)), Rc::new(Cell::new(Rect::NOTHING)));
            let (held, shown) = (pending.clone(), tile.clone());
            let mut fixture = Fixture::new(move |ui| {
                let keys: Vec<usize> = (0..count).collect();
                let source = keyed(&keys, |key| *key);
                let between = DropKind::new(DropPlace::Between, |_: &OsFiles, _: &DropAt<usize>| true);
                let grid = TileGrid::new("Strip").one_row(one_row).takes_drop(between);
                let out = grid.show_items(ui, &source, &mut |key, icx| {
                    if *key == 0 {
                        shown.set(icx.rect);
                    }
                    Tile::new(format!("Tile {key}"))
                });
                *held.borrow_mut() = out.response.pending_drop;
            });
            // The wrapped grid has room for one column.
            fixture.room(Vec2::new(if one_row { 600.0 } else { 150.0 }, 300.0)).settle();
            let quarter = tile.get().size() / 4.0;
            let by = Vec2::new(if right { quarter.x } else { -quarter.x }, if lower { quarter.y } else { -quarter.y });
            fixture.hover_files(&["page.pdf"]);
            fixture.frame(vec![pointer::moved(tile.get().center() + by)]).idle(2);
            let insert = match &*pending.borrow() {
                Some(PendingDrop::Drop(DropAt::Gap { insert, .. })) => Some(*insert),
                _ => None,
            };
            let after = if one_row { right } else { lower };
            assert_eq!(insert, Some(usize::from(after)), "one row: {one_row}, {count} tiles, right: {right}, lower: {lower}");
        }
    }
}
