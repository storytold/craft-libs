//! Trials of `ToolRail`: its columns for a width, its measure, a short room, its glyph role, its captions and its grid
//! in a scope of its own; and the search of its drawer.
#![allow(clippy::panic, clippy::expect_used, reason = "trials assert by panicking")]

use super::super::FlyoutButton;
use super::drag::{RailDrop, SlotDrop};
use super::stories::tools;
use super::{DropAt, LastUsed, RailDensity, RailFooter, ToolDrag, ToolRail, ToolSlot};
use crate::buttons::{Button, IconButton};
use crate::contract::Gap;
use crate::contract::Props as _;
use crate::contract::Show as _;
use crate::contract::ShowContainer as _;
use crate::contract::Tracked;
use crate::contract::{DropMark, DropTarget as _};
use crate::display::Text;
use crate::docking::{DockGrid, DockSizes};
use crate::layout_components::{Row, Stack};
use crate::menu::MenuIconScale;
use crate::runtime::env::{Direction, ThemeScope};
use crate::style::StyleCx;
use crate::testing::pointer::secondary;
use crate::testing::pointer::{moved, wheel};
use crate::testing::relations::{above, equals_token, grows_with};
use crate::testing::{Fixture, MemoRun, last_frame_derived_builds, last_frame_memo_runs, last_pass_memo_key_bytes, trial};
use craft_behavior::{DropOperation, IconId, Proposal};
use craft_theme::{ControlSize, Size};
use egui::{Key, Modifiers, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The slots of the trials: one tool each, labelled Move, Brush, Pencil, Eraser and Clone Stamp.
const LABELS: [&str; 5] = ["Move", "Brush", "Pencil", "Eraser", "Clone Stamp"];

fn slots() -> Vec<ToolSlot<u8>> {
    (0..5_u8).map(|id| ToolSlot::new(u32::from(id), tools(&[id]))).collect()
}

/// The bounds of the node labelled `label`.
fn rect(fixture: &Fixture, label: &str) -> Rect {
    fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown")).rect
}

/// How many columns the buttons of the rail stand in: the distinct left edges.
fn columns_of(fixture: &Fixture) -> usize {
    let mut lefts: Vec<f32> = Vec::new();
    for label in LABELS {
        let left = rect(fixture, label).left();
        if !lefts.iter().any(|seen| (seen - left).abs() < 1.0) {
            lefts.push(left);
        }
    }
    lefts.len()
}

/// A rail in a room `width` wide and `height` high with a one-button footer, and the size `measure_rail` gives it at
/// that width in the same pass.
fn rail_in(width: f32, height: f32) -> (Fixture, Rc<Cell<Vec2>>) {
    let measured = Rc::new(Cell::new(Vec2::ZERO));
    let report = Rc::clone(&measured);
    let (slots, last) = (Tracked::new(slots()), Tracked::new(LastUsed::default()));
    let mut fixture = Fixture::new(move |ui| {
        let size = ToolRail::new("Tools", &slots, &0, &last).measure_rail(ui, width, |ui, _| {
            Button::new("Foot").show(ui);
        });
        report.set(size);
        ToolRail::new("Tools", &slots, &0, &last).show_rail(ui, |ui, _| {
            Button::new("Foot").show(ui);
        });
    });
    fixture.room(Vec2::new(width, height)).settle();
    (fixture, measured)
}

/// The rail lays out the most whole columns its width holds: a width of n steps shows n columns, a width a pixel short
/// of them one fewer, and a wider one no more columns than the rail has cells.
#[trial]
fn a_tool_rail_lays_out_the_most_whole_columns_its_width_holds() {
    let grid = DockGrid::rail(LABELS.len()).resolved(&DockSizes::of(Fixture::new(|_| {}).ctx()));
    for steps in 1..=3_u16 {
        let (fixture, _) = rail_in(grid.width(steps), 800.0);
        assert_eq!(columns_of(&fixture), usize::from(steps), "a width of {steps} steps shows {steps} columns");
        let rail = rect(&fixture, "Tools");
        assert!(near(rail.width(), grid.width(steps)), "{steps} steps: the rail is as wide as its columns: {rail:?}");
        if steps > 1 {
            let (short, _) = rail_in(grid.width(steps) - 1.0, 800.0);
            assert_eq!(columns_of(&short), usize::from(steps) - 1, "a width short of {steps} steps shows one column fewer");
        }
    }
    let (wide, _) = rail_in(grid.width(grid.most) * 2.0, 800.0);
    assert_eq!(columns_of(&wide), LABELS.len(), "a wide room fills one row");
}

/// A dense rail's buttons are smaller than a regular rail's, and its dock grid narrows with them: at the dense grid's
/// width of two steps the dense rail shows two columns, as wide as that grid, where a regular rail fits one.
#[trial]
fn a_dense_rail_and_its_grid_narrow_together() {
    let ctx = Fixture::new(|_| {}).ctx().clone();
    let sizes = DockSizes::of(&ctx);
    let (regular, dense) = (DockGrid::rail(LABELS.len()).resolved(&sizes), DockGrid::rail(LABELS.len()).density(RailDensity::Dense).resolved(&sizes));
    assert!(dense.width(2) < regular.width(2), "the dense grid is narrower: {dense:?} against {regular:?}");
    let shown = |density: RailDensity| {
        let (slots, last) = (Tracked::new(slots()), Tracked::new(LastUsed::default()));
        let mut fixture = Fixture::new(move |ui| {
            ToolRail::new("Tools", &slots, &0, &last).density(density).show_rail(ui, |_, _| {});
        });
        fixture.room(Vec2::new(dense.width(2), 800.0)).settle();
        (columns_of(&fixture), rect(&fixture, "Tools"), rect(&fixture, "Move"))
    };
    let ((dense_columns, rail, dense_button), (regular_columns, _, regular_button)) = (shown(RailDensity::Dense), shown(RailDensity::Regular));
    assert_eq!(dense_columns, 2, "the dense rail fills its grid's two steps");
    assert!(near(rail.width(), dense.width(2)), "the dense rail is as wide as its grid: {rail:?}");
    assert!(regular_columns < dense_columns, "a regular rail fits fewer columns in the same width");
    assert!(dense_button.width() < regular_button.width(), "a dense button ({dense_button:?}) is smaller than a regular one ({regular_button:?})");
}

/// A scaled rail's buttons grow with its percentage, dense or not, and its dock grid with them: at the scaled grid's
/// width of two steps the scaled rail shows two columns, as wide as that grid, and the gap between two buttons stays
/// the unscaled rail's.
#[trial]
fn a_scaled_rail_and_its_grid_grow_together() {
    let ctx = Fixture::new(|_| {}).ctx().clone();
    let sizes = DockSizes::of(&ctx);
    let grid = |density: RailDensity| DockGrid::rail(LABELS.len()).density(density).resolved(&sizes);
    let shown = |density: RailDensity| {
        let (slots, last) = (Tracked::new(slots()), Tracked::new(LastUsed::default()));
        let mut fixture = Fixture::new(move |ui| {
            ToolRail::new("Tools", &slots, &0, &last).density(density).show_rail(ui, |_, _| {});
        });
        fixture.room(Vec2::new(grid(density).width(2), 800.0)).settle();
        assert_eq!(columns_of(&fixture), 2, "{density:?}: the rail fills its grid's two steps");
        let rail = rect(&fixture, "Tools");
        assert!(near(rail.width(), grid(density).width(2)), "{density:?}: the rail is as wide as its grid: {rail:?}");
        let (first, second) = (rect(&fixture, "Move"), rect(&fixture, "Brush"));
        (first.width(), second.left() - first.right())
    };
    for base in [RailDensity::Regular, RailDensity::Dense] {
        let ((button, gap), (large, large_gap), (largest, _)) = (shown(base), shown(base.scaled(125)), shown(base.scaled(150)));
        assert!(button < large && large < largest, "{base:?}: the button follows the percentage: {button}, {large}, {largest}");
        assert!(near(gap, large_gap), "{base:?}: the gap keeps its size: {gap} against {large_gap}");
        assert!(grid(base.scaled(150)).width(1) > grid(base).width(1), "{base:?}: one column widens too");
    }
    let (dense, regular) = (shown(RailDensity::Dense.scaled(150)).0, shown(RailDensity::Regular.scaled(150)).0);
    assert!(dense < regular, "a dense rail stays the tighter one when both are scaled: {dense} against {regular}");
}

/// Each column of a scaled rail's grid holds the button the rail draws, at sizes that leave the scaled side next to a
/// half point: a control height of 31.6 at 125 percent is 39.5, and rounds to 40 for the button and the grid alike. The
/// sides the percentages start from are the tokens' own: a dense button is a control high, and a regular one a rail
/// button less the tight gap.
#[trial]
fn a_scaled_rails_grid_rounds_its_button_as_the_rail_does() {
    const GAP: f32 = 0.5;
    let mut sizes = craft_theme::AppSizes::default();
    sizes.all.insert("size.control.md".to_owned(), craft_theme::SizeValue::Number(31.6));
    sizes.all.insert("space.gap.tight".to_owned(), craft_theme::SizeValue::Number(GAP));
    let mut root = crate::runtime::env::RootEnv::default();
    root.sizes = std::sync::Arc::new(sizes);
    let mut fixture = Fixture::new(|_| {});
    fixture.root(root).settle();
    let sizes = DockSizes::of(fixture.ctx());
    let button = |density: RailDensity| StyleCx::with_root(fixture.ctx(), |cx| density.button(cx.tokens));
    let (control, regular) = StyleCx::with_root(fixture.ctx(), |cx| {
        let size = &cx.tokens.size;
        (size.control.md, size.rail.button - cx.tokens.space.gap.tight)
    });
    for (base, side) in [(RailDensity::Regular, regular), (RailDensity::Dense, control)] {
        let unscaled = button(base.scaled(100));
        assert!(same(unscaled, side), "{base:?}: the button at 100 percent has the tokens' side: {unscaled} against {side}");
    }
    let (rounded, unrounded) = (button(RailDensity::Dense.scaled(125)), control * 1.25);
    assert!(rounded > unrounded && same(rounded, unrounded.ceil()), "the button rounds up from the half point: {rounded} from {unrounded}");
    for base in [RailDensity::Regular, RailDensity::Dense] {
        for percent in [100, 125, 150] {
            let density = base.scaled(percent);
            let grid = DockGrid::rail(LABELS.len()).density(density).resolved(&sizes);
            let (step, needed) = (grid.width(2) - grid.width(1), button(density) + GAP);
            assert!(same(step, needed), "{density:?}: a further column is a button and its gap: {step} against {needed}");
        }
    }
}

/// A density scaled to 100 percent is the unscaled one, scaling a scaled density starts from the unscaled side, and a
/// percentage outside 100 to 300 becomes the nearer end.
#[trial]
fn a_rail_density_scales_from_its_unscaled_side_within_its_range() {
    for base in [RailDensity::Regular, RailDensity::Dense] {
        assert_eq!(base.scaled(150).scaled(100), base);
        assert_eq!(base.scaled(150).scaled(125), base.scaled(125));
        assert_eq!(base.scaled(0).percent(), 100);
        assert_eq!(base.scaled(u16::MAX).percent(), 300);
    }
}

/// A scaled side is in whole points and never smaller than the unscaled one: 31.1 at 101 percent is 31.4, and becomes 32.
#[trial]
fn a_scaled_rail_side_is_never_under_the_unscaled_one() {
    let slight = RailDensity::Dense.scaled(101).scale(31.1);
    assert!(same(slight, 32.0), "a slightly scaled side rounds away from the unscaled one: {slight}");
}

/// The Edit Toolbar button is as large as the tool buttons beside it, scaled or not, and stands where it stands while the
/// toolbar is not edited. A click on it is reported once.
#[trial]
fn the_edit_toolbar_button_keeps_its_size_and_place_while_edited() {
    for density in [RailDensity::Regular, RailDensity::Dense].into_iter().flat_map(|base| [base, base.scaled(150)]) {
        let places = [false, true].map(|editing| {
            let clicks = Rc::new(Cell::new(0_usize));
            let seen = Rc::clone(&clicks);
            let (slots, last) = (Tracked::new(slots()), Tracked::new(LastUsed::default()));
            let mut fixture = Fixture::new(move |ui| {
                let rail = ToolRail::new("Tools", &slots, &0, &last).density(density).edit_toolbar("Edit Toolbar");
                let rail = if editing { rail.editing() } else { rail };
                let out = rail.show_rail(ui, |_, _| {});
                seen.set(seen.get() + usize::from(out.edit_toolbar_clicked));
            });
            fixture.room(Vec2::new(200.0, 800.0)).settle();
            let (tool, edit) = (rect(&fixture, "Move"), rect(&fixture, "Edit Toolbar"));
            let as_large = same(edit.width(), tool.width()) && same(edit.height(), tool.height());
            assert!(as_large, "{density:?}, editing {editing}: the edit button {edit:?} is as large as a tool's {tool:?}");
            fixture.click_at(edit.center()).settle();
            assert_eq!(clicks.get(), 1, "{density:?}, editing {editing}: the click is reported once");
            edit
        });
        assert!(near(places[0].min.distance(places[1].min), 0.0), "{density:?}: the button stays in its place: {places:?}");
    }
}

/// The rows of a flyout under an unscaled rail follow the icon scale its scope sets, as the scope's other menus do.
#[trial]
fn an_unscaled_rails_flyout_rows_keep_the_scopes_icon_scale() {
    let row = |scale: MenuIconScale| {
        let (slots, last) = (Tracked::new(vec![ToolSlot::new(0, tools(&[1, 2]))]), Tracked::new(LastUsed::default()));
        let mut fixture = Fixture::new(move |ui| {
            ToolRail::new("Tools", &slots, &1, &last).show_rail(ui, |_, _| {});
        });
        fixture.root_value(scale).room(Vec2::new(400.0, 400.0)).settle();
        let button = rect(&fixture, "Brush").center();
        fixture.frame(vec![secondary(button, true), secondary(button, false)]);
        fixture.settle();
        rect(&fixture, "Pencil").height()
    };
    let (regular, large) = (row(MenuIconScale::default()), row(MenuIconScale::new(200)));
    assert!(large > regular, "the row follows the scope's icon scale: {large} against {regular}");
}

/// The rows of a slot's flyout grow with the rail they open from: their larger icons make them higher.
#[trial]
fn a_scaled_rails_flyout_rows_grow_with_it() {
    let row = |density: RailDensity| {
        let (slots, last) = (Tracked::new(vec![ToolSlot::new(0, tools(&[1, 2]))]), Tracked::new(LastUsed::default()));
        let mut fixture = Fixture::new(move |ui| {
            ToolRail::new("Tools", &slots, &1, &last).density(density).show_rail(ui, |_, _| {});
        });
        fixture.room(Vec2::new(400.0, 400.0)).settle();
        let button = rect(&fixture, "Brush").center();
        fixture.frame(vec![secondary(button, true), secondary(button, false)]);
        fixture.settle();
        rect(&fixture, "Pencil").height()
    };
    let (regular, large) = (row(RailDensity::Regular), row(RailDensity::Regular.scaled(150)));
    assert!(large > regular, "the row's height grows: {large} against {regular}");
}

/// The measure at a width is the size the rail shows at it: exactly its rows plus the footer between equal paddings,
/// and fewer columns need more rows.
#[trial]
fn a_tool_rail_measures_its_rows_plus_its_footer_at_a_width() {
    let grid = DockGrid::rail(LABELS.len()).resolved(&DockSizes::of(Fixture::new(|_| {}).ctx()));
    let mut heights = Vec::new();
    for steps in [1_u16, 2] {
        let (fixture, measured) = rail_in(grid.width(steps), 800.0);
        let (rail, foot, first) = (rect(&fixture, "Tools"), rect(&fixture, "Foot"), rect(&fixture, "Move"));
        let size = measured.get();
        assert!(near(size.y, rail.height()), "{steps} steps: the measure ({size:?}) is the shown rail ({rail:?})");
        assert!(near(size.x, rail.width()), "{steps} steps: the measure is as wide as the shown rail");
        let (top, bottom) = (first.top() - rail.top(), rail.bottom() - foot.bottom());
        assert!(near(top, bottom), "{steps} steps: the rows and the footer fill the rail between equal paddings ({top} above, {bottom} below)");
        heights.push(size.y);
    }
    assert!(grows_with(heights[1], heights[0]), "one column is taller than two: {heights:?}");
}

/// When the room is too short for every row, the footer stays in view at the bottom and the rows scroll in the room
/// above it, down to a room smaller than one scroll region's usual least height.
#[trial]
fn in_a_short_room_the_rows_scroll_above_the_footer_that_stays_in_view() {
    let grid = DockGrid::rail(LABELS.len()).resolved(&DockSizes::of(Fixture::new(|_| {}).ctx()));
    for height in [160.0, 100.0] {
        let (mut fixture, measured) = rail_in(grid.width(1), height);
        let foot = rect(&fixture, "Foot");
        assert!(foot.bottom() <= height, "{height}: the footer is in the room: {foot:?}");
        assert!(measured.get().y > height, "{height}: the rows do not fit the room");
        let first = rect(&fixture, "Move");
        assert!(first.top() < foot.top(), "{height}: the first button is above the footer: {first:?}");
        assert!(rect(&fixture, "Clone Stamp").bottom() > foot.top(), "{height}: the last button starts out of view");
        // The bar lies in the end padding, so the buttons keep the middle of the rail.
        let rail = rect(&fixture, "Tools");
        assert!(near(first.center().x, rail.center().x), "{height}: the buttons stay centred in a rail that scrolls: {first:?} in {rail:?}");

        fixture.frame(vec![moved(first.center())]);
        for _ in 0..10 {
            fixture.frame(vec![wheel(-120.0)]);
        }
        fixture.settle();
        let last = rect(&fixture, "Clone Stamp");
        assert!(grows_with(first.top(), last.top()), "{height}: the last button is in view after scrolling: {last:?}");
        assert!(above(last, foot), "{height}: the last button is above the footer after scrolling: {last:?}");
        assert_eq!(rect(&fixture, "Foot"), foot, "{height}: the footer stays put");
    }
}

/// A regular rail's buttons stand `size.rail.button` apart down a column: a button and the tight gap after it take
/// that step, so a column of a given height holds as many buttons as the step divides into it.
#[trial]
fn a_regular_rails_buttons_stand_a_rail_button_apart() {
    let grid = DockGrid::rail(LABELS.len()).resolved(&DockSizes::of(Fixture::new(|_| {}).ctx()));
    let (fixture, _) = rail_in(grid.width(1), 800.0);
    let step = StyleCx::with_root(fixture.ctx(), |cx| cx.tokens.size.rail.button);
    let tops: Vec<f32> = LABELS.iter().map(|label| rect(&fixture, label).top()).collect();
    for pair in tops.windows(2) {
        assert!(equals_token(pair[1] - pair[0], step), "the buttons stand {step} apart: {tops:?}");
    }
}

/// A one-column rail in a room `height` high, with `footer_scrolls` when `scrolls`, and the size `measure_rail` gives
/// it.
fn scrolling_rail_in(width: f32, height: f32, scrolls: bool) -> (Fixture, Rc<Cell<Vec2>>) {
    let measured = Rc::new(Cell::new(Vec2::ZERO));
    let report = Rc::clone(&measured);
    let (slots, last) = (Tracked::new(slots()), Tracked::new(LastUsed::default()));
    let mut fixture = Fixture::new(move |ui| {
        let rail = || {
            let rail = ToolRail::new("Tools", &slots, &0, &last);
            if scrolls { rail.footer_scrolls() } else { rail }
        };
        report.set(rail().measure_rail(ui, width, |ui, _| {
            Button::new("Foot").show(ui);
        }));
        rail().show_rail(ui, |ui, _| {
            Button::new("Foot").show(ui);
        });
    });
    fixture.room(Vec2::new(width, height)).settle();
    (fixture, measured)
}

/// With `footer_scrolls` the footer stands under the last row inside the scroll region. In a tall room the rail lays
/// out and measures as one whose footer stays in view; in a short room it shows more buttons than that rail, the
/// footer starts out of view, and scrolling brings it in under the last button.
#[trial]
fn with_footer_scrolls_the_footer_scrolls_with_the_rows() {
    let grid = DockGrid::rail(LABELS.len()).resolved(&DockSizes::of(Fixture::new(|_| {}).ctx()));
    let width = grid.width(1);
    let ((pinned, pinned_size), (scrolled, scrolled_size)) = (scrolling_rail_in(width, 800.0, false), scrolling_rail_in(width, 800.0, true));
    let (pinned_size, scrolled_size) = (pinned_size.get(), scrolled_size.get());
    assert!(near(scrolled_size.y, pinned_size.y), "in a tall room the measures match: {scrolled_size:?} against {pinned_size:?}");
    for label in LABELS.iter().copied().chain(["Foot"]) {
        let (at, pinned_at) = (rect(&scrolled, label), rect(&pinned, label));
        assert!(near(at.top(), pinned_at.top()), "{label} stands where it does under a footer that stays in view: {at:?} against {pinned_at:?}");
    }

    let height = 100.0;
    // A button is in view above the footer and inside the rail.
    let in_view = |fixture: &Fixture| {
        let bottom = rect(fixture, "Tools").bottom().min(rect(fixture, "Foot").top());
        LABELS.iter().filter(|label| rect(fixture, label).bottom() <= bottom).count()
    };
    let ((pinned, _), (mut scrolled, measured)) = (scrolling_rail_in(width, height, false), scrolling_rail_in(width, height, true));
    assert!(measured.get().y > height, "the rows and the footer do not fit the room");
    let (pinned_count, scrolled_count) = (in_view(&pinned), in_view(&scrolled));
    assert!(scrolled_count > pinned_count, "more buttons are in view: {scrolled_count} against {pinned_count}");
    let rail = rect(&scrolled, "Tools");
    assert!(rect(&scrolled, "Foot").top() >= rail.bottom(), "the footer starts out of view");

    scrolled.frame(vec![moved(rect(&scrolled, "Move").center())]);
    for _ in 0..10 {
        scrolled.frame(vec![wheel(-120.0)]);
    }
    scrolled.settle();
    let (last, foot) = (rect(&scrolled, "Clone Stamp"), rect(&scrolled, "Foot"));
    assert!(grows_with(foot.bottom(), rail.bottom()), "the footer is in view after scrolling: {foot:?} in {rail:?}");
    assert!(above(last, foot), "the last button is above the footer: {last:?} over {foot:?}");
}

/// The buttons a toolbar of commands draws in its footer: three commands and the button that adds one.
const COMMANDS: [&str; 4] = ["Align", "Group", "Lock", "Add"];

/// The grid of the dock column around a [`command_rail`] with `own` buttons and a footer of [`COMMANDS`].
fn commands_grid(own: usize) -> DockGrid {
    DockGrid::rail(own + COMMANDS.len()).density(RailDensity::Dense).resolved(&DockSizes::of(Fixture::new(|_| {}).ctx()))
}

/// What a rail of commands showed: whether its footer stood in its row, the size `measure_rail` gave it, and the tools
/// it selected.
#[derive(Default)]
struct CommandRail {
    in_row: bool,
    measured: Vec2,
    selected: Vec<u8>,
}

/// A rail `width` wide over `slots`, set up by `with`, whose footer lays the buttons of [`COMMANDS`] out in lines of
/// the rail's columns. The rail is dense, so the footer's icon buttons are the size of the rail's own, as
/// [`ToolRail::footer_cells`] asks.
fn command_rail(
    width: f32,
    slots: Vec<ToolSlot<u8>>,
    with: impl for<'a> Fn(ToolRail<'a, u8>) -> ToolRail<'a, u8> + 'static,
) -> (Fixture, Rc<RefCell<CommandRail>>) {
    let seen = Rc::new(RefCell::new(CommandRail::default()));
    let shared = Rc::clone(&seen);
    let (slots, last) = (Tracked::new(slots), Tracked::new(LastUsed::default()));
    let mut fixture = Fixture::new(move |ui| {
        let in_row = Cell::new(false);
        let footer = |ui: &mut Ui, footer: RailFooter| {
            in_row.set(footer.in_row);
            for (at, line) in COMMANDS.chunks(footer.columns).enumerate() {
                Row::new().gap(Gap::Tight).id_salt(at).show(ui, |ui, _| {
                    for command in line {
                        IconButton::new(IconId::new("plus")).label(*command).show(ui);
                    }
                });
            }
        };
        let rail = || with(ToolRail::new("Tools", &slots, &0, &last).density(RailDensity::Dense));
        let measured = rail().measure_rail(ui, width, footer);
        let out = rail().show_rail(ui, footer);
        let mut seen = shared.borrow_mut();
        seen.selected.extend(out.select);
        (seen.in_row, seen.measured) = (in_row.get(), measured);
    });
    fixture.room(Vec2::new(width, 800.0)).settle();
    (fixture, seen)
}

