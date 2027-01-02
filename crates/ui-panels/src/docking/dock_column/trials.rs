//! Trials of `DockColumn`: the corners of columns shown as cards.
#![allow(clippy::panic, clippy::expect_used, reason = "trials assert by panicking")]

use super::card_rect;
use crate::docking::{CardInset, ColumnCards, DockColumn, DockSizes, PanelSpec};
use crate::runtime::env::{Env, Scale};
use crate::style::UiTokens;
use crate::tabs::PanelTabLook;
use crate::testing::memory::global;
use crate::testing::{Fixture, trial};
use craft_behavior::dock::{Column, DockEdge, Group};
use egui::{CornerRadius, Pos2, Rect, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// How far a painted edge may lie from the card's and still meet it, in points: the rounding to the pixel grid.
const SLACK: f32 = 0.75;

/// The size of each of the trial's two columns.
const COLUMN: Vec2 = Vec2::new(200.0, 240.0);

/// The room the fixture shows the two columns in.
const ROOM: Vec2 = Vec2::new(500.0, 400.0);

/// The minimum panel size in the scrolling and drop-region trials.
const PANEL_MINIMUM: Vec2 = Vec2::new(0.0, 80.0);

/// The most height of the limited panel in the divider trial, without the tab strip.
const PANEL_MOST_HEIGHT: f32 = 120.0;

/// The column width in the scrolling height trials.
const SCROLLING_COLUMN_WIDTH: f32 = 200.0;

/// The available width in the card-column drop-region trial.
const DROP_ROOM_WIDTH: f32 = 400.0;

fn spec(_: &u8) -> PanelSpec {
    PanelSpec::new("Tools")
}

/// What two card columns side by side in one layer paint beside tabs in `look` at interface scale `scale`, the first at
/// the window edge and the second inward of it: the filled rects, each card's rect and the cards' corner radius.
fn card_paint(look: PanelTabLook, scale: f32) -> (Vec<egui::epaint::RectShape>, Vec<Rect>, CornerRadius) {
    let seen: Rc<RefCell<(Vec<Rect>, CornerRadius)>> = Rc::default();
    let shown = Rc::clone(&seen);
    let mut fixture = Fixture::hosted(move |ui| {
        let column = Column::new(vec![Group::new(vec![0_u8], 0)]);
        let sizes = DockSizes { column_cards: ColumnCards::All, ..DockSizes::of_scope(ui) };
        let size = COLUMN;
        let mut cards = Vec::new();
        for (at, place) in [CardInset::Edge, CardInset::Gutter].into_iter().enumerate() {
            let rect = Rect::from_min_size(Pos2::new(at as f32 * size.x, 0.0), size);
            cards.push(card_rect(rect, Some(place), &sizes, DockEdge::Start, false));
            let card_column = DockColumn::new("Panels", global("dock column card corners", at), &column, &spec).card(place).tab_look(look);
            let _ = card_column.show_groups_at(ui, rect, |_, _, _, _| {});
        }
        *shown.borrow_mut() = (cards, UiTokens::corner(Env::of(ui).tokens.shape.radius.surface));
        ui.advance_cursor_after_rect(Rect::from_min_size(Pos2::ZERO, Vec2::new(2.0 * size.x, size.y)));
        None
    });
    fixture.scale(Scale::new(scale)).room(ROOM).settle();
    let shapes = fixture.frame_shapes();
    let (cards, radius) = seen.borrow().clone();
    let rects = shapes
        .into_iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(rect) if rect.fill.a() > 0 => Some(rect),
            _ => None,
        })
        .collect();
    (rects, cards, radius)
}