/// Whether `labels` stand on one line, in that order from left to right.
fn one_line(fixture: &Fixture, labels: &[&str]) -> bool {
    let rects: Vec<Rect> = labels.iter().map(|label| rect(fixture, label)).collect();
    rects.windows(2).all(|pair| pair[0].right() < pair[1].left() && near(pair[0].center().y, pair[1].center().y))
}

/// A toolbar of commands alone has the Edit Toolbar button and its footer's buttons. At its widest step they all stand
/// in one row inside the rail; at two steps the commands stand two to a line under the Edit Toolbar button. The rail is
/// as tall as it measures at both.
#[trial]
fn a_rail_of_commands_is_one_row_at_its_widest_step() {
    let grid = commands_grid(1);
    let shown = |steps: u16| {
        command_rail(grid.width(steps), Vec::new(), |rail| rail.edit_toolbar("Edit Toolbar").footer_cells(COMMANDS.len()).footer_in_row())
    };
    let ((wide, wide_seen), (narrow, narrow_seen)) = (shown(grid.most), shown(2));
    let all: Vec<&str> = std::iter::once("Edit Toolbar").chain(COMMANDS).collect();
    assert!(one_line(&wide, &all), "every button is on one line");
    let rail = rect(&wide, "Tools");
    assert!(all.iter().all(|label| rail.contains_rect(rect(&wide, label))), "every button is inside the rail {rail:?}");
    assert!(wide_seen.borrow().in_row, "the footer is told it stands in the row");

    assert!(!narrow_seen.borrow().in_row, "at two steps the footer stands under the buttons");
    assert!(one_line(&narrow, &COMMANDS[..2]) && one_line(&narrow, &COMMANDS[2..]), "two commands stand on each line");
    assert!(above(rect(&narrow, "Edit Toolbar"), rect(&narrow, COMMANDS[0])), "the commands are under the Edit Toolbar button");
    assert!(above(rect(&narrow, COMMANDS[0]), rect(&narrow, COMMANDS[2])), "the second line is under the first");
    let left = |label: &str| rect(&narrow, label).left();
    assert!(near(left("Edit Toolbar"), left(COMMANDS[0])), "the Edit Toolbar button stands in the commands' first column");
    for (fixture, seen) in [(&wide, &wide_seen), (&narrow, &narrow_seen)] {
        let (rail, measured) = (rect(fixture, "Tools"), seen.borrow().measured);
        assert!(near(rail.height(), measured.y), "the rail {rail:?} is as tall as it measures: {measured:?}");
    }
}

/// Right to left the row of a toolbar of commands is mirrored: the Edit Toolbar button stands at the right, the commands
/// follow it to the left, and the row stands inside the rail with equal room on both sides.
#[trial]
fn a_row_of_commands_is_mirrored_right_to_left() {
    let grid = commands_grid(1);
    let (mut fixture, seen) =
        command_rail(grid.width(grid.most), Vec::new(), |rail| rail.edit_toolbar("Edit Toolbar").footer_cells(COMMANDS.len()).footer_in_row());
    fixture.direction(Direction::Rtl).settle();
    assert!(seen.borrow().in_row, "the footer stands in the row");
    let mirrored: Vec<&str> = COMMANDS.into_iter().rev().chain(["Edit Toolbar"]).collect();
    assert!(one_line(&fixture, &mirrored), "the buttons run from the right on one line");
    let (rail, last, first) = (rect(&fixture, "Tools"), rect(&fixture, COMMANDS[COMMANDS.len() - 1]), rect(&fixture, "Edit Toolbar"));
    let (left, right) = (last.left() - rail.left(), rail.right() - first.right());
    assert!(left >= 0.0 && near(left, right), "the row has equal room on both sides: {left} and {right}");
}

/// Footer cells give a rail columns of their own; only a rail that asks for it, at the width of every button, takes the
/// footer into its row.
#[trial]
fn a_footer_stays_under_the_buttons_unless_the_row_holds_it() {
    let grid = commands_grid(LABELS.len());
    let (under, seen) = command_rail(grid.width(grid.most), slots(), |rail| rail.footer_cells(COMMANDS.len()));
    assert!(!seen.borrow().in_row && above(rect(&under, LABELS[0]), rect(&under, COMMANDS[0])), "the footer is under a rail that did not ask");
    assert!(one_line(&under, &COMMANDS), "and has the rail's columns");
    let joined = |steps: u16| command_rail(grid.width(steps), slots(), |rail| rail.footer_cells(COMMANDS.len()).footer_in_row());
    let (short, seen) = joined(grid.most - 1);
    assert!(!seen.borrow().in_row && above(rect(&short, LABELS[0]), rect(&short, COMMANDS[0])), "one step short the footer is under the tools");
    let (whole, _) = joined(grid.most);
    let all: Vec<&str> = LABELS.into_iter().chain(COMMANDS).collect();
    assert!(one_line(&whole, &all), "the tools and then the commands stand in one row");
}