/// A card column's bar beside block tabs (`PanelTabLook::Block`, VectorCraft's) and the card under it keep to the
/// card's rounded top corners: every surface inside the card that reaches one of them is rounded there at least as the
/// card is, so no square corner of the card shows past the bar's. Each of two columns in one layer keeps to its own
/// card. Beside plain tabs the card alone shows, rounded alike. At interface scales 1 and 2.
#[trial]
fn a_card_columns_bar_and_card_share_the_cards_top_corners() {
    let near = |a: f32, b: f32| (a - b).abs() <= SLACK;
    for look in [PanelTabLook::Block, PanelTabLook::Plain] {
        for scale in [1.0, 2.0] {
            let (rects, cards, radius) = card_paint(look, scale);
            assert!(radius.nw > 0 && radius.ne > 0, "the cards' corners are rounded: {radius:?}");
            assert_eq!(cards.len(), 2, "both columns show");
            for (at, card) in cards.iter().enumerate() {
                let inside: Vec<_> = rects.iter().filter(|rect| card.expand(SLACK).contains_rect(rect.rect)).collect();
                let reaches = |right: bool| {
                    inside
                        .iter()
                        .filter(|rect| near(rect.rect.top(), card.top()))
                        .filter(|rect| if right { near(rect.rect.right(), card.right()) } else { near(rect.rect.left(), card.left()) })
                        .collect::<Vec<_>>()
                };
                let (left, right) = (reaches(false), reaches(true));
                assert!(!left.is_empty() && !right.is_empty(), "{look:?} at {scale}, card {at}: its top is painted: {inside:?} in {card:?}");
                for rect in left {
                    assert!(rect.corner_radius.nw >= radius.nw, "{look:?} at {scale}, card {at}: a square corner shows at its top left: {rect:?}");
                }
                for rect in right {
                    assert!(rect.corner_radius.ne >= radius.ne, "{look:?} at {scale}, card {at}: a square corner shows at its top right: {rect:?}");
                }
            }
        }
    }
}

/// The saved height of a column's last open group does not make the column scroll, since that group fills the column:
/// the column needs the same height as one whose last open group was never resized, and in that room each group keeps
/// its least height. The heights saved for the groups above it still count.
#[trial]
fn the_last_open_groups_saved_height_does_not_make_a_column_scroll() {
    use crate::docking::{ColumnBar, stacked_height};
    let sizes = DockSizes { strip: 20.0, least: 0.0, ..DockSizes::of(&egui::Context::default()) };
    let spec = |_: &u8| PanelSpec::new("Panel").limits(crate::contract::SizeLimits::at_least(PANEL_MINIMUM));
    let least = PANEL_MINIMUM.y + sizes.strip;
    // The saved heights, the minimized groups and the last open group: at the end, above a minimized group, alone.
    for (saved, minimized, last) in [
        ([Some(150.0), None, Some(500.0)], [false, false, false], 2),
        ([Some(150.0), Some(500.0), Some(500.0)], [false, false, true], 1),
        ([Some(500.0), Some(500.0), Some(500.0)], [false, true, true], 0),
    ] {
        let mut column = Column::new((1..=3).map(|panel| Group::new(vec![panel], 0)).collect());
        for (group, (height, minimized)) in column.groups.iter_mut().zip(saved.into_iter().zip(minimized)) {
            (group.height, group.minimized) = (height, minimized);
        }
        let mut unsized_last = column.clone();
        unsized_last.groups[last].height = None;
        let height = stacked_height(&column, &spec, &sizes);
        assert_eq!(height, stacked_height(&unsized_last, &spec, &sizes), "the height saved for group {last} does not count");
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(SCROLLING_COLUMN_WIDTH, height));
        let plan = super::column_plan(&column, &spec, rect, ColumnBar::Window, &sizes, Some(f32::INFINITY), |_, _| None);
        assert!((plan.heights.iter().sum::<f32>() - height).abs() < 0.01, "the groups fill the body: {:?}", plan.heights);
        for (at, group) in column.groups.iter().enumerate().filter(|(_, group)| !group.minimized) {
            let floor = if at == last { least } else { group.height.unwrap_or(least) };
            assert!(plan.heights[at] >= floor - 0.01, "group {at} keeps {floor}: {:?}", plan.heights);
        }
    }
}