/// A caption makes the tools' rows taller than a button, so a rail that shows one keeps its footer under them; the
/// same rail without its captions is one row.
#[trial]
fn a_rail_that_shows_a_caption_keeps_its_footer_under_it() {
    let grid = commands_grid(1);
    let shown = |captions: bool| {
        let slots = vec![ToolSlot::new(0, tools(&[0])).captioned("Select")];
        let (fixture, seen) = command_rail(grid.width(grid.most), slots, move |rail| {
            let rail = rail.footer_cells(COMMANDS.len()).footer_in_row();
            if captions { rail.captions() } else { rail }
        });
        let under = above(rect(&fixture, "Move"), rect(&fixture, COMMANDS[0]));
        (seen.borrow().in_row, under)
    };
    assert_eq!(shown(true), (false, true), "with captions the footer is under the tool");
    assert_eq!(shown(false), (true, false), "without them it is beside the tool");
}

/// A rail with no buttons of its own leaves no gap for them: the footer's row stands at the centre of the rail.
#[trial]
fn a_rail_of_footer_cells_alone_centers_them() {
    let grid = commands_grid(0);
    let (fixture, _) = command_rail(grid.width(grid.most), Vec::new(), |rail| rail.footer_cells(COMMANDS.len()).footer_in_row());
    assert!(one_line(&fixture, &COMMANDS), "the commands stand in one row");
    let (rail, first, last) = (rect(&fixture, "Tools"), rect(&fixture, COMMANDS[0]), rect(&fixture, COMMANDS[3]));
    let (before, after) = (first.left() - rail.left(), rail.right() - last.right());
    assert!(near(before, after), "the row has equal room on both sides: {before} and {after}");
}

/// Whether the button `label` holds the keyboard focus.
fn focused(fixture: &Fixture, label: &str) -> bool {
    fixture.by_label(label).is_some_and(|button| button.node == fixture.tree().focused_key())
}

/// A tool beside the footer still selects once from a click, Tab goes on from the tool to the commands, and a command
/// keeps the focus when the rail narrows and widens and its footer leaves the row and comes back.
#[trial]
fn a_command_keeps_the_focus_when_the_footer_leaves_the_row() {
    let grid = commands_grid(1);
    let (mut fixture, seen) =
        command_rail(grid.width(grid.most), vec![ToolSlot::new(0, tools(&[1]))], |rail| rail.footer_cells(COMMANDS.len()).footer_in_row());
    let tool = rect(&fixture, "Brush").center();
    fixture.click_at(tool).settle();
    assert_eq!(seen.borrow().selected, [1], "the click selected the tool once");
    for _ in 0..3 {
        if !focused(&fixture, "Brush") {
            fixture.key(Key::Tab, Modifiers::NONE).settle();
        }
    }
    assert!(focused(&fixture, "Brush"), "Tab reaches the tool");
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert!(focused(&fixture, COMMANDS[0]), "Tab goes on to the first command");
    for (steps, in_row) in [(grid.most - 1, false), (grid.most, true)] {
        fixture.room(Vec2::new(grid.width(steps), 800.0)).settle();
        assert_eq!(seen.borrow().in_row, in_row, "{steps} steps: whether the footer stands in the row");
        assert!(focused(&fixture, COMMANDS[0]), "{steps} steps: the command keeps the focus");
    }
}

/// Controls the host shows straight in the footer are the row's own: a small one stands on the center line of a larger
/// one, not at the top of the line. Under the buttons each has a line to itself.
#[trial]
fn footer_controls_of_two_heights_share_the_rows_center_line() {
    let grid = commands_grid(1);
    let shown = |steps: u16| {
        let width = grid.width(steps);
        let mut fixture = Fixture::new(move |ui| {
            let (slots, last) = (Tracked::new(Vec::<ToolSlot<u8>>::new()), Tracked::new(LastUsed::default()));
            let rail = ToolRail::new("Tools", &slots, &0, &last).density(RailDensity::Dense).edit_toolbar("Edit Toolbar");
            rail.footer_cells(COMMANDS.len()).footer_in_row().show_rail(ui, |ui, _| {
                IconButton::new(IconId::new("plus")).label("Align").size(ControlSize::Md).show(ui);
                IconButton::new(IconId::new("plus")).label("Lock").size(ControlSize::Sm).show(ui);
            });
        });
        fixture.room(Vec2::new(width, 800.0)).settle();
        fixture
    };
    let (wide, narrow) = (shown(grid.most), shown(1));
    let (large, small) = (rect(&wide, "Align"), rect(&wide, "Lock"));
    assert!(small.height() < large.height(), "the controls have two heights: {large:?} and {small:?}");
    assert!(one_line(&wide, &["Align", "Lock"]), "the small control {small:?} is centered on the large one {large:?}");
    assert!(above(rect(&narrow, "Align"), rect(&narrow, "Lock")), "under the buttons the controls stand one under the other");
}

/// Counted cells that scroll with the slots stand where cells that stay in view do in a tall room, and the arrow keys
/// of the tools' grid stay in it: Down from a lone tool over four commands goes to none of them.
#[trial]
fn counted_cells_that_scroll_stay_out_of_the_tools_grid() {
    let grid = commands_grid(1);
    let shown = |scrolls: bool| {
        command_rail(grid.width(grid.most), vec![ToolSlot::new(0, tools(&[1]))], move |rail| {
            let rail = rail.footer_cells(COMMANDS.len());
            if scrolls { rail.footer_scrolls() } else { rail }
        })
    };
    let ((pinned, pinned_seen), (mut scrolled, scrolled_seen)) = (shown(false), shown(true));
    for label in COMMANDS {
        let (at, pinned_at) = (rect(&scrolled, label), rect(&pinned, label));
        assert!(
            near(at.top(), pinned_at.top()) && near(at.left(), pinned_at.left()),
            "{label} stands at {at:?}, where it does pinned: {pinned_at:?}"
        );
    }
    let (pinned_size, scrolled_size) = (pinned_seen.borrow().measured, scrolled_seen.borrow().measured);
    assert!(near(scrolled_size.y, pinned_size.y), "the measures match: {scrolled_size:?} against {pinned_size:?}");
    scrolled.key(Key::Tab, Modifiers::NONE).settle();
    assert!(focused(&scrolled, "Brush"), "Tab enters the rail at its tool");
    scrolled.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert!(focused(&scrolled, "Brush"), "Down stays at the tool");
}

/// In a two-column rail whose footer scrolls with the slots, one control to a line, Down and Up visit every control of
/// the footer and go between it and the tools, and Left and Right step through both: in a tall room, and in one too
/// short for the rail, where the control that takes the focus is scrolled into view.
#[trial]
fn the_arrows_visit_each_line_of_a_footer_that_scrolls_in_a_two_column_rail() {
    const MODES: [&str; 3] = ["Normal", "Behind", "Inside"];
    let grid = DockGrid::rail(LABELS.len()).resolved(&DockSizes::of(Fixture::new(|_| {}).ctx()));
    for height in [800.0, 100.0] {
        let (slots, last) = (Tracked::new(slots()), Tracked::new(LastUsed::default()));
        let mut fixture = Fixture::new(move |ui| {
            ToolRail::new("Tools", &slots, &0, &last).footer_scrolls().show_rail(ui, |ui, _| {
                Stack::new().show(ui, |ui, _| {
                    for mode in MODES {
                        Button::new(mode).show(ui);
                    }
                });
            });
        });
        fixture.room(Vec2::new(grid.width(2), height)).settle();
        assert_eq!(columns_of(&fixture), 2, "the rail has two columns");
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        assert!(focused(&fixture, "Move"), "Tab enters the rail at its tool");
        let mut go = |key: Key, stops: &[&str]| {
            for stop in stops {
                fixture.key(key, Modifiers::NONE).settle();
                assert!(focused(&fixture, stop), "{height} high: {key:?} goes to {stop}");
                let (rail, at) = (rect(&fixture, "Tools"), rect(&fixture, stop));
                assert!(at.top() >= rail.top() && at.bottom() <= rail.bottom(), "{height} high: {stop} {at:?} is in view in {rail:?}");
            }
        };
        go(Key::ArrowDown, &["Pencil", "Clone Stamp", "Normal", "Behind", "Inside", "Inside"]);
        go(Key::ArrowUp, &["Behind", "Normal", "Clone Stamp", "Pencil", "Move", "Move"]);
        go(Key::ArrowRight, &["Brush"]);
        go(Key::ArrowDown, &["Eraser", "Clone Stamp"]);
        go(Key::ArrowRight, &["Normal", "Behind"]);
        go(Key::ArrowLeft, &["Normal", "Clone Stamp", "Eraser"]);
    }
}

/// Up from a footer that scrolled the tools out of view, here with a caption between them and its first control, goes to
/// the tool it goes to with them in view: the first of the last row, and on up its column.
#[trial]
fn up_from_a_scrolled_footer_keeps_the_column_of_tools_out_of_view() {
    const MODES: [&str; 6] = ["Normal", "Behind", "Inside", "Above", "Below", "Beside"];
    let grid = DockGrid::rail(4).resolved(&DockSizes::of(Fixture::new(|_| {}).ctx()));
    for (height, short) in [(800.0, false), (100.0, true)] {
        let slots = Tracked::new(slots().into_iter().take(4).collect::<Vec<_>>());
        let last = Tracked::new(LastUsed::default());
        let mut fixture = Fixture::new(move |ui| {
            ToolRail::new("Tools", &slots, &0, &last).footer_scrolls().show_rail(ui, |ui, _| {
                Stack::new().show(ui, |ui, _| {
                    Text::new("Mode").show(ui);
                    for mode in MODES {
                        Button::new(mode).show(ui);
                    }
                });
            });
        });
        fixture.room(Vec2::new(grid.width(2), height)).settle();
        fixture.key(Key::Tab, Modifiers::NONE).key(Key::End, Modifiers::NONE).settle();
        assert!(focused(&fixture, MODES[5]), "End goes to the end of the footer");
        for mode in MODES.iter().rev().skip(1) {
            fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
            assert!(focused(&fixture, mode), "{height} high: Up goes to {mode}");
        }
        let hidden = rect(&fixture, "Eraser").bottom() <= rect(&fixture, "Tools").top();
        assert_eq!(hidden, short, "{height} high: whether the tools are out of view");
        for tool in ["Pencil", "Move"] {
            fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
            assert!(focused(&fixture, tool), "{height} high: Up goes to {tool}");
        }
    }
}

/// A tool dropped on the rail off its buttons goes after the nearest one, in view or not. The mark is that button's edge
/// while the button is in view, and the rail while it is scrolled out.
#[trial]
fn a_drop_beside_a_button_out_of_view_marks_the_rail() {
    let (slots, last) = (Tracked::new(slots()), Tracked::new(LastUsed::default()));
    let mut fixture = Fixture::new(move |ui| {
        ToolRail::new("Tools", &slots, &0, &last).show_rail(ui, |_, _| {});
    });
    fixture.settle();
    let (rail, shown) = (rect(&fixture, "Tools"), rect(&fixture, "Move"));
    let mark_beside = |button: Rect| {
        let slot = SlotDrop { rect: button, slot: 0, index: 0, tools: 1, vertical: true, rtl: false };
        let target = RailDrop { rect: rail, slots: vec![slot], count: LABELS.len(), beside: Cell::new(None) };
        let drop = target.accept(&ToolDrag::drawer(0, 0), rail.center_bottom(), DropOperation::Move).expect("the rail takes the drop");
        assert_eq!(drop.at, DropAt::new_slot(1), "the drop goes after the button");
        target.mark(&drop)
    };
    assert_eq!(mark_beside(shown), DropMark::line(shown.left_bottom(), shown.right_bottom()));
    assert_eq!(mark_beside(shown.translate(Vec2::UP * rail.height())), DropMark::Into(rail));
}

/// In a room too short for the rail, a counted command that takes the focus out of view is scrolled into view.
#[trial]
fn a_counted_command_scrolls_into_view_with_the_focus() {
    let grid = commands_grid(LABELS.len());
    let (mut fixture, _) = command_rail(grid.width(1), slots(), |rail| rail.footer_cells(COMMANDS.len()).footer_scrolls());
    fixture.room(Vec2::new(grid.width(1), 120.0)).settle();
    let last = COMMANDS[COMMANDS.len() - 1];
    assert!(rect(&fixture, last).top() >= rect(&fixture, "Tools").bottom(), "the last command starts out of view");
    for _ in 0..LABELS.len() + COMMANDS.len() {
        if !focused(&fixture, last) {
            fixture.key(Key::Tab, Modifiers::NONE).settle();
        }
    }
    assert!(focused(&fixture, last), "Tab reaches the last command");
    let (rail, at) = (rect(&fixture, "Tools"), rect(&fixture, last));
    assert!(at.top() >= rail.top() && at.bottom() <= rail.bottom(), "the focused command {at:?} is in view in {rail:?}");
}

/// A rail too short for its rows shows its bar in the end padding beside the buttons while the pointer is away only
/// with `bar_at_rest`.
#[trial]
fn a_short_rail_shows_its_bar_at_rest_only_with_bar_at_rest() {
    let grid = DockGrid::rail(LABELS.len()).resolved(&DockSizes::of(Fixture::new(|_| {}).ctx()));
    for at_rest in [false, true] {
        let (slots, last) = (Tracked::new(slots()), Tracked::new(LastUsed::default()));
        let mut fixture = Fixture::new(move |ui| {
            let rail = ToolRail::new("Tools", &slots, &0, &last);
            let rail = if at_rest { rail.bar_at_rest() } else { rail };
            rail.show_rail(ui, |ui, _| {
                Button::new("Foot").show(ui);
            });
        });
        fixture.room(Vec2::new(grid.width(1), 100.0)).settle();
        let (rail, first, foot) = (rect(&fixture, "Tools"), rect(&fixture, "Move"), rect(&fixture, "Foot"));
        assert!(rect(&fixture, "Clone Stamp").bottom() > foot.top(), "at rest {at_rest}: the rows do not fit the room");
        let band = Rect::from_x_y_ranges(first.right()..=rail.right(), rail.top()..=foot.top());
        fixture.frame(vec![moved(rail.right_bottom() + Vec2::splat(200.0))]);
        fixture.settle();
        let shapes = fixture.frame_shapes();
        let paints = shapes.iter().map(egui::Shape::visual_bounding_rect).any(|b| b.is_positive() && band.expand(0.5).contains_rect(b));
        assert_eq!(paints, at_rest, "at rest {at_rest}: a bar shows in the end padding with the pointer away: {band:?}");
    }
}