/// A body sized to its groups counts the height saved for the last open group below another open one. A group open alone
/// has no divider to change its height, so its saved height leaves no blank room.
#[trial]
fn a_body_sized_to_its_groups_counts_the_last_groups_saved_height_below_another() {
    use crate::docking::{stacked_height, stacked_saved_height};
    let sizes = DockSizes { strip: 20.0, least: 0.0, ..DockSizes::of(&egui::Context::default()) };
    let spec = |_: &u8| PanelSpec::new("Panel").limits(crate::contract::SizeLimits::at_least(PANEL_MINIMUM));
    let mut column = Column::new((1..=2).map(|panel| Group::new(vec![panel], 0)).collect());
    (column.groups[0].height, column.groups[1].height) = (Some(150.0), Some(500.0));
    assert_eq!(stacked_saved_height(&column, &spec, &sizes), 650.0);
    column.groups[0].minimized = true;
    assert_eq!(stacked_saved_height(&column, &spec, &sizes), stacked_height(&column, &spec, &sizes), "above a minimized group");
    column.groups.remove(0);
    assert_eq!(stacked_saved_height(&column, &spec, &sizes), PANEL_MINIMUM.y + sizes.strip, "alone");
}

/// The body of a docked group keeps the height its panel asks for when an app sets a room under the headers of
/// containers: the group grows by it.
#[trial]
fn a_docked_body_keeps_its_height_under_a_header_gap() {
    use crate::contract::{ContainerStyle, ShowContainer as _};
    use crate::docking::{DockGroup, DockHeights, PanelKey, PanelTitle, Titles};
    const GAP: &crate::style::Adjust<ContainerStyle> = &crate::style::Adjust::new("test.dock.header-gap", |style, _| style.header_gap = Some(23.0));
    let body = |scope: fn(&mut crate::runtime::env::Overrides)| {
        let seen = Rc::new(RefCell::new(0.0));
        let out = Rc::clone(&seen);
        let mut fixture = Fixture::hosted(move |ui| {
            let spec = |_: &u8| PanelSpec::new("Panel").heights(DockHeights::new(100.0));
            let column = Column::new(vec![Group::new(vec![0_u8], 0), Group::new(vec![1], 0)]);
            crate::runtime::env::with_env(ui, scope, |ui| {
                let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(SCROLLING_COLUMN_WIDTH, ROOM.y));
                let _ =
                    DockColumn::new("Panels", global("dock column header gap", 0), &column, &spec).show_groups_at(ui, rect, |group, rect, ui, _| {
                        let Some(panel) = group.active_panel().copied() else { return };
                        let key = PanelKey::of(&panel);
                        DockGroup::new(panel, Titles::from_content(vec![PanelTitle::new(key, "Panel")]), key).show_at(ui, rect, |ui, _| {
                            if panel == 0 {
                                *out.borrow_mut() = ui.max_rect().height();
                            }
                        });
                    });
            });
            None
        });
        fixture.room(ROOM).settle();
        seen.take()
    };
    let (plain, spaced) = (
        body(|_| ()),
        body(|scope| {
            scope.adjust(GAP);
        }),
    );
    assert!(plain.is_normal() && (spaced - plain).abs() <= SLACK, "the body is {spaced} high under the gap, from {plain}");
}