/// The tool rail's buttons are larger than a lone icon button's and rest in a quieter ink than they show under the
/// pointer.
#[trial]
fn the_tool_rail_shows_its_buttons_icons_in_its_glyph_role() {
    use crate::buttons::IconButton;
    use craft_behavior::IconId;
    let glyphs = |rail: bool| {
        let (slots, last) = (Tracked::new(vec![ToolSlot::new(0, tools(&[0, 1]))]), Tracked::new(LastUsed::default()));
        let mut fixture = Fixture::new(move |ui| {
            if rail {
                ToolRail::new("Tools", &slots, &0, &last).show_rail(ui, |_, _| {});
            } else {
                IconButton::new(IconId::new("move")).label("Alone").show(ui);
            }
        });
        fixture.settle();
        let seen = fixture.styles_of(std::any::type_name::<IconButton<'static>>());
        let glyph = seen.first().and_then(|seen| seen.looks.icons.first().cloned());
        glyph.unwrap_or_else(|| panic!("an icon button showed (rail {rail})"))
    };
    let (alone, tool) = (glyphs(false), glyphs(true));
    assert!(tool.side > alone.side, "a tool rail icon ({}) is larger than a lone one ({})", tool.side, alone.side);
    assert!(tool.color.off.rest != tool.color.off.hover, "a tool rail icon rests quieter than under the pointer");
}

/// A caption longer than any rail is wide.
const CAPTION: &str = "Painting, Retouching and Every Other Tool That Puts Pixels Down";

/// A rail with a caption on its first slot measures taller with captions shown than without, and as tall as a rail with
/// no caption while they are off; the shown caption is cut at the rail's width.
#[trial]
fn captions_take_room_only_while_the_rail_shows_them() {
    let width = DockGrid::rail(LABELS.len()).resolved(&DockSizes::of(Fixture::new(|_| {}).ctx())).width(1);
    let measured = Rc::new(Cell::new([Vec2::ZERO; 3]));
    let report = Rc::clone(&measured);
    let plain = Tracked::new(slots());
    let captioned =
        Tracked::new(slots().into_iter().enumerate().map(|(at, slot)| if at == 0 { slot.captioned(CAPTION) } else { slot }).collect::<Vec<_>>());
    let last = Tracked::new(LastUsed::default());
    let mut fixture = Fixture::new(move |ui| {
        // Three rails measured in one pass, each under an id of its own.
        let none = ToolRail::new("Tools", &plain, &0, &last).id_salt("none").measure_rail(ui, width, |_, _| {});
        let off = ToolRail::new("Tools", &captioned, &0, &last).id_salt("off").measure_rail(ui, width, |_, _| {});
        let on = ToolRail::new("Tools", &captioned, &0, &last).captions().id_salt("on").measure_rail(ui, width, |_, _| {});
        report.set([none, off, on]);
        ToolRail::new("Tools", &captioned, &0, &last).captions().show_rail(ui, |_, _| {});
    });
    fixture.room(Vec2::new(width, 800.0)).settle();
    let [none, off, on] = measured.get();
    assert!(near(off.y, none.y), "a caption takes no room while captions are off: {off:?} against {none:?}");
    assert!(on.y > off.y && !near(on.y, off.y), "a shown caption adds its row: {on:?} against {off:?}");
    let (rail, caption) = (rect(&fixture, "Tools"), rect(&fixture, CAPTION));
    assert!(rail.contains_rect(caption), "the caption {caption:?} is cut at the rail's width {rail:?}");
    assert!(above(caption, rect(&fixture, "Move")), "the caption heads its group");
}

/// A rail at `width` in a room 800 high under a comfortable root, its tokens resolved in `scope`: its columns, its rect
/// and its Move button.
fn rail_in_scope(width: f32, scope: ThemeScope) -> (usize, Rect, Rect) {
    let (slots, last) = (Tracked::new(slots()), Tracked::new(LastUsed::default()));
    let mut fixture = Fixture::new(move |ui| {
        ToolRail::new("Tools", &slots, &0, &last).theme(scope.clone()).show_rail(ui, |_, _| {});
    });
    fixture.density(Size::Comfortable).room(Vec2::new(width, 800.0)).settle();
    (columns_of(&fixture), rect(&fixture, "Tools"), rect(&fixture, "Move"))
}

/// A rail with a compact scope of its own fills the rail grid of that scope: its first step shows one column, its
/// second two, each of buttons smaller than a rail at the root's density shows; the compact grid is narrower than the
/// comfortable root's.
#[trial]
fn a_rail_with_a_compact_scope_of_its_own_fills_the_rail_grid_of_that_scope() {
    let mut probe = Fixture::new(|_| {});
    probe.density(Size::Comfortable).settle();
    let compact = ThemeScope::new().density(Size::Compact);
    let grid_in = |scope: &ThemeScope| DockGrid::rail(LABELS.len()).resolved(&StyleCx::with_root_scoped(probe.ctx(), scope, DockSizes::style));
    let (root, scoped) = (grid_in(&ThemeScope::new()), grid_in(&compact));
    assert!(
        scoped.width(1) < root.width(1) && scoped.width(2) - scoped.width(1) < root.width(2) - root.width(1),
        "the compact grid {scoped:?} is narrower than the root one {root:?}"
    );
    let (_, _, root_button) = rail_in_scope(root.width(1), ThemeScope::new());
    for steps in [1_u16, 2] {
        let (columns, rail, button) = rail_in_scope(scoped.width(steps), compact.clone());
        assert_eq!(columns, usize::from(steps), "the compact rail fills {steps} steps of its own grid");
        assert!(near(rail.width(), scoped.width(steps)), "{steps} steps: the rail is as wide as its compact columns: {rail:?}");
        assert!(button.width() < root_button.width(), "{steps} steps: a compact button {button:?} is smaller than a root one {root_button:?}");
    }
}

/// A rail with a scope of its own in a compact area counts its columns in that area's sizes, as its buttons are drawn, not
/// in the root's.
#[trial]
fn a_rail_with_its_own_scope_counts_its_columns_in_the_area_around_it() {
    let mut probe = Fixture::new(|_| {});
    probe.density(Size::Comfortable).settle();
    let compact = ThemeScope::new().density(Size::Compact);
    let width = DockGrid::rail(LABELS.len()).resolved(&StyleCx::with_root_scoped(probe.ctx(), &compact, DockSizes::style)).width(2);
    let (slots, last) = (Tracked::new(slots()), Tracked::new(LastUsed::default()));
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().theme(compact.clone()).fill().show(ui, |ui, _| {
            ToolRail::new("Tools", &slots, &0, &last).theme(ThemeScope::new()).show_rail(ui, |_, _| {});
        });
    });
    fixture.density(Size::Comfortable).room(Vec2::new(width, 800.0)).settle();
    assert_eq!(columns_of(&fixture), 2);
}

/// A searchable drawer over the Drawing (Move, Brush, Pencil) and Retouching (Eraser, Clone Stamp) groups, with the
/// clone stamp titled "Klonstempel" as a translation would show it, after typing `query` into its search field.
fn searched(query: &str) -> Fixture {
    use crate::rails::drawer::{DrawerGroup, DrawerKind, ToolbarDrawer};
    let mut fixture = Fixture::new(|ui| {
        let groups = [DrawerGroup::new("Drawing", tools(&[0, 1, 2])), DrawerGroup::new("Retouching", tools(&[3, 4]))];
        let rail = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(40.0, 400.0));
        ToolbarDrawer::new(rail, &groups, &[], None).kind(DrawerKind::Searchable).show(ui);
    });
    fixture.command_state(super::stories::StoryTools::Stamp, crate::runtime::commands::CommandState::new().title("Klonstempel"));
    fixture.room(Vec2::new(800.0, 600.0)).settle();
    if !query.is_empty() {
        let field = fixture.by_label("Search Tools").expect("the drawer shows its search field");
        fixture.click(&field).type_text(query).settle();
    }
    fixture
}

/// The drawer finds a tool by its shown label, its English label or its command id, and keeps a group's heading only
/// while one of the group's tools matches; an empty query shows every row.
#[trial]
fn a_searchable_drawer_keeps_a_heading_only_with_a_matching_tool() {
    let shown = |fixture: &Fixture, label: &str| fixture.by_label(label).is_some();

    let all = searched("");
    for label in ["Drawing", "Move", "Brush", "Pencil", "Retouching", "Eraser", "Klonstempel"] {
        assert!(shown(&all, label), "an empty query shows {label}");
    }

    let eraser = searched("eraser");
    assert!(shown(&eraser, "Eraser") && shown(&eraser, "Retouching"), "the matching tool and its heading stay");
    for label in ["Klonstempel", "Drawing", "Move", "Brush", "Pencil"] {
        assert!(!shown(&eraser, label), "\"eraser\" hides {label}");
    }

    // Neither the shown label nor the command id (`railStory.stamp`) holds "clone": only the English label does.
    let english = searched("clone");
    assert!(shown(&english, "Klonstempel") && shown(&english, "Retouching"), "the English label finds the retitled stamp and keeps its heading");
    for label in ["Move", "Brush", "Pencil", "Drawing", "Eraser"] {
        assert!(!shown(&english, label), "\"clone\" hides {label}");
    }

    let titled = searched("klonstempel");
    assert!(shown(&titled, "Klonstempel") && shown(&titled, "Retouching"), "the shown label finds the stamp");
    assert!(!shown(&titled, "Drawing"), "\"klonstempel\" hides the other group's heading");

    let id = tools(&[3])[0].command.id.clone();
    let by_id = searched(&id);
    assert!(shown(&by_id, "Eraser") && shown(&by_id, "Retouching"), "the command id {id} finds the eraser");
    assert!(!shown(&by_id, "Drawing") && !shown(&by_id, "Brush"), "the command id {id} hides the other group");
}