/// A saved height remains a floor while scrolling, even when another group's compact height competes for room.
#[trial]
fn scrolling_columns_preserve_saved_height_floors() {
    use crate::docking::{ColumnBar, DockHeights, stacked_height};
    let sizes = DockSizes { strip: 20.0, least: 0.0, ..DockSizes::of(&egui::Context::default()) };
    let spec = |panel: &u8| {
        let spec = PanelSpec::new("Panel").limits(crate::contract::SizeLimits::at_least(PANEL_MINIMUM));
        if *panel == 2 { spec.heights(DockHeights::new(380.0).compact(380.0)) } else { spec }
    };
    for saved_at in [0, 1] {
        for saved in [Some(400.0), Some(f32::NAN), Some(f32::INFINITY), Some(-1.0), None] {
            let mut column = Column::new(vec![Group::new(vec![1], 0), Group::new(vec![2], 0), Group::new(vec![3], 0)]);
            column.groups[saved_at].height = saved;
            let height = stacked_height(&column, &spec, &sizes);
            let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(SCROLLING_COLUMN_WIDTH, height));
            let plan = super::column_plan(&column, &spec, rect, ColumnBar::Window, &sizes, Some(f32::INFINITY), |_, _| None);
            let floor = saved.filter(|h| h.is_finite()).unwrap_or(100.0).max(100.0);
            assert!(plan.heights[saved_at] >= floor, "saved group {saved_at} keeps {floor}: {:?}", plan.heights);
            assert!(plan.heights.iter().all(|height| *height >= 100.0), "unsaved groups keep their minimums");
            assert!(plan.heights.iter().sum::<f32>() <= height + 0.01, "groups fit the allocated content");
            if saved_at == 0 && saved == Some(400.0) {
                let fitting = super::column_plan(&column, &spec, rect, ColumnBar::Window, &sizes, None, |_, _| None);
                assert!(fitting.heights[0] < floor, "ordinary fitting layout retains its shrink behavior");
            }
            column.groups[saved_at].minimized = true;
            let height = stacked_height(&column, &spec, &sizes);
            let rect = rect.with_max_y(height);
            let plan = super::column_plan(&column, &spec, rect, ColumnBar::Window, &sizes, Some(f32::INFINITY), |_, _| None);
            assert_eq!(plan.heights[saved_at], sizes.strip, "a minimized group ignores its saved height");
        }
    }
}

/// Partial drops into card columns use the scrolling fallback when only the card insets cause overflow.
#[trial]
fn card_column_drop_regions_account_for_vertical_insets() {
    use crate::docking::{Placing, placed_rect, stacked_height};
    use craft_behavior::dock::{Floating, Layout, Node};
    let spec = |_: &u8| PanelSpec::new("Panel").limits(crate::contract::SizeLimits::at_least(PANEL_MINIMUM));
    let column = Column::new(vec![Group::new(vec![1], 0), Group::new(vec![2], 0)]);
    let sizes = DockSizes { card: 10.0, column_cards: ColumnCards::All, ..DockSizes::of(&egui::Context::default()) };
    let height = stacked_height(&column, &spec, &sizes) + sizes.bar;
    let layout = Layout::new(Some(Node::dock(DockEdge::End, vec![column.clone()])), Vec::new());
    for rtl in [false, true] {
        for extra in [0.0, sizes.card, 2.0 * sizes.card, 3.0 * sizes.card] {
            let room = Rect::from_min_size(Pos2::ZERO, Vec2::new(DROP_ROOM_WIDTH, height + extra));
            let placing = Placing::new(sizes, &spec, &|_| false);
            assert_eq!(placed_rect(&layout, &[1], room, &placing, rtl).is_some(), extra >= 2.0 * sizes.card);
            assert!(placed_rect(&layout, &[1, 2], room, &placing, rtl).is_some(), "whole columns keep their cell mark");
            let plain = Placing::new(DockSizes { column_cards: ColumnCards::None, ..sizes }, &spec, &|_| false);
            assert!(placed_rect(&layout, &[1], room, &plain, rtl).is_some(), "uncarded groups fit");
            let floating = Layout::new(None, vec![Floating::new(7, column.clone(), room)]);
            assert!(placed_rect(&floating, &[1], room, &placing.window(7), rtl).is_some(), "floating windows have no column card");
        }
        let short = Rect::from_min_size(Pos2::ZERO, Vec2::new(DROP_ROOM_WIDTH, height - 1.0));
        let plain = Placing::new(DockSizes { column_cards: ColumnCards::None, ..sizes }, &spec, &|_| false);
        assert!(placed_rect(&layout, &[1], short, &plain, rtl).is_none(), "ordinary overflow also uses the fallback");
    }
}