/// What a rail scene saw: the footer's runs, the rail's reports and the Edit Toolbar response, per frame.
#[derive(Default)]
struct Seen {
    current: u8,
    footer_runs: usize,
    selected: Vec<u8>,
    edit_toolbar: Option<Rect>,
    edit_clicks: usize,
}

/// A rail with the Edit Toolbar button, a footer and a tool held in `Seen::current`.
fn memo_rail() -> (Fixture, Rc<RefCell<Seen>>) {
    let seen = Rc::new(RefCell::new(Seen::default()));
    let shared = Rc::clone(&seen);
    let (slots, last) = (Tracked::new(slots()), Tracked::new(LastUsed::default()));
    let mut fixture = Fixture::new(move |ui| {
        let current = shared.borrow().current;
        let footer = &shared;
        let out = ToolRail::new("Tools", &slots, &current, &last).edit_toolbar("Edit Toolbar").show_rail(ui, |ui, _| {
            footer.borrow_mut().footer_runs += 1;
            Button::new("Foot").show(ui);
        });
        let mut seen = shared.borrow_mut();
        seen.selected.extend(out.select);
        seen.edit_clicks += usize::from(out.edit_toolbar_clicked);
        seen.edit_toolbar = out.edit_toolbar.map(|response| response.rect);
    });
    fixture.room(Vec2::new(200.0, 600.0)).settle();
    (fixture, seen)
}

#[trial]
fn the_rail_reports_an_edit_button_activation_once() {
    let (mut fixture, seen) = memo_rail();
    let button = fixture.by_label("Edit Toolbar").expect("the edit button is present");
    fixture.access(crate::testing::focus::AccessActionKind::Click, &button).settle();
    assert_eq!(seen.borrow().edit_clicks, 1);
}

/// What the runs of a rail reported of its Edit Toolbar button.
#[derive(Clone, Copy, Default)]
struct EditReports {
    runs: usize,
    /// Runs with [`ToolRailOutput::edit_toolbar_clicked`](super::ToolRailOutput::edit_toolbar_clicked).
    clicked: usize,
    /// Runs whose button response reports a click.
    responses: usize,
    place: Option<Rect>,
}

/// In a parent that measures its content before it shows it, one click on the Edit Toolbar button, by pointer or by an
/// accessibility action, is reported by the run that shows the rail alone. The measuring run still says where the
/// button is.
#[trial]
fn a_measured_rail_reports_an_edit_button_click_once() {
    for editing in [false, true] {
        // The reports of the runs that show the rail, then those of the measuring runs.
        let seen = Rc::new(RefCell::new([EditReports::default(); 2]));
        let shared = Rc::clone(&seen);
        let (slots, last) = (Tracked::new(slots()), Tracked::new(LastUsed::default()));
        let mut fixture = Fixture::new(move |ui| {
            let run = |ui: &mut Ui| {
                let rail = ToolRail::new("Tools", &slots, &0, &last).edit_toolbar("Edit Toolbar");
                let rail = if editing { rail.editing() } else { rail };
                let out = rail.show_rail(ui, |_, _| {});
                let mut reports = shared.borrow_mut();
                let report = &mut reports[usize::from(crate::runtime::measure::active(ui.ctx()))];
                report.runs += 1;
                report.clicked += usize::from(out.edit_toolbar_clicked);
                report.responses += usize::from(out.edit_toolbar.as_ref().is_some_and(crate::contract::clicked));
                report.place = out.edit_toolbar.map(|response| response.rect);
            };
            let _ = Stack::new().id_salt("bar").measure_in(ui, Proposal::Width(200.0), |ui, _| run(ui));
            Stack::new().id_salt("bar").show(ui, |ui, _| run(ui));
        });
        fixture.room(Vec2::new(200.0, 800.0)).settle();
        for by_pointer in [true, false] {
            let way = format!("editing {editing}, by pointer {by_pointer}");
            let button = fixture.by_label("Edit Toolbar").expect("the edit button is present");
            *seen.borrow_mut() = [EditReports::default(); 2];
            if by_pointer {
                fixture.click_at(button.rect.center());
            } else {
                fixture.access(crate::testing::focus::AccessActionKind::Click, &button);
            }
            fixture.settle();
            let [shown, measured] = *seen.borrow();
            assert_eq!(shown.clicked, 1, "{way}: the run that shows the rail reports the click once");
            assert!(measured.runs > 0, "{way}: the parent measured the rail");
            assert_eq!((measured.clicked, measured.responses), (0, 0), "{way}: a measuring run reports no click");
            let place = measured.place.expect("a measuring run reports the button");
            assert!(place.contains(button.rect.center()), "{way}: it reports the button where it is shown: {place:?}");
        }
    }
}

/// How the slot grid took part in the last frame: (ran, replayed).
fn grid_runs(fixture: &Fixture) -> (usize, usize) {
    let runs = last_frame_memo_runs(fixture.ctx());
    let of = |kind: MemoRun| runs.iter().filter(|(name, _, run)| name.contains("GridProps") && *run == kind).count();
    (of(MemoRun::Ran), of(MemoRun::Replayed))
}

/// An idle rail replays its slot grid and still runs its footer; a tool change runs the grid once.
#[trial]
fn an_idle_tool_rail_replays_its_slots_and_a_tool_change_runs_them_once() {
    let (mut fixture, seen) = memo_rail();
    let before = seen.borrow().footer_runs;
    fixture.frame(vec![]);
    assert_eq!(grid_runs(&fixture), (0, 1), "an idle frame replays the grid");
    assert!(seen.borrow().footer_runs > before, "the footer runs every pass, outside the view");
    seen.borrow_mut().current = 1;
    fixture.frame(vec![]);
    assert_eq!(grid_runs(&fixture).0, 1, "a tool change runs the grid once: {:?}", last_frame_memo_runs(fixture.ctx()));
    fixture.settle();
    for _ in 0..3 {
        fixture.frame(vec![]);
    }
    assert_eq!(grid_runs(&fixture), (0, 1), "then it replays");
}

/// The Edit Toolbar button's response is read back by id, so a replayed grid still reports it.
#[trial]
fn a_replayed_slot_grid_still_reports_the_edit_toolbar_response() {
    let (mut fixture, seen) = memo_rail();
    let shown = seen.borrow().edit_toolbar.expect("the button's response is reported after a run");
    fixture.frame(vec![]);
    assert_eq!(grid_runs(&fixture), (0, 1), "the grid replays");
    assert_eq!(seen.borrow().edit_toolbar, Some(shown), "a replayed grid answers the same response");
}

/// A click on a slot's button selects its tool once, from the run the pointer engaged.
#[trial]
fn a_click_on_a_slot_selects_its_tool_once() {
    let (mut fixture, seen) = memo_rail();
    let brush = rect(&fixture, "Brush");
    fixture.click_at(brush.center());
    fixture.settle();
    assert_eq!(seen.borrow().selected, [1], "the click selected the brush once");
}

/// While the toolbar is edited a drop off the buttons lands on the rail: on a blank toolbar as its first slot, and under
/// the last button after the last slot.
#[trial]
fn an_edited_rail_takes_a_drop_off_its_buttons_beside_the_nearest_one() {
    let dropped = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&dropped);
    let (slots, blank, last) = (Tracked::new(slots()), Tracked::new(Vec::new()), Tracked::new(LastUsed::default()));
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().show(ui, |ui, _| {
            for (label, slots, edit) in [("Tools", &slots, "Edit Tools"), ("Blank", &blank, "Edit Blank")] {
                let out = ToolRail::new(label, slots, &0, &last).edit_toolbar(edit).editing().show_column(ui, |_, _| {});
                seen.borrow_mut().extend(out.dropped.map(|drop| (label, drop.at)));
            }
        });
    });
    fixture.room(Vec2::new(200.0, 800.0)).settle();
    let pencil = rect(&fixture, "Pencil").center();
    fixture.drag_at(pencil, rect(&fixture, "Blank").center() - pencil).settle();
    assert_eq!(dropped.borrow().as_slice(), [("Blank", DropAt::new_slot(0))], "a drop on a blank toolbar makes its first slot");
    dropped.borrow_mut().clear();
    fixture.drag_at(pencil, rect(&fixture, "Edit Tools").center() - pencil).settle();
    assert_eq!(dropped.borrow().as_slice(), [("Tools", DropAt::new_slot(LABELS.len()))], "under the last button it goes after the last slot");
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1.0
}