/// A saved layout height does not prevent the user from deliberately reducing it with a divider.
#[trial]
fn scrolling_saved_heights_can_be_resized() {
    use crate::docking::{ColumnBar, stacked_height};
    let sizes = DockSizes { strip: 20.0, least: 0.0, ..DockSizes::of(&egui::Context::default()) };
    let spec = |_: &u8| PanelSpec::new("Panel").limits(crate::contract::SizeLimits::at_least(PANEL_MINIMUM));
    let mut column = Column::new(vec![Group::new(vec![1], 0), Group::new(vec![2], 0)]);
    column.groups[0].height = Some(400.0);
    let room = Rect::from_min_size(Pos2::ZERO, Vec2::new(SCROLLING_COLUMN_WIDTH, stacked_height(&column, &spec, &sizes)));
    let mut plan = super::column_plan(&column, &spec, room, ColumnBar::Window, &sizes, Some(f32::INFINITY), |_, _| None);
    let original = plan.heights.clone();
    plan.move_divider(0, -50.0);
    assert!(plan.heights[0] < original[0] && plan.heights[1] > original[1], "a deliberate move reduces the saved height");
    plan.move_divider(0, -1000.0);
    assert!(plan.heights[0] >= 100.0, "the panel minimum still bounds the drag");
    let shortened = plan.heights[0];
    plan.move_divider(0, 50.0);
    assert!(plan.heights[0] > shortened, "the divider moves back in the other direction");
    assert!((plan.heights.iter().sum::<f32>() - room.height()).abs() < 0.01, "resizing keeps the total height");
}

/// A band's drop line, registered inside a scrolled column's view, keeps only the part the view shows; a line the view
/// does not show is no line, and one outside any view stays whole.
#[trial]
fn a_bands_drop_line_keeps_the_part_the_column_view_shows() {
    use crate::docking::{DockSpot, DockTargets};
    use craft_behavior::DockSide;
    let dock = crate::runtime::memory::unique("clipped band lines");
    let seen: Rc<RefCell<Vec<Option<Rect>>>> = Rc::default();
    let answers = Rc::clone(&seen);
    let view = Rect::from_min_max(Pos2::new(10.0, 120.0), Pos2::new(210.0, 200.0));
    // The column edge lines run the column's whole height, the view shows 120 to 200 of it.
    let column = |x: f32| Rect::from_x_y_ranges(x..=x, 60.0..=300.0);
    let band = |x: f32| Rect::from_x_y_ranges((x - 4.0)..=(x + 4.0), 60.0..=300.0);
    let probes = [Pos2::new(10.0, 160.0), Pos2::new(10.0, 80.0), Pos2::new(400.0, 160.0), Pos2::new(400.0, 80.0)];
    let mut fixture = Fixture::new(move |ui| {
        let line = |at: &Pos2| DockTargets::<u8>::landing(ui.ctx(), dock, *at, None).and_then(|landing| landing.line);
        *answers.borrow_mut() = probes.iter().map(line).collect();
        DockTargets::<u8>::register_clip(ui.ctx(), dock, Some(view));
        DockTargets::register_band(ui.ctx(), dock, DockSpot::column(1u8, DockSide::Start), band(10.0), column(10.0), 4.0);
        DockTargets::<u8>::register_clip(ui.ctx(), dock, None);
        DockTargets::register_band(ui.ctx(), dock, DockSpot::column(2u8, DockSide::Start), band(400.0), column(400.0), 4.0);
    });
    fixture.room(ROOM).settle();
    let whole = column(400.0);
    let shown = Rect::from_x_y_ranges(10.0..=10.0, 120.0..=200.0);
    assert_eq!(*seen.borrow(), vec![Some(shown), None, Some(whole), Some(whole)]);
}

/// In a scrolling column a divider moves down past the minimum of the last group, and the groups get longer than the
/// body, so a group made shorter can be made taller again. In a column whose groups fit, the last group's minimum stops
/// it. Room a scrolling body has to spare goes to the last group alone, also beside a group that was never resized.
#[trial]
fn a_scrolling_columns_divider_lengthens_the_column() {
    use crate::docking::{ColumnBar, DockHeights, stacked_height};
    let sizes = DockSizes { strip: 20.0, least: 0.0, ..DockSizes::of(&egui::Context::default()) };
    let spec = |panel: &u8| {
        let spec = PanelSpec::new("Panel").limits(crate::contract::SizeLimits::at_least(PANEL_MINIMUM));
        if *panel == 1 { spec.heights(DockHeights::new(300.0)) } else { spec }
    };
    let mut column = Column::new(vec![Group::new(vec![1], 0), Group::new(vec![2], 0), Group::new(vec![3], 0)]);
    column.groups[1].height = Some(200.0);
    let height = stacked_height(&column, &spec, &sizes);
    let room = Rect::from_min_size(Pos2::ZERO, Vec2::new(SCROLLING_COLUMN_WIDTH, height));
    let planned = |room: Rect, scrolls: bool| {
        super::column_plan(&column, &spec, room, ColumnBar::Window, &sizes, scrolls.then_some(f32::INFINITY), |_, _| None)
    };
    let least = planned(room, true).heights;
    let spare = planned(room.with_max_y(height + 60.0), true).heights;
    assert_eq!(spare[..2], least[..2], "the groups above the last take no spare room");
    assert!(spare[2] > least[2], "the last group takes it: {least:?} to {spare:?}");
    for (scrolls, grows) in [(true, true), (false, false)] {
        let mut plan = planned(room, scrolls);
        let before = plan.heights.clone();
        plan.move_divider(1, 40.0);
        assert_eq!(plan.heights[1] > before[1], grows, "scrolls {scrolls}: {before:?} to {:?}", plan.heights);
        assert_eq!(plan.heights[2], before[2], "scrolls {scrolls}: the last group keeps its minimum");
    }
    // The divider above it moves within the column's height, so a drag past every minimum and back restores the heights.
    let mut plan = planned(room, true);
    plan.move_divider(0, 40.0);
    assert!(plan.heights[0] > least[0], "the divider moves");
    plan.move_divider(0, 1000.0);
    assert!((plan.heights.iter().sum::<f32>() - room.height()).abs() < 0.01, "the total stays: {:?}", plan.heights);
    plan.move_divider(0, least[0] - plan.heights[0]);
    assert!(plan.heights.iter().zip(&least).all(|(back, least)| (back - least).abs() < 0.01), "{least:?} to {:?}", plan.heights);
}