/// Whether two sizes are the same but for the rounding of their sums: closer than [`near`], which passes over a point.
fn same(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.01
}

/// A rail in a scope whose density differs from the root's counts its columns in that scope's style, the style its dock
/// column is stepped in: under a comfortable root, a compact scope two rail steps wide shows two columns, where the
/// root's rail would fit one.
#[trial]
fn a_rail_in_another_density_counts_its_columns_in_that_density() {
    let scoped: Rc<Cell<Option<DockGrid>>> = Rc::default();
    let seen = Rc::clone(&scoped);
    let compact = || ThemeScope::new().density(craft_theme::Size::Compact);
    let mut probe = Fixture::new(move |ui| {
        Stack::new().theme(compact()).show(ui, |ui, _| {
            seen.set(Some(DockGrid::rail(LABELS.len()).resolved(&DockSizes::of_scope(ui))));
        });
    });
    probe.density(craft_theme::Size::Comfortable).settle();
    let grid = scoped.get().expect("the scope ran");
    let root = DockGrid::rail(LABELS.len()).resolved(&DockSizes::of(probe.ctx()));
    let width = grid.width(2);
    assert_eq!(root.steps_within(width), 1, "the root's rail fits one column in two compact steps: {grid:?}, root {root:?}");

    let (slots, last) = (Tracked::new(slots()), Tracked::new(LastUsed::default()));
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().theme(compact()).show(ui, |ui, _| {
            ToolRail::new("Tools", &slots, &0, &last).show_rail(ui, |ui, _| {
                Button::new("Foot").show(ui);
            });
        });
    });
    let tall = 800.0;
    fixture.density(craft_theme::Size::Comfortable).room(Vec2::new(width, tall)).settle();
    assert_eq!(columns_of(&fixture), 2, "two rail steps of the scope's style show two columns");
}

/// A flyout resolves its rows through the command board, so an open flyout builds no derived value in any frame.
#[trial]
fn an_open_flyout_builds_no_derived_values() {
    let tools = tools(&[1, 2]);
    let shown = 1_u8;
    let mut fixture = Fixture::new(move |ui| {
        FlyoutButton::new(&tools, &shown).show(ui);
    });
    fixture.room(Vec2::new(200.0, 200.0)).settle();
    let button = rect(&fixture, "Brush").center();
    fixture.frame(vec![secondary(button, true), secondary(button, false)]);
    fixture.settle();
    assert!(fixture.by_label("Pencil").is_some(), "the right click opened the flyout");
    for _ in 0..3 {
        fixture.frame(vec![]);
        assert!(last_frame_derived_builds(fixture.ctx()).iter().all(|(_, builds)| *builds == 0), "no derived value is built per pass");
    }
}

/// The room of the key-byte trial.
const KEY_BYTES_ROOM: Vec2 = Vec2::new(120.0, 400.0);

/// The key bytes of an idle pass of a rail of `count` slots, a quarter of whose tools are hidden and half remembered.
fn idle_key_bytes(count: u8) -> usize {
    let slots = Tracked::new((0..count).map(|id| ToolSlot::new(u32::from(id), tools(&[id]))).collect::<Vec<_>>());
    let hidden = Tracked::new((0..count / 4).collect::<Vec<u8>>());
    let mut last = LastUsed::default();
    for id in 0..count / 2 {
        last.set(u32::from(id), id);
    }
    let last = Tracked::new(last);
    let mut fixture = Fixture::new(move |ui| {
        ToolRail::new("Tools", &slots, &0, &last).hidden(&hidden).show_rail(ui, |_, _| {});
    });
    fixture.room(KEY_BYTES_ROOM).settle().idle(1);
    assert_eq!(last_frame_derived_builds(fixture.ctx()), Vec::new(), "an idle rail builds no derived value");
    last_pass_memo_key_bytes(fixture.ctx())
}

/// An idle rail feeds the same key bytes whatever its number of slots, with hidden and remembered tools in proportion.
#[trial]
fn a_tool_rails_idle_key_bytes_do_not_grow_with_its_slots() {
    assert_eq!(idle_key_bytes(10), idle_key_bytes(100), "the key follows revisions, not the slots, the hidden or the remembered tools");
}

/// A tool's own icon replaces its command's: the app's glyph paints the rail button that shows the tool and the tool's
/// row in the flyout, and a tool without one keeps its command's icon.
#[trial]
fn a_tools_own_icon_paints_its_button_and_its_flyout_row() {
    use crate::primitives::{Glyph, IconSpec};
    use crate::style::UiTokens;

    // An app's tool artwork: one ellipse across its rect, a shape nothing else on the rail paints, so the frame's
    // shapes say where the glyph painted.
    #[derive(crate::contract::MemoProps)]
    struct Artwork;
    impl Glyph for Artwork {
        fn paint(&self, painter: &egui::Painter, _: &UiTokens, rect: Rect, color: egui::Color32, _: bool) {
            painter.add(egui::Shape::ellipse_filled(rect.center(), rect.size() / 2.0, color));
        }
    }
    // Where the glyph painted in the fixture's next frame. A frame that replays a memoized view repeats its shapes, so
    // the shapes of one frame show every place the glyph is on screen.
    let painted = |fixture: &mut Fixture| -> Vec<Rect> {
        fixture
            .frame_shapes()
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Ellipse(ellipse) => Some(Rect::from_center_size(ellipse.center, ellipse.radius * 2.0)),
                _ => None,
            })
            .collect()
    };

    let mut group = tools(&[1, 2]);
    group[0] = group[0].clone().icon(IconSpec::glyph(&Artwork));
    let (slots, last) = (Tracked::new(vec![ToolSlot::new(0, group)]), Tracked::new(LastUsed::default()));
    let mut fixture = Fixture::new(move |ui| {
        ToolRail::new("Tools", &slots, &1, &last).show_rail(ui, |_, _| {});
    });
    fixture.room(Vec2::new(200.0, 400.0)).settle();
    let button = rect(&fixture, "Brush");
    let face = painted(&mut fixture);
    assert!(!face.is_empty() && face.iter().all(|at| button.contains_rect(*at)), "the glyph paints the Brush button: {face:?} in {button:?}");

    // With the flyout open the glyph paints the Brush row too, and the Pencil row keeps its command's icon.
    fixture.frame(vec![secondary(button.center(), true), secondary(button.center(), false)]);
    fixture.settle();
    let pencil = rect(&fixture, "Pencil");
    let shown = painted(&mut fixture);
    assert!(
        shown.iter().any(|at| !button.intersects(*at) && !pencil.contains(at.center())),
        "the open flyout's Brush row paints the glyph too: {shown:?}, button {button:?}, Pencil row {pencil:?}"
    );
    assert!(shown.iter().all(|at| !pencil.contains_rect(*at)), "the Pencil row keeps its command's icon: {shown:?} in {pencil:?}");
}

/// A rail's active look reaches the face of its current tool: under `ActiveLook::Solid` the current tool's fill and
/// glyph both change from the accent look's, and its glyph reads on that fill.
#[trial]
fn the_solid_active_look_fills_the_current_tool_with_a_glyph_that_reads_on_it() {
    use crate::buttons::{ActiveLook, IconButton};
    let on_look = |look: ActiveLook| {
        let (slots, last) = (Tracked::new(vec![ToolSlot::new(0, tools(&[0, 1]))]), Tracked::new(LastUsed::default()));
        let mut fixture = Fixture::new(move |ui| {
            ToolRail::new("Tools", &slots, &0, &last).active_look(look).show_rail(ui, |_, _| {});
        });
        fixture.settle();
        let seen = fixture.styles_of(std::any::type_name::<IconButton<'static>>());
        let seen = seen.first().unwrap_or_else(|| panic!("the rail showed an icon button under {look:?}"));
        let glyph = seen.looks.icons.first().and_then(|icon| icon.color.on.map(|on| on.rest.egui()));
        let fill = seen.looks.surface.as_ref().and_then(|surface| surface.fill.on.map(|on| on.rest.egui()));
        (fill.expect("the face has an on fill"), glyph.expect("the glyph has an on colour"))
    };
    let (accent, solid) = (on_look(ActiveLook::Accent), on_look(ActiveLook::Solid));
    assert!(solid.0 != accent.0 && solid.1 != accent.1, "the solid look changes the fill and the glyph: {solid:?} against {accent:?}");
    let rgba = |c: egui::Color32| craft_theme::Rgba::rgb(c.r(), c.g(), c.b());
    let ratio = craft_theme::contrast_ratio(rgba(solid.0), rgba(solid.1));
    let least = craft_theme::non_text_contrast_min(craft_theme::Contrast::Standard);
    assert!(ratio >= least, "the glyph reads on the solid fill ({ratio:.2}:1, needs {least})");
}