/// A divider stops where a group is at its most height, and the heights it gives are those the column shows once they are
/// saved. In a scrolling column the last group takes the room a drag frees past its most height, as far as the release
/// leaves the divider where it is, and a height saved over the most height of a group counts as that.
#[trial]
fn a_divider_stops_at_the_most_height_of_a_group() {
    use crate::contract::SizeLimits;
    use crate::docking::{ColumnBar, stacked_height};
    let sizes = DockSizes { strip: 20.0, least: 0.0, ..DockSizes::of(&egui::Context::default()) };
    let spec = |panel: &u8| {
        let most = Vec2::new(SizeLimits::BOUND, PANEL_MOST_HEIGHT);
        let limits = if *panel == 1 { SizeLimits::new(PANEL_MINIMUM, most) } else { SizeLimits::at_least(PANEL_MINIMUM) };
        PanelSpec::new("Panel").limits(limits)
    };
    // `view` is the height of the view a scrolling column shows in.
    let planned = |column: &Column<u8>, height: f32, view: Option<f32>| {
        let room = Rect::from_min_size(Pos2::ZERO, Vec2::new(SCROLLING_COLUMN_WIDTH, height));
        let scroll = super::scrolled_past((view.is_some(), view), room);
        super::column_plan(column, &spec, room, ColumnBar::Window, &sizes, scroll, |_, _| None)
    };
    let stacked = |panels: [u8; 2]| Column::new(panels.map(|panel| Group::new(vec![panel], 0)).to_vec());
    // The panels from the top, a drag that would make panel 1 taller, one that makes it lower, and the heights before and
    // after the second.
    for (panels, taller, lower, before, after) in
        [([1, 2], 50.0, -20.0, [140.0, 260.0], [120.0, 280.0]), ([2, 1], -50.0, 20.0, [260.0, 140.0], [280.0, 120.0])]
    {
        let mut column = stacked(panels);
        let mut plan = planned(&column, 400.0, None);
        assert_eq!(plan.heights, before, "{panels:?}: panel 1 opens at its most height");
        plan.move_divider(0, taller);
        assert_eq!(plan.heights, before, "{panels:?}: the divider does not make panel 1 taller");
        plan.move_divider(0, lower);
        assert_eq!(plan.heights, after, "{panels:?}: the divider makes panel 1 lower");
        column.groups[0].height = Some(plan.heights[0]);
        assert_eq!(planned(&column, 400.0, None).heights, after, "{panels:?}: the saved height shows the same");
    }
    // The view, where a drag 100 points up puts the divider, and the last group in the view after the release.
    for (view, above, last) in [(450.0, 310.0, 140.0), (200.0, 300.0, 100.0)] {
        let mut column = stacked([2, 1]);
        column.groups[0].height = Some(400.0);
        let mut plan = planned(&column, stacked_height(&column, &spec, &sizes), Some(view));
        assert_eq!(plan.heights, [400.0, 100.0], "view {view}: the scrolling column keeps the saved height");
        plan.move_divider(0, -100.0);
        assert_eq!(plan.heights, [above, 500.0 - above], "view {view}: the last group takes the room the drag frees");
        column.groups[0].height = Some(above);
        let least = stacked_height(&column, &spec, &sizes);
        let released = if least > view { planned(&column, least, Some(view)) } else { planned(&column, view, None) };
        assert_eq!(released.heights, [above, last], "view {view}: the release leaves the divider where the drag put it");
    }
    let mut column = stacked([1, 2]);
    column.groups[0].height = Some(700.0);
    assert_eq!(stacked_height(&column, &spec, &sizes), 240.0, "the saved height counts as the most height");
}

/// The height of a view limits how far the last group of a scrolling column grows in a drag. One that is negative or not
/// finite counts as not known and sets no limit.
#[trial]
fn a_view_height_that_is_no_height_counts_as_not_known() {
    let column = Rect::from_min_size(Pos2::ZERO, ROOM);
    let unknown = f32::INFINITY;
    for (view, past) in [
        (Some(ROOM.y - 50.0), 50.0),
        (Some(0.0), ROOM.y),
        (Some(ROOM.y + 50.0), 0.0),
        (None, unknown),
        (Some(-1.0), unknown),
        (Some(f32::NAN), unknown),
        (Some(f32::INFINITY), unknown),
    ] {
        assert_eq!(super::scrolled_past((true, view), column), Some(past), "view {view:?}");
        assert_eq!(super::scrolled_past((false, view), column), None, "view {view:?}: a column that does not scroll");
    }
}

/// A rounding error between a column's room and the height its groups need does not start a scroll; a shortfall that
/// shows does.
#[trial]
fn a_rounding_error_does_not_start_a_scroll() {
    use crate::docking::column_scrolls;
    let room = 731.2_f32;
    assert!(!column_scrolls(room, room));
    assert!(!column_scrolls(room + 0.001, room), "a rounding error");
    assert!(column_scrolls(room + 1.0, room), "a point too many");
}
