//! A scrolling body: the wheel and the thumb move it in the frame that carries them, and its content size and
//! scroll offset follow the content.

use craft_behavior::{ColumnWidth, PartKey};
use craft_theme::Size;
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, ContainerProps, MemoProps, MemoView, Props as _, RowAlign, Scroll, Show as _, ShowContainer as _, Sizing, Trigger};
use craft_ui::display::Text;
use craft_ui::layout_components::{Grid, Row};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::popover::Popover;
use craft_ui::runtime::env::RootEnv;
use craft_ui::runtime::focus::{FocusTarget, request};
use craft_ui::testing::layout::{Block, in_region, measured_block};
use craft_ui::testing::text::widget_id;
use craft_ui::testing::{Fixture, Frames, MemoRun, last_frame_memo_runs, pointer, trial};
use craft_ui::text::TextField;
use craft_ui_test_kit::body::Slab;
use egui::{Id, Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

const LINE: Vec2 = Vec2::new(100.0, 20.0);
/// Positions that should coincide, and a looser bound for positions that follow a drag.
const SAME: f32 = 0.5;
const BIG_STEP: f32 = 200.0;
const HUNDRED: f32 = 100.0;
/// How many view heights a thumb drag of 60 points over thirty 100-point children moves the content, at least.
const JUMP_VIEWS: f32 = 3.0;
/// What the gaps between lines add to a body's height, at most.
const GAPS: f32 = 20.0;
const VIEW: Vec2 = Vec2::new(300.0, 200.0);
/// How far a wheel step reaches into the child above the view.
const STEP: f32 = 10.0;
const ORIGIN: Pos2 = Pos2::new(10.0, 10.0);

/// What a frame of the body saw.
#[derive(Default)]
struct Seen {
    first_top: Cell<f32>,
    /// The height of the content, gaps included.
    content: Cell<f32>,
    body: Cell<Option<Rect>>,
}

fn wheel_at(frames: &mut Frames, at: Pos2, dy: f32, show: &mut impl FnMut(&mut Ui)) {
    frames.frame(vec![pointer::moved(at)], &mut *show);
    frames.frame(vec![pointer::wheel(dy)], &mut *show);
}

/// Children of a scrolling body that run only in view (`Lazy`): one far below the view does not run and keeps the
/// body's content size; scrolled into view, it runs again. A thumb drag that jumps several views shows children that
/// ran in that frame. Guards the out-of-view rule, its one store, and that the decision sees the painted offset.
#[trial]
fn an_out_of_view_child_does_not_run_until_it_scrolls_in() {
    const CHILDREN: usize = 30;
    let runs: Vec<Cell<usize>> = (0..CHILDREN).map(|_| Cell::new(0)).collect();
    let seen = Seen::default();
    // The rects of the children the last pass ran for real.
    let shown = RefCell::new(Vec::new());
    let mut show = |ui: &mut Ui| {
        shown.borrow_mut().clear();
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("panel").show(ui, |ui, cx| {
                seen.body.set(Some(cx.rect));
                seen.first_top.set(ui.next_widget_position().y);
                for (at, count) in runs.iter().enumerate() {
                    craft_ui::contract::Lazy::new(at, HUNDRED).show(ui, |ui| {
                        count.set(count.get() + 1);
                        let rect = Block::new(Vec2::new(LINE.x, HUNDRED)).show(ui).rect;
                        if !ui.is_sizing_pass() {
                            shown.borrow_mut().push(rect);
                        }
                    });
                }
                seen.content.set(ui.min_rect().height());
            });
        });
    };
    let mut frames = Frames::new();
    frames.idle(3, &mut show);
    let full = seen.content.get();
    let last = CHILDREN - 1;
    runs.iter().for_each(|count| count.set(0));
    frames.frame(vec![], &mut show);
    assert!(runs[0].get() > 0, "the child in view runs");
    assert_eq!(runs[last].get(), 0, "the child far below the view does not run");
    assert!((seen.content.get() - full).abs() <= SAME, "the content keeps its size: {} then {full}", seen.content.get());
    let view = seen.body.get().expect("the body ran");
    for _ in 0..CHILDREN {
        wheel_at(&mut frames, view.center(), -BIG_STEP, &mut show);
    }
    runs.iter().for_each(|count| count.set(0));
    frames.frame(vec![], &mut show);
    assert!(runs[last].get() > 0, "scrolled to the end, the last child runs");
    assert_eq!(runs[0].get(), 0, "and the first, far above the view, does not");
    assert!((seen.content.get() - full).abs() <= SAME, "the content keeps its size at the end");

    // Back at the top, a thumb drag of 60 points moves the content by several views in one frame.
    for _ in 0..CHILDREN {
        wheel_at(&mut frames, view.center(), BIG_STEP, &mut show);
    }
    let top0 = seen.first_top.get();
    let thumb = Pos2::new(view.max.x - 2.0, view.min.y + 4.0);
    frames.frame(vec![pointer::moved(thumb)], &mut show);
    frames.frame(vec![pointer::press(thumb)], &mut show);
    frames.frame(vec![pointer::moved(thumb + Vec2::new(0.0, 4.0))], &mut show);
    frames.frame(vec![pointer::moved(thumb + Vec2::new(0.0, 8.0))], &mut show);
    let before = top0 - seen.first_top.get();
    frames.frame(vec![pointer::moved(thumb + Vec2::new(0.0, 60.0))], &mut show);
    let jumped = top0 - seen.first_top.get();
    assert!(jumped - before > JUMP_VIEWS * view.height(), "the drag jumped several views: {before} -> {jumped}");
    let mut spans: Vec<(f32, f32)> = shown.borrow().iter().map(|rect| (rect.min.y, rect.max.y)).collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut covered = view.min.y;
    for (top, bottom) in spans {
        if top <= covered + GAPS {
            covered = covered.max(bottom);
        }
    }
    assert!(covered >= view.max.y, "the children in view after the jump ran in that frame: covered to {covered}, view {view:?}");
    frames.frame(vec![pointer::release(thumb + Vec2::new(0.0, 60.0))], &mut show);
}

/// A focus request for a control in a child far out of view runs that child, keeps the focus there, and the body
/// scrolls the control into view: the child's stops from its last run name it.
#[trial]
fn a_focus_request_into_an_out_of_view_child_runs_it_and_scrolls_it_in() {
    const CHILDREN: usize = 30;
    let runs: Vec<Cell<usize>> = (0..CHILDREN).map(|_| Cell::new(0)).collect();
    let buttons: Vec<Cell<(Id, Rect)>> = (0..CHILDREN).map(|_| Cell::new((Id::NULL, Rect::NOTHING))).collect();
    let view = Cell::new(Rect::NOTHING);
    // Every child runs once first, in a room that shows them all, so each has stops to name.
    let room = Cell::new(Vec2::new(VIEW.x, CHILDREN as f32 * 2.0 * HUNDRED));
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, room.get()), |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("panel").show(ui, |ui, cx| {
                view.set(cx.rect);
                for (at, (count, button)) in runs.iter().zip(&buttons).enumerate() {
                    craft_ui::contract::Lazy::new(at, HUNDRED).show(ui, |ui| {
                        count.set(count.get() + 1);
                        let out = Button::new(format!("Child {at}")).show(ui);
                        if !ui.is_sizing_pass() {
                            button.set((out.id, out.rect));
                        }
                        Block::new(Vec2::new(LINE.x, HUNDRED)).show(ui);
                    });
                }
            });
        });
    };
    let mut frames = Frames::new();
    frames.screen(room.get());
    frames.idle(3, &mut show);
    assert!(runs.iter().all(|count| count.get() > 0), "every child ran in the tall room");
    room.set(VIEW);
    frames.idle(1, &mut show);
    let last = CHILDREN - 1;
    runs.iter().for_each(|count| count.set(0));
    frames.frame(vec![], &mut show);
    assert_eq!(runs[last].get(), 0, "the child far below the view does not run");
    let target = buttons[last].get().0;
    request(&frames.ctx, FocusTarget::Id(target));
    frames.idle(3, &mut show);
    assert!(runs[last].get() > 0, "the requested child runs");
    assert_eq!(frames.ctx.memory(|memory| memory.focused()), Some(target), "the focus stays on the requested control");
    let (_, rect) = buttons[last].get();
    assert!(view.get().contains_rect(rect), "the body scrolled the control into view: {rect:?} in {:?}", view.get());
}

/// A child out of view runs nowhere, yet its stops keep their place in Tab order: a settled frame runs only the
/// child in view, and Tab from its control moves focus to the control of the next child, which then runs and scrolls
/// into view. Guards that a skipped `Lazy` registers the focus records of its last run in its place.
#[trial]
fn tab_reaches_the_control_of_a_child_out_of_view() {
    const CHILDREN: usize = 6;
    let runs: Vec<Cell<usize>> = (0..CHILDREN).map(|_| Cell::new(0)).collect();
    let buttons: Vec<Cell<(Id, Rect)>> = (0..CHILDREN).map(|_| Cell::new((Id::NULL, Rect::NOTHING))).collect();
    let view = Cell::new(Rect::NOTHING);
    // Every child runs once first, in a room that shows them all, so each has stops to name.
    let room = Cell::new(Vec2::new(VIEW.x, CHILDREN as f32 * 2.0 * VIEW.y));
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, room.get()), |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("panel").show(ui, |ui, cx| {
                view.set(cx.rect);
                for (at, (count, button)) in runs.iter().zip(&buttons).enumerate() {
                    craft_ui::contract::Lazy::new(at, HUNDRED).show(ui, |ui| {
                        count.set(count.get() + 1);
                        let out = Button::new(format!("Child {at}")).show(ui);
                        if !ui.is_sizing_pass() {
                            button.set((out.id, out.rect));
                        }
                        // Each child is taller than the view, so the next one starts out of view.
                        Block::new(Vec2::new(LINE.x, VIEW.y)).show(ui);
                    });
                }
            });
        });
    };
    let mut frames = Frames::new();
    frames.screen(room.get());
    frames.idle(3, &mut show);
    assert!(runs.iter().all(|count| count.get() > 0), "every child ran in the tall room");
    room.set(VIEW);
    request(&frames.ctx, FocusTarget::Id(buttons[0].get().0));
    frames.idle(3, &mut show);
    runs.iter().for_each(|count| count.set(0));
    frames.frame(vec![], &mut show);
    assert!(runs[0].get() > 0, "the child in view runs");
    assert!(runs[1..].iter().all(|count| count.get() == 0), "no child out of view runs: {:?}", runs.iter().map(Cell::get).collect::<Vec<_>>());
    let next = buttons[1].get().0;
    frames.frame(vec![craft_ui::testing::input::key_press(egui::Key::Tab, egui::Modifiers::NONE)], &mut show);
    frames.frame(vec![craft_ui::testing::focus::key_release(egui::Key::Tab, egui::Modifiers::NONE)], &mut show);
    frames.idle(2, &mut show);
    assert_eq!(frames.ctx.memory(|memory| memory.focused()), Some(next), "Tab moved focus to the next child's control");
    let (_, rect) = buttons[1].get();
    assert!(view.get().contains_rect(rect), "the body scrolled the control into view: {rect:?} in {:?}", view.get());
}

/// Where the control that leaves Page Down untaken stands in the scrolling body around it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Inner {
    /// In a scrolling body whose content fits.
    Fits,
    /// In a scrolling body with content to scroll.
    Overflows,
    /// In a popover opened inside the body, whose content fits.
    Popover,
}

/// Page Down goes past a scrolling body whose content fits to the one around it. A body with content to scroll takes
/// it, and a popover's body never passes it to what lies behind the popover.
#[trial]
fn page_down_passes_a_scrolling_body_whose_content_fits() {
    use craft_ui::contract::scroll_position;

    for inner in [Inner::Fits, Inner::Overflows, Inner::Popover] {
        let (outer_id, inner_id) = (Id::unique("page outer"), Id::unique("page inner"));
        let button = Rc::new(Cell::new(Id::NULL));
        let shown = Rc::clone(&button);
        let mut fixture = Fixture::new(move |ui| {
            let child = |ui: &mut Ui| {
                let out = Button::new("Child").show(ui);
                if !ui.is_sizing_pass() {
                    shown.set(out.id);
                }
            };
            in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
                Slab::new(ContainerProps::new().scroll(Scroll::vertical()).room_height(HUNDRED)).id(outer_id).show(ui, |ui, _| {
                    if inner == Inner::Popover {
                        Popover::new("Card", Bind::given(true)).show(ui, |ui, _| child(ui));
                    } else {
                        Slab::new(ContainerProps::new().room_height(HUNDRED / 2.0)).show(ui, |ui, _| {
                            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id(inner_id).show(ui, |ui, _| {
                                child(ui);
                                if inner == Inner::Overflows {
                                    Block::new(Vec2::new(LINE.x, 2.0 * VIEW.y)).show(ui);
                                }
                            });
                        });
                    }
                    Block::new(Vec2::new(LINE.x, 2.0 * VIEW.y)).show(ui);
                });
            });
        });
        fixture.room(VIEW + ORIGIN.to_vec2() * 2.0).settle();
        request(fixture.ctx(), FocusTarget::Id(button.get()));
        fixture.settle();
        fixture.key(egui::Key::PageDown, egui::Modifiers::NONE).settle();
        let (outer_y, inner_y) = (scroll_position(fixture.ctx(), outer_id).y, scroll_position(fixture.ctx(), inner_id).y);
        // One press moves the body around by one view, not by two.
        let page = if inner == Inner::Fits { f64::from(HUNDRED) } else { 0.0 };
        assert_eq!(outer_y, page, "{inner:?}: the place of the body around");
        assert_eq!(inner_y > 0.0, inner == Inner::Overflows, "{inner:?}: the inner body is at {inner_y}");
        if inner == Inner::Overflows {
            fixture.key(egui::Key::End, egui::Modifiers::NONE).settle();
            let end = scroll_position(fixture.ctx(), inner_id).y;
            fixture.key(egui::Key::PageDown, egui::Modifiers::NONE).settle();
            assert_eq!(scroll_position(fixture.ctx(), inner_id).y, end, "the inner body stays at its end");
            assert_eq!(scroll_position(fixture.ctx(), outer_id).y, 0.0, "a body at its end keeps the key");
        }
    }
}

/// A scroll region inside another: focus arriving at a control out of the inner region's view, which lies itself out
/// of the outer one's, scrolls the inner region to the control and the outer one to the part the inner one shows.
#[trial]
fn focus_out_of_view_in_a_nested_scroll_region_scrolls_both_regions_to_it() {
    const BUTTONS: usize = 6;
    let buttons: Vec<Cell<(Id, Rect)>> = (0..BUTTONS).map(|_| Cell::new((Id::NULL, Rect::NOTHING))).collect();
    let (outer, inner) = (Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING));
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical()).room_height(VIEW.y / 2.0)).id_salt("outer").show(ui, |ui, cx| {
                outer.set(cx.rect);
                Block::new(Vec2::new(LINE.x, 2.0 * VIEW.y)).show(ui);
                Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("inner").show(ui, |ui, cx| {
                    inner.set(cx.rect);
                    for button in &buttons {
                        let out = Button::new("Child").show(ui);
                        if !ui.is_sizing_pass() {
                            button.set((out.id, out.rect));
                        }
                        Block::new(Vec2::new(LINE.x, HUNDRED)).show(ui);
                    }
                });
            });
        });
    };
    let mut frames = Frames::new();
    frames.screen(VIEW + ORIGIN.to_vec2());
    frames.idle(3, &mut show);
    let (target, rect) = buttons[BUTTONS - 2].get();
    assert!(!outer.get().intersects(rect), "the control starts out of view");
    request(&frames.ctx, FocusTarget::Id(target));
    frames.idle(4, &mut show);
    let (_, rect) = buttons[BUTTONS - 2].get();
    assert!(inner.get().contains_rect(rect), "the inner region shows the control: {rect:?} in {:?}", inner.get());
    assert!(outer.get().contains_rect(rect), "the outer region shows it too: {rect:?} in {:?}", outer.get());
}

/// Lazy cards in the rows of a grid, each keyed by itself: a change of the column count regroups the rows and runs
/// only the cards in view, the cards out of view keeping their extents; the rows in view are as tall as their
/// tallest card. Guards that a `Lazy` in a `Grid` holds its cell, run or skipped.
#[trial]
fn a_column_change_of_lazy_grid_cells_runs_only_the_cells_in_view() {
    const CHILDREN: usize = 30;
    const ONE: &[ColumnWidth] = &[ColumnWidth::fill(1.0)];
    const TWO: &[ColumnWidth] = &[ColumnWidth::fill(1.0); 2];
    let runs: Vec<Cell<usize>> = (0..CHILDREN).map(|_| Cell::new(0)).collect();
    let columns = Cell::new(2);
    // The rects of the cards the last pass ran for real.
    let shown = RefCell::new(Vec::new());
    let mut show = |ui: &mut Ui| {
        shown.borrow_mut().clear();
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("panel").show(ui, |ui, _| {
                let count = columns.get();
                for (row, chunk) in runs.chunks(count).enumerate() {
                    Grid::new(if count == 1 { ONE } else { TWO }).id_salt(("row", row)).show(ui, |ui, _| {
                        for (at, runs) in chunk.iter().enumerate() {
                            let index = row * count + at;
                            craft_ui::contract::Lazy::new(index, HUNDRED).show(ui, |ui| {
                                runs.set(runs.get() + 1);
                                // Cards of one row differ in height.
                                let rect = Block::new(Vec2::new(LINE.x, HUNDRED + GAPS * (index % 3) as f32)).show(ui).rect;
                                if !ui.is_sizing_pass() {
                                    shown.borrow_mut().push(rect);
                                }
                            });
                        }
                    });
                }
            });
        });
    };
    let mut frames = Frames::new();
    frames.idle(3, &mut show);
    for count in [1, 2] {
        columns.set(count);
        runs.iter().for_each(|runs| runs.set(0));
        frames.frame(vec![], &mut show);
        let ran = runs.iter().filter(|runs| runs.get() > 0).count();
        assert!(runs[0].get() > 0, "at {count} columns the card in view runs");
        assert_eq!(runs[CHILDREN - 1].get(), 0, "at {count} columns the card far below the view does not run");
        assert!(ran < CHILDREN / 2, "at {count} columns only the cards in view run: {ran} of {CHILDREN}");
        let shown = shown.borrow();
        for (i, a) in shown.iter().enumerate() {
            for b in &shown[i + 1..] {
                assert!(!a.shrink(SAME).intersects(b.shrink(SAME)), "at {count} columns the cards that ran overlap: {a:?} and {b:?}");
            }
        }
    }
}

/// A single grid culls rows at their own positions, including in the first sizing sweep.
#[trial]
fn a_fresh_multirow_grid_culls_lazy_cells_at_their_rows() {
    const CELLS: usize = 24;
    const COLUMNS: &[ColumnWidth] = &[ColumnWidth::fill(1.0); 2];
    let runs = [const { Cell::new(0) }; CELLS];
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("multirow_lazy").show(ui, |ui, _| {
                Grid::new(COLUMNS).show(ui, |ui, _| {
                    for (index, runs) in runs.iter().enumerate() {
                        craft_ui::contract::Lazy::new(index, HUNDRED).show(ui, |ui| {
                            runs.set(runs.get() + 1);
                            Block::new(Vec2::new(LINE.x, HUNDRED)).show(ui);
                        });
                    }
                });
            });
        });
    };
    let mut frames = Frames::new();
    frames.frame(vec![], &mut show);
    assert!(runs[0].get() > 0 && runs[1].get() > 0, "both cells in the first row run");
    assert_eq!(runs[CELLS - 1].get(), 0, "the last row starts outside the view");
    for _ in 0..10 {
        wheel_at(&mut frames, ORIGIN + VIEW / 2.0, -BIG_STEP, &mut show);
    }
    assert!(runs[CELLS - 1].get() > 0, "the last row runs when scrolled into view");
}

/// Text can wrap much more in the minimum-width sweep than in the layout shown on screen.
/// A visible cell beneath it still supplies the width that tells the grid to stack.
#[trial]
fn a_visible_lazy_cell_can_make_a_grid_stack_during_the_width_probe() {
    const COLUMNS: &[ColumnWidth] = &[ColumnWidth::Content; 2];
    let first = Cell::new(Rect::NOTHING);
    let second = Cell::new(Rect::NOTHING);
    let paragraph = "word ".repeat(48);
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("minimum_width_grid").show(ui, |ui, _| {
                Grid::new(COLUMNS).show(ui, |ui, _| {
                    let text = Text::new(paragraph.clone()).show(ui);
                    let block = Block::new(Vec2::new(VIEW.x * 0.62, LINE.y)).show(ui);
                    if !ui.is_sizing_pass() {
                        first.set(text.rect);
                        second.set(block.rect);
                    }
                    craft_ui::contract::Lazy::new("visible_lower_row", LINE.y).show(ui, |ui| {
                        Block::new(Vec2::new(VIEW.x * 0.62, LINE.y)).show(ui);
                    });
                    Block::new(Vec2::new(LINE.y, LINE.y)).show(ui);
                });
            });
        });
    };
    Frames::new().frame(vec![], &mut show);
    let (text, cell) = (first.get(), second.get());
    assert!(
        text.is_finite() && cell.is_finite() && (cell.left() - text.left()).abs() < 1.0 && cell.top() >= text.bottom(),
        "the two wide columns stack below the paragraph: {text:?} and {cell:?}"
    );
}

/// A wide cell can move out of the viewport when it makes the Grid stack. Scrolling past its old
/// row must preserve the stacked layout until the cell comes into view at its new position.
#[trial]
fn a_wide_lazy_cell_stays_reachable_after_its_grid_stacks() {
    scrolling_a_grid_with_a_wide_lazy_cell(WideCellChange::None);
}

#[trial]
fn changing_density_discards_a_hidden_grid_cells_old_width() {
    scrolling_a_grid_with_a_wide_lazy_cell(WideCellChange::Style {
        change: |frames| frames.root(RootEnv::new().density(Size::Comfortable)),
        narrows: true,
    });
}

#[trial]
fn changing_fonts_discards_a_hidden_grid_cells_old_width() {
    scrolling_a_grid_with_a_wide_lazy_cell(WideCellChange::Style {
        change: |frames| {
            let mut definitions = frames.ctx.fonts(|fonts| fonts.definitions().clone());
            definitions.families.insert(egui::FontFamily::Name("grid width trial".into()), Vec::new());
            frames.ctx.set_fonts(definitions);
            // A direct egui change leaves the outer body's style key alone. Run its next
            // sizing pass without clearing the lazy cell's retained width.
            craft_ui::testing::forget_measurements(&frames.ctx);
        },
        narrows: true,
    });
}

#[trial]
fn changing_density_keeps_a_grid_stacked_when_its_hidden_cell_is_still_wide() {
    scrolling_a_grid_with_a_wide_lazy_cell(WideCellChange::Style {
        change: |frames| frames.root(RootEnv::new().density(Size::Comfortable)),
        narrows: false,
    });
}

#[trial]
fn a_lazy_cell_that_narrows_in_its_stacked_row_lets_the_grid_unstack() {
    scrolling_a_grid_with_a_wide_lazy_cell(WideCellChange::NarrowInView);
}

/// A hidden child still reserves its known width for the wrapping text beside it in a SpaceBetween row.
#[trial]
fn space_between_sizing_reserves_the_width_of_its_hidden_lazy_child() {
    let text = Cell::new(Rect::NOTHING);
    let lazy_visible = Cell::new(false);
    let paragraph = "topic ".repeat(19);
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("spaced_lazy_row").show(ui, |ui, _| {
                if !ui.is_sizing_pass() {
                    lazy_visible.set(false);
                }
                Row::new().align(RowAlign::SpaceBetween).fill_width().show(ui, |ui, _| {
                    let first = Text::new(paragraph.clone()).show(ui);
                    if !ui.is_sizing_pass() {
                        text.set(first.rect);
                    }
                    craft_ui::contract::Lazy::new("spaced", LINE.y).show(ui, |ui| {
                        Block::new(Vec2::new(HUNDRED, LINE.y)).show(ui);
                        if !ui.is_sizing_pass() {
                            lazy_visible.set(true);
                        }
                    });
                });
                for _ in 0..4 {
                    Block::new(Vec2::new(LINE.x, HUNDRED)).show(ui);
                }
            });
        });
    };
    let mut frames = Frames::new();
    frames.frame(vec![], &mut show);
    let visible = text.get();
    assert!(lazy_visible.get(), "the row first measures the lazy child in view");
    wheel_at(&mut frames, ORIGIN + VIEW / 2.0, -BIG_STEP, &mut show);
    assert!(!lazy_visible.get(), "scrolling carries the lazy child out of view");
    craft_ui::testing::forget_measurements(&frames.ctx);
    frames.frame(vec![], &mut show);
    assert!(text.get().width() <= visible.width() + SAME, "the lazy child's width stays reserved: {visible:?} to {:?}", text.get());
}

enum WideCellChange {
    None,
    Style { change: fn(&mut Frames), narrows: bool },
    NarrowInView,
    MoveWhileHidden,
}

/// The Grid still needs a wide cell's minimum when that same keyed cell moves to another column out of view.
#[trial]
fn moving_a_hidden_keyed_grid_cell_keeps_its_width_constraint() {
    scrolling_a_grid_with_a_wide_lazy_cell(WideCellChange::MoveWhileHidden);
}

fn scrolling_a_grid_with_a_wide_lazy_cell(change: WideCellChange) {
    const COLUMNS: &[ColumnWidth] = &[ColumnWidth::Content; 3];
    let first = Cell::new(Rect::NOTHING);
    let second = Cell::new(Rect::NOTHING);
    let wide = Cell::new(Rect::NOTHING);
    let view = Cell::new(Rect::NOTHING);
    let wide_width = Cell::new(VIEW.x * 0.7);
    let wide_index = Cell::new(5);
    let narrow_seen = Cell::new(false);
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("stacked_lazy_grid").show(ui, |ui, cx| {
                if !ui.is_sizing_pass() {
                    view.set(cx.rect);
                    wide.set(Rect::NOTHING);
                }
                Grid::new(COLUMNS).show(ui, |ui, _| {
                    for index in 0..12 {
                        if index == wide_index.get() {
                            craft_ui::contract::Lazy::new("wide", HUNDRED).show(ui, |ui| {
                                let rect = Block::new(Vec2::new(wide_width.get(), HUNDRED)).show(ui).rect;
                                if !ui.is_sizing_pass() {
                                    wide.set(rect);
                                    if rect.width() < VIEW.x * 0.7 {
                                        narrow_seen.set(true);
                                    }
                                }
                            });
                        } else {
                            let rect = Block::new(Vec2::new(VIEW.x / 4.0, HUNDRED)).show(ui).rect;
                            if !ui.is_sizing_pass() {
                                match index {
                                    0 => first.set(rect),
                                    1 => second.set(rect),
                                    _ => {}
                                }
                            }
                        }
                    }
                });
            });
        });
    };
    let stacked = || {
        let (a, b) = (first.get(), second.get());
        a.is_finite() && b.is_finite() && (a.left() - b.left()).abs() <= SAME && b.top() >= a.bottom()
    };
    let mut frames = Frames::new();
    frames.frame(vec![], &mut show);
    assert!(stacked(), "the wide cell makes the first two cells stack: {:?}, {:?}", first.get(), second.get());
    assert!(!wide.get().is_finite(), "the wide cell does not run below the initial viewport");

    let starting_top = first.get().top();
    wheel_at(&mut frames, view.get().center(), -BIG_STEP - HUNDRED / 2.0, &mut show);
    assert!(first.get().top() < starting_top, "the wheel moves the grid");
    assert!(stacked(), "the grid stays stacked after scrolling past the old row: {:?}, {:?}", first.get(), second.get());
    assert!(!wide.get().is_finite(), "the stacked row does not run while it is still below the viewport");

    if matches!(change, WideCellChange::MoveWhileHidden) {
        wide_index.set(4);
        craft_ui::testing::forget_measurements(&frames.ctx);
        frames.frame(vec![], &mut show);
        assert!(stacked(), "the moved cell still needs the stacked layout: {:?} and {:?}", first.get(), second.get());
        return;
    }

    if let WideCellChange::Style { change, narrows } = change {
        if narrows {
            wide_width.set(VIEW.x / 4.0);
        }
        change(&mut frames);
        frames.frame(vec![], &mut show);
        let (a, b) = (first.get(), second.get());
        assert!(a.is_finite() && b.is_finite(), "both cells have positions: {a:?} and {b:?}");
        if narrows {
            assert!(b.left() >= a.right(), "the old width no longer keeps the grid stacked: {a:?} and {b:?}");
        } else {
            assert!(stacked(), "the hidden cell still needs the stacked layout: {a:?} and {b:?}");
        }
        return;
    }

    let mut reached = false;
    for _ in 0..6 {
        wheel_at(&mut frames, view.get().center(), -HUNDRED, &mut show);
        assert!(stacked(), "the grid keeps the stacked rows: {:?}, {:?}", first.get(), second.get());
        if wide.get().is_finite() && view.get().intersects(wide.get()) {
            reached = true;
            break;
        }
    }
    assert!(reached, "the wide cell runs in its stacked row as it scrolls into view");
    if matches!(change, WideCellChange::NarrowInView) {
        wide_width.set(VIEW.x / 4.0);
        frames.frame(vec![], &mut show);
        assert!(narrow_seen.get(), "a visible pass sees the cell at its narrower width");
        craft_ui::testing::forget_measurements(&frames.ctx);
        frames.frame(vec![], &mut show);
        let (a, b) = (first.get(), second.get());
        assert!(a.is_finite() && b.is_finite() && b.left() >= a.right(), "the narrower cell allows the columns to fit side by side: {a:?}, {b:?}");
    }
}

/// Regression: a Lazy card that fills its grid cell took the cell the row's kept measure gave it, so content that grew
/// inside it stayed clipped at the old row height. A change inside a Lazy reaches the bodies around it: the row grows
/// to the card's new content in the frame of the change.
#[trial]
fn content_that_grows_inside_a_lazy_cell_that_fills_it_grows_its_row() {
    const TWO: &[ColumnWidth] = &[ColumnWidth::fill(1.0); 2];
    let tall = Cell::new(LINE.y);
    let card = Cell::new(Rect::NOTHING);
    let content = Cell::new(Rect::NOTHING);
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("panel").show(ui, |ui, _| {
                Grid::new(TWO).show(ui, |ui, _| {
                    for index in 0..2 {
                        craft_ui::contract::Lazy::new(index, LINE.y).show(ui, |ui| {
                            let filled = Slab::new(ContainerProps::new().sizing(Sizing::Fill).scroll(Scroll::vertical()))
                                .show(ui, |ui, _| Block::new(Vec2::new(LINE.x, if index == 0 { tall.get() } else { LINE.y })).show(ui).rect);
                            if let (0, false, Some(rect)) = (index, ui.is_sizing_pass(), filled.inner) {
                                card.set(filled.output.rect);
                                content.set(rect);
                            }
                        });
                    }
                });
            });
        });
    };
    let mut frames = Frames::new();
    frames.idle(3, &mut show);
    assert!(card.get().contains_rect(content.get()), "the card holds its content: {:?} in {:?}", content.get(), card.get());
    tall.set(HUNDRED);
    frames.frame(vec![], &mut show);
    assert!(content.get().height() > LINE.y + SAME, "the content grew: {:?}", content.get());
    assert!(card.get().expand(SAME).contains_rect(content.get()), "the card grew to its content: {:?} in {:?}", content.get(), card.get());
}

/// A memoized line as wide as its view.
#[derive(MemoProps)]
struct Line {
    at: usize,
}

fn line(props: &mut Line, ui: &mut Ui) -> usize {
    Block::new(Vec2::new(ui.available_width(), LINE.y)).show(ui);
    props.at
}

/// A memoized block whose measured width is `width`: a new width asks the body around it to measure again.
#[derive(MemoProps)]
struct Grown {
    width: f32,
}

fn grown(props: &mut Grown, ui: &mut Ui) -> f32 {
    measured_block(ui, "grown", Vec2::new(props.width, LINE.y));
    Block::new(Vec2::new(props.width, LINE.y)).show(ui);
    props.width
}

/// Count trial: an overflowing scrolling body's measuring run lays its content out once, at the view beside the bar.
/// In a pass that measures the body again, its settled memoized children in view replay in the measuring run as in
/// the real run: none runs a measuring run at another width.
#[trial]
fn an_overflowing_bodys_settled_memo_children_run_no_measuring_run_when_it_measures_again() {
    let width = Cell::new(40.0);
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("memo_lines").show(ui, |ui, _| {
                MemoView::new("grown", Grown { width: width.get() }, grown).show(ui);
                for at in 0..30 {
                    MemoView::new(("line", at), Line { at }, line).show(ui);
                }
            });
        });
    };
    let mut frames = Frames::new();
    frames.idle(5, &mut show);
    width.set(60.0);
    frames.idle(1, &mut show);
    let runs = last_frame_memo_runs(&frames.ctx);
    let ran = |name: &str| runs.iter().filter(|(of, _, run)| of.contains(name) && *run == MemoRun::Ran).count();
    assert!(ran("::Grown") >= 2, "the changed view ran in the body's measuring run and its real run: {runs:?}");
    assert!(runs.iter().any(|(of, _, run)| of.contains("::Line") && *run == MemoRun::Replayed), "the lines in view took part: {runs:?}");
    assert_eq!(ran("::Line"), 0, "no settled line ran, in a measuring run or the real run: {runs:?}");
}

/// A memoized view holding one button, `Line <at>`.
#[derive(MemoProps)]
struct Labeled {
    at: usize,
}

fn labeled(props: &mut Labeled, ui: &mut Ui) -> usize {
    Button::new(format!("Line {}", props.at)).show(ui);
    props.at
}

/// The buttons of 30 memoized views in a scrolling body the first few fill, each view shown out of view when `out`
/// holds: whether the first and the last button have accessibility nodes after the body settles.
fn labeled_nodes(out: bool) -> (bool, bool) {
    let mut fixture = Fixture::new(move |ui| {
        Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("labeled").show(ui, |ui, _| {
            for at in 0..30 {
                let view = MemoView::new(("labeled", at), Labeled { at }, labeled);
                let view = if out { view.shown_out_of_view() } else { view };
                view.show(ui);
            }
        });
    });
    fixture.room(VIEW).settle();
    (fixture.by_label("Line 0").is_some(), fixture.by_label("Line 29").is_some())
}

/// A memoized view in a scrolling body takes its extent out of view without running; one shown out of view runs or
/// replays there, so its button keeps its node while the body has scrolled away from it.
#[trial]
fn a_memo_view_shown_out_of_view_keeps_its_nodes_out_of_view() {
    assert_eq!(labeled_nodes(false), (true, false), "out of view, a view's button has no node");
    assert_eq!(labeled_nodes(true), (true, true), "a view shown out of view keeps its button's node");
}

/// A vertical scroll body of `Lazy` children, child `at` as tall as `height(at)` and estimated at `estimate(at)`
/// before it ran. It counts each child's runs and keeps the rects of the children the last real pass ran.
struct LazyColumn {
    runs: Vec<Cell<usize>>,
    shown: RefCell<Vec<(usize, Rect)>>,
    view: Cell<Rect>,
    /// The child the next frames ask to reveal.
    reveal: Cell<Option<usize>>,
    /// Whether the body shows at all: hidden, as a tab switched away is.
    visible: Cell<bool>,
}

impl LazyColumn {
    fn new(children: usize) -> Self {
        LazyColumn {
            runs: (0..children).map(|_| Cell::new(0)).collect(),
            shown: RefCell::new(Vec::new()),
            view: Cell::new(Rect::NOTHING),
            reveal: Cell::new(None),
            visible: Cell::new(true),
        }
    }

    fn show(&self, ui: &mut Ui, height: impl Fn(usize) -> f32, estimate: impl Fn(usize) -> f32) {
        self.shown.borrow_mut().clear();
        if !self.visible.get() {
            return;
        }
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("column").show(ui, |ui, cx| {
                self.view.set(cx.rect);
                for (at, count) in self.runs.iter().enumerate() {
                    craft_ui::contract::Lazy::new(at, estimate(at)).reveal(self.reveal.get() == Some(at)).show(ui, |ui| {
                        count.set(count.get() + 1);
                        let rect = Block::new(Vec2::new(LINE.x, height(at))).show(ui).rect;
                        if !ui.is_sizing_pass() && !craft_ui::testing::is_measuring(ui.ctx()) {
                            self.shown.borrow_mut().push((at, rect));
                        }
                    });
                }
            });
        });
    }

    /// The children that ran since the counts were last cleared, in order.
    fn ran(&self) -> Vec<usize> {
        (0..self.runs.len()).filter(|&at| self.runs[at].get() > 0).collect()
    }

    fn clear(&self) {
        self.runs.iter().for_each(|count| count.set(0));
    }

    /// The rect each child took in the last real run of the last pass that ran it.
    fn rects(&self) -> BTreeMap<usize, Rect> {
        self.shown.borrow().iter().copied().collect()
    }

    /// The first child the last real pass ran whose rect reaches into the view, with its rect.
    fn top(&self) -> Option<(usize, Rect)> {
        let view = self.view.get();
        self.rects().into_iter().find(|(_, rect)| rect.max.y > view.min.y)
    }
}

/// Real heights that differ from child to child.
fn varied(at: usize) -> f32 {
    HUNDRED + GAPS * (at % 3) as f32
}

/// The first show of a scroll body runs only the children in view: the children past the view take their estimates,
/// whether those are short or long. Guards that a child never shown is placed by its estimate, not run.
#[trial]
fn a_first_show_runs_only_the_lazy_children_in_view() {
    const CHILDREN: usize = 40;
    let column = LazyColumn::new(CHILDREN);
    let mut show = |ui: &mut Ui| column.show(ui, varied, |at| if at % 2 == 0 { HUNDRED / 2.0 } else { 2.0 * HUNDRED });
    let mut frames = Frames::new();
    frames.idle(3, &mut show);
    let ran = column.ran();
    assert!(ran.len() < CHILDREN / 2, "only the children in view ran: {ran:?}");
    assert_eq!(ran, (0..ran.len()).collect::<Vec<_>>(), "the children that ran are the first ones");
    let bottom = column.rects().values().map(|rect| rect.max.y).fold(f32::MIN, f32::max);
    assert!(bottom >= column.view.get().max.y, "the children that ran fill the view: down to {bottom}, view {:?}", column.view.get());
}

/// A scroll body hidden for a while (a tab switched away) and shown again runs only the children in view, and shows
/// the same content where it was: the children keep their extents while the body is hidden, and its scroll position
/// names the same child. Guards the kept entries of a scroll area that does not run.
#[trial]
fn a_scroll_area_shown_again_runs_only_the_children_in_view() {
    const CHILDREN: usize = 40;
    let column = LazyColumn::new(CHILDREN);
    let mut show = |ui: &mut Ui| column.show(ui, varied, |_| HUNDRED / 2.0);
    let mut frames = Frames::new();
    frames.idle(3, &mut show);
    let view = column.view.get();
    for _ in 0..8 {
        wheel_at(&mut frames, view.center(), -BIG_STEP, &mut show);
    }
    frames.idle(2, &mut show);
    let (child, rect) = column.top().expect("a child in view");
    assert!(child > 0, "the wheel moved the content");
    column.visible.set(false);
    frames.idle(4, &mut show);
    // Past the time the framework keeps a hidden component's shown memory.
    frames.advance(2.0);
    frames.idle(4, &mut show);
    column.visible.set(true);
    column.clear();
    frames.frame(vec![], &mut show);
    let shown = column.rects();
    for at in column.ran() {
        let ran = shown.get(&at).unwrap_or_else(|| panic!("child {at} ran in the measuring run only"));
        assert!(ran.intersects(view), "only children in view ran: child {at} at {ran:?}, view {view:?}");
    }
    let (again, at) = column.top().expect("a child in view");
    assert_eq!(again, child, "the same child is at the top of the view");
    assert!((at.min - rect.min).length() <= SAME, "and at the same place: {at:?}, then {rect:?}");
}

/// A child above the view that runs for the first time, as a wheel step up brings it in, is taller than its estimate:
/// the children in view move only by the wheel's step, in the frame it runs, and the frame after runs no
/// extra pass. Guards the scroll anchor: the scroll position follows the first child at or after the view's start.
#[trial]
fn content_in_view_stays_when_an_estimate_above_it_resolves() {
    const CHILDREN: usize = 40;
    let column = LazyColumn::new(CHILDREN);
    let mut show = |ui: &mut Ui| column.show(ui, |_| HUNDRED, |_| HUNDRED / 2.0);
    let mut frames = Frames::new();
    frames.idle(3, &mut show);
    let view = column.view.get();
    // A thumb drag jumps past children that never ran.
    let thumb = Pos2::new(view.max.x - 2.0, view.min.y + 4.0);
    frames.frame(vec![pointer::moved(thumb)], &mut show);
    frames.frame(vec![pointer::press(thumb)], &mut show);
    frames.frame(vec![pointer::moved(thumb + Vec2::new(0.0, 4.0))], &mut show);
    frames.frame(vec![pointer::moved(thumb + Vec2::new(0.0, 60.0))], &mut show);
    frames.frame(vec![pointer::release(thumb + Vec2::new(0.0, 60.0))], &mut show);
    frames.idle(2, &mut show);
    let before = column.rects();
    // Where a child starts: the rects are clipped to the view, and one clipped at its start ends a child's height
    // after it.
    let start = |rect: &Rect| if rect.min.y <= view.min.y + SAME { rect.max.y - HUNDRED } else { rect.min.y };
    let (first, top) = column.top().expect("a child in view");
    let above = first.checked_sub(1).expect("the drag moved past the first children");
    assert_eq!(column.runs[above].get(), 0, "child {above} above the view never ran");
    // Up past the start of the first child in view, into the one above it.
    let wheel = view.min.y - start(&top) + STEP;
    frames.frame(vec![pointer::moved(view.center())], &mut show);
    let idle = frames.frame(vec![], &mut show);
    let resolved = frames.frame(vec![pointer::wheel(wheel)], &mut show);
    assert!(column.runs[above].get() > 0, "the child the wheel brought in ran");
    let after = column.rects();
    let moved: Vec<(usize, f32)> = before.iter().filter_map(|(at, rect)| Some((*at, start(after.get(at)?) - start(rect)))).collect();
    let &(_, step) = moved.first().expect("children in view ran in both frames");
    for (at, by) in &moved {
        assert!((by - step).abs() <= SAME, "child {at} moved with the others: {by}, then {step}");
    }
    // Without the anchor the content would move by the wheel and by what the estimate above it grew, half a child.
    assert!((step - wheel).abs() < HUNDRED / 4.0, "the content moved by the wheel's {wheel}, not by the resolved estimate: {step}");
    let next = frames.frame(vec![], &mut show);
    assert!(resolved > idle, "the frame the estimate resolved in ran the pass again at the anchored offset");
    assert_eq!(next, idle, "an idle frame after it runs no extra pass");
}

/// Wheel steps that leave the offset between two pixels move the content by whole pixels, up to a pixel more or less
/// than the step: the anchor's child is where the content moved it, so the frame runs no second pass. Guards that the
/// anchor rule compares the places of the content, not the offset, with the places of the children.
#[trial]
fn a_wheel_step_to_an_offset_between_pixels_runs_no_extra_pass() {
    const CHILDREN: usize = 40;
    let column = LazyColumn::new(CHILDREN);
    let mut show = |ui: &mut Ui| column.show(ui, |_| HUNDRED, |_| HUNDRED);
    let mut frames = Frames::new();
    frames.pixels_per_point(1.0);
    frames.idle(3, &mut show);
    let end = |column: &LazyColumn| column.rects().get(&0).expect("the first child is in view").max.y;
    let rest = end(&column);
    // The first step brings a child into view that never ran, so its frame may run a second pass for that child.
    wheel_at(&mut frames, column.view.get().center(), -10.4, &mut show);
    frames.idle(2, &mut show);
    let idle = frames.frame(vec![], &mut show);
    // The offset after each step and where the content is then: a step of 1.1 from 10.4 moves the content 2 points.
    for (step, offset, placed) in [(1.1, 11.5, 12.0), (-1.1, 10.4, 10.0), (1.1, 11.5, 12.0)] {
        let passes = frames.frame(vec![pointer::wheel(-step)], &mut show);
        assert_eq!(passes, idle, "the step of {step} to the offset {offset} runs no extra pass");
        let moved = rest - end(&column);
        assert!((moved - placed).abs() < 0.01, "at the offset {offset} the content is {placed} points up: {moved}");
    }
}

/// A reveal of a child far below the view that never ran glides the body to it: the frames between show children
/// between the start and the child at the top, each frame runs only the children in view, and the child ends at the
/// view's start. Guards `Lazy::reveal`: a skipped child placed by its estimate is a target, and the glide follows
/// its place while the estimates before it resolve.
#[trial]
fn a_revealed_child_glides_to_the_view_start() {
    const CHILDREN: usize = 40;
    // Frames the glide may take: two seconds at 60 Hz.
    const GLIDE_FRAMES: usize = 120;
    let column = LazyColumn::new(CHILDREN);
    let mut show = |ui: &mut Ui| column.show(ui, varied, |_| HUNDRED / 2.0);
    let mut frames = Frames::new();
    frames.idle(3, &mut show);
    let target = CHILDREN - 6;
    assert_eq!(column.runs[target].get(), 0, "the child far below the view never ran");
    column.reveal.set(Some(target));
    frames.frame(vec![], &mut show);
    column.reveal.set(None);
    let mut between = 0;
    let mut arrived = false;
    for _ in 0..GLIDE_FRAMES {
        column.clear();
        frames.frame(vec![], &mut show);
        let view = column.view.get();
        let rects = column.rects();
        for at in column.ran() {
            let rect = rects.get(&at).expect("a child that ran has a rect");
            assert!(rect.intersects(view), "frame ran child {at} out of view: {rect:?} in {view:?}");
        }
        let (top, rect) = column.top().expect("a child in view");
        if top == target && (rect.min.y - view.min.y).abs() <= SAME {
            arrived = true;
            break;
        }
        if top > 0 && top < target {
            between += 1;
        }
    }
    assert!(arrived, "the child reached the view's start");
    assert!(between > 1, "the glide showed offsets between the start and the child: {between} frames");
}

/// A reveal glide comes to rest over children whose heights are off the pixel grid. Its aim is the child's place,
/// which moves by a fraction of a point as the offset moves, so the offset never equals the aim exactly: the glide
/// ends within a pixel of it. Guards that no frame is asked for once the child is at the view's start, in short and
/// long lists and after the body has been at rest for a while.
#[trial]
fn a_reveal_glide_over_children_of_fractional_height_comes_to_rest() {
    // Frames the glide may take: ten seconds at 60 Hz.
    const GLIDE_FRAMES: usize = 600;
    for (children, height) in [(20, 100.3), (60, 100.3), (60, 100.25), (60, 101.7), (60, HUNDRED), (600, 100.4)] {
        let column = LazyColumn::new(children);
        let mut show = |ui: &mut Ui| column.show(ui, |_| height, |_| height);
        let mut frames = Frames::new();
        frames.idle(3, &mut show);
        frames.advance(30.0);
        let target = children - 6;
        column.reveal.set(Some(target));
        frames.frame(vec![], &mut show);
        column.reveal.set(None);
        let rested = (0..GLIDE_FRAMES).find(|_| {
            frames.frame(vec![], &mut show);
            !frames.ctx.has_requested_repaint()
        });
        assert!(rested.is_some(), "{children} children of {height} points: the glide still asks for a frame after {GLIDE_FRAMES} frames");
        let view = column.view.get();
        let (top, rect) = column.top().expect("a child in view");
        assert!(
            top == target && (rect.min.y - view.min.y).abs() <= 1.0,
            "{children} children of {height} points: child {top} at {} rests at the view's start {}",
            rect.min.y,
            view.min.y
        );
    }
}

/// A wheel turned while a reveal glide still runs ends the glide: once the input stops, the content stays where the
/// wheel left it and the glide does not resume toward its child. Guards that the cleared glide is stored, not only
/// dropped for the frame of the move.
#[trial]
fn a_wheel_during_a_reveal_glide_ends_it() {
    const CHILDREN: usize = 40;
    // Frames the glide would take to finish: two seconds at 60 Hz.
    const GLIDE_FRAMES: usize = 120;
    let column = LazyColumn::new(CHILDREN);
    let mut show = |ui: &mut Ui| column.show(ui, varied, |_| HUNDRED / 2.0);
    let mut frames = Frames::new();
    frames.idle(3, &mut show);
    let target = CHILDREN - 6;
    column.reveal.set(Some(target));
    frames.frame(vec![], &mut show);
    column.reveal.set(None);
    frames.idle(4, &mut show);
    let (gliding, _) = column.top().expect("a child in view");
    assert!(gliding > 0 && gliding < target, "the glide is under way: child {gliding} at the top");
    let view = column.view.get();
    for _ in 0..3 {
        wheel_at(&mut frames, view.center(), BIG_STEP, &mut show);
    }
    let (left, rect) = column.top().expect("a child in view");
    frames.idle(GLIDE_FRAMES, &mut show);
    let (top, at) = column.top().expect("a child in view");
    assert_eq!(top, left, "the child the wheel left at the top is still there, not the glide's child {target}");
    assert!((at.min.y - rect.min.y).abs() <= SAME, "and at the same place: {at:?}, then {rect:?}");
}

/// A press on a field the view shows only in part focuses it where it lies: the body moves no content under the held
/// press. Tab to the same field from one in view scrolls it wholly into view. Guards that a reveal follows a focus
/// request or a key move, never a press (a crop frame overhanging its canvas panned the view under the press).
#[trial]
fn a_pressed_field_in_part_view_stays_put_and_tab_to_it_reveals_it() {
    let fields: [Cell<(Id, Rect)>; 2] = [Cell::new((Id::NULL, Rect::NOTHING)), Cell::new((Id::NULL, Rect::NOTHING))];
    let view = Cell::new(Rect::NOTHING);
    // The block between the fields, sized after the first frames so the second field crosses the view's bottom edge.
    let gap = Cell::new(VIEW.y / 2.0);
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("panel").show(ui, |ui, cx| {
                view.set(cx.rect);
                for (at, field) in fields.iter().enumerate() {
                    if at == 1 {
                        Block::new(Vec2::new(LINE.x, gap.get())).show(ui);
                    }
                    let out = TextField::new(format!("Field {at}"), Bind::given(String::new())).id_salt(("field", at)).show(ui);
                    if !ui.is_sizing_pass() {
                        // Focus lands on the field's text part.
                        field.set((widget_id(out.response.id, PartKey::new("text")), out.response.rect));
                    }
                }
                Block::new(Vec2::new(LINE.x, VIEW.y)).show(ui);
            });
        });
    };
    let mut frames = Frames::new();
    frames.screen(VIEW + ORIGIN.to_vec2() * 2.0);
    frames.idle(3, &mut show);
    // A field's response rect is clipped to the view, so the fields' full height is the first one's, wholly in view.
    let height = fields[0].get().1.height();
    let (_, second) = fields[1].get();
    gap.set(gap.get() + view.get().bottom() - height / 2.0 - second.top());
    frames.idle(3, &mut show);
    let (second_id, second) = fields[1].get();
    assert!(
        second.top() < view.get().bottom() && second.top() + height > view.get().bottom(),
        "the second field shows in part: {second:?} ({height} tall) in {:?}",
        view.get()
    );
    pointer::click(&mut frames, Pos2::new(second.center().x, (second.top() + view.get().bottom()) / 2.0), &mut show);
    frames.idle(2, &mut show);
    assert_eq!(frames.ctx.memory(|memory| memory.focused()), Some(second_id), "the press focused the field");
    assert!((fields[1].get().1.top() - second.top()).abs() < SAME, "the press moved no content: {:?} then {second:?}", fields[1].get().1);
    request(&frames.ctx, FocusTarget::Id(fields[0].get().0));
    frames.idle(2, &mut show);
    frames.frame(vec![craft_ui::testing::input::key_press(egui::Key::Tab, egui::Modifiers::NONE)], &mut show);
    frames.frame(vec![craft_ui::testing::focus::key_release(egui::Key::Tab, egui::Modifiers::NONE)], &mut show);
    frames.idle(2, &mut show);
    assert_eq!(frames.ctx.memory(|memory| memory.focused()), Some(second_id), "Tab moved focus to the second field");
    let (_, rect) = fields[1].get();
    assert!(
        view.get().contains_rect(rect) && rect.height() > height - SAME,
        "Tab scrolled the whole field into view: {rect:?} ({height} tall) in {:?}",
        view.get()
    );
}

/// A menu opened from a scroll region, below the region's view: the focus entering the menu reveals its row in
/// the menu's own scroll body only, so the region keeps its offset. Guards that a container on its own layer passes no
/// reveal to the scroll region of its opener.
#[trial]
fn a_menu_opened_in_a_scroll_region_leaves_the_region_where_it_is() {
    let top = Rc::new(Cell::new(f32::NAN));
    let seen = Rc::clone(&top);
    let mut fixture = Fixture::new(move |ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("panel").show(ui, |ui, _| {
                seen.set(ui.next_widget_position().y);
                Block::new(Vec2::new(LINE.x, VIEW.y - 1.5 * LINE.y)).show(ui);
                let opener = Button::new("Show").show(ui);
                Menu::new("Main").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
                    for name in ["New", "Save", "Print", "Quit"] {
                        MenuItem::new(name).show(ui);
                    }
                });
                Block::new(Vec2::new(LINE.x, 3.0 * VIEW.y)).show(ui);
            });
        });
    });
    fixture.room(Vec2::splat(3.0 * VIEW.y)).settle();
    let start = top.get();
    let opener = fixture.by_label("Show").expect("the opener");
    fixture.click(&opener).settle();
    assert!(fixture.by_label("Quit").is_some(), "the menu is open");
    assert!((top.get() - start).abs() < SAME, "the region keeps its offset: content top {} from {start}", top.get());
}

/// A field that takes the focus, above a scrolling row whose view its bottom edge touches and whose end it reaches past:
/// the row is no scroll owner of the field, so the reveal that follows the focus moves nothing in it. Guards that a
/// reveal goes to the scroll owner around the component, never to a region beside it (a status bar scrolled to its end
/// when the document above it took the focus in its first pass).
#[trial]
fn a_focus_beside_a_scrolling_row_leaves_the_row_where_it_is() {
    const ROW_VIEW: Vec2 = Vec2::new(120.0, 30.0);
    let field = Cell::new((Id::NULL, Rect::NOTHING));
    let first = Cell::new(Rect::NOTHING);
    let mut show = |ui: &mut Ui| {
        // The field starts inside the row's view and runs past its end.
        let at = Rect::from_min_size(ORIGIN + Vec2::new(ROW_VIEW.x / 2.0, 0.0), Vec2::new(VIEW.x, LINE.y));
        let bottom = in_region(ui, at, |ui| {
            let out = TextField::new("Field", Bind::given(String::new())).id_salt("field").show(ui);
            if !ui.is_sizing_pass() {
                field.set((widget_id(out.response.id, PartKey::new("text")), out.response.rect));
            }
            out.response.rect.bottom()
        });
        let row = Rect::from_min_size(Pos2::new(ORIGIN.x, bottom), ROW_VIEW);
        in_region(ui, row, |ui| {
            craft_ui::layout_components::Row::new().scroll(Scroll::horizontal()).fill_width().id_salt("row").show(ui, |ui, _| {
                for at in 0..10 {
                    let rect = Block::new(Vec2::new(LINE.y * 3.0, LINE.y)).id_salt(("block", at)).show(ui).rect;
                    if at == 0 && !ui.is_sizing_pass() {
                        first.set(rect);
                    }
                }
            });
        });
    };
    let mut frames = Frames::new();
    frames.screen(VIEW + ORIGIN.to_vec2() * 4.0);
    frames.idle(3, &mut show);
    let (id, rect) = field.get();
    let start = first.get();
    assert!(rect.max.x > start.min.x + ROW_VIEW.x, "the field runs past the row's view: {rect:?}");
    request(&frames.ctx, FocusTarget::Id(id));
    frames.idle(3, &mut show);
    assert_eq!(frames.ctx.memory(|memory| memory.focused()), Some(id), "the field took the focus");
    assert!((first.get().min.x - start.min.x).abs() < SAME, "the row kept its offset: {:?} then {start:?}", first.get());
}

#[trial]
fn a_hidden_strip_field_leaves_new_wheel_gestures_to_the_view() {
    wheel_at_strip_field(false, StripWheel::New);
}

#[trial]
fn a_hidden_labelled_strip_field_leaves_new_wheel_gestures_to_the_view() {
    wheel_at_strip_field(true, StripWheel::New);
}

#[trial]
fn a_strip_field_keeps_its_running_wheel_gesture_when_cut() {
    for labelled in [false, true] {
        wheel_at_strip_field(labelled, StripWheel::Running);
    }
}

#[trial]
fn a_focused_strip_field_keeps_the_wheel_when_cut() {
    for labelled in [false, true] {
        wheel_at_strip_field(labelled, StripWheel::Focused);
    }
}

#[trial]
fn a_pointer_scoped_focused_field_leaves_new_wheel_gestures_to_the_strip_view_when_cut() {
    wheel_at_strip_field(true, StripWheel::PointerScoped);
}

#[trial]
fn a_pointer_scoped_focused_field_keeps_its_running_gesture_when_cut() {
    for labelled in [false, true] {
        wheel_at_strip_field(labelled, StripWheel::PointerScopedRunning);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StripWheel {
    New,
    Running,
    Focused,
    PointerScoped,
    PointerScopedRunning,
}

fn wheel_at_strip_field(labelled: bool, gesture: StripWheel) {
    use craft_ui::contract::{FieldLayout, STRIP_FORWARD, SideLabel};
    use craft_ui::runtime::env::{WheelScope, with_env};
    use craft_ui::text::NumberField;

    // A free scope lets an unfocused field take the wheel. The focused ones go by the root's setting alone.
    let scope = if matches!(gesture, StripWheel::New | StripWheel::Running) { WheelScope::Free } else { WheelScope::Plain };

    let state = Rc::new((RefCell::new(Some(50.0)), Cell::new(0.0), Cell::new((Id::NULL, Rect::NOTHING)), Cell::new(VIEW.y / 2.0)));
    let observed = Rc::clone(&state);
    let panel = Id::unique("strip wheel panel");
    let mut fixture = Fixture::new(move |ui| {
        let (value, top, field, gap) = &*observed;
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical().strips())).id(panel).show(ui, |ui, cx| {
                top.set(ui.next_widget_position().y);
                Block::new(Vec2::new(LINE.x, gap.get())).show(ui);
                with_env(
                    ui,
                    |set| set.wheel = Some(scope),
                    |ui| {
                        let mut value = value.borrow_mut();
                        let number = NumberField::new("Amount", Bind::bound(&mut *value));
                        let out = if labelled {
                            cx.labelled(ui, "amount", "Amount".into(), SideLabel::new().layout(FieldLayout::Beside), number)
                        } else {
                            number.show(ui)
                        };
                        if !ui.is_sizing_pass() {
                            field.set((out.edit.response.id, out.edit.response.rect));
                        }
                    },
                );
                Block::new(Vec2::new(LINE.x, VIEW.y)).show(ui);
            });
        });
    });
    let pointer_scoped = matches!(gesture, StripWheel::PointerScoped | StripWheel::PointerScopedRunning);
    fixture.root(RootEnv::default().pointer_scoped_field_wheel(pointer_scoped));
    fixture.room(VIEW + ORIGIN.to_vec2() * 2.0).settle();
    let (value, top, field, gap) = &*state;
    if gesture == StripWheel::Focused || pointer_scoped {
        let id = field.get().0;
        request(fixture.ctx(), FocusTarget::Id(id));
        fixture.settle();
        assert_eq!(fixture.focused_stop().map(|(owner, _)| owner), Some(id), "the field has focus");
    }
    let back = fixture.part_rect(panel, STRIP_FORWARD).expect("the bottom strip");
    let height = field.get().1.height();
    gap.set(gap.get() + back.top() - field.get().1.bottom() - height / 4.0);
    fixture.settle();
    let bounds = field.get().1;
    let at = Pos2::new(bounds.center().x, bounds.bottom() - height / 8.0);
    if gesture == StripWheel::Running || pointer_scoped {
        fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::wheel(-40.0)]);
        assert_ne!(*value.borrow(), Some(50.0), "the visible field takes a new gesture");
    }
    if gesture == StripWheel::PointerScoped {
        fixture.advance(craft_behavior::GESTURE_GAP * 2.0).settle();
    }

    gap.set(gap.get() + height / 2.0);
    fixture.frame(vec![]).frame(vec![]);
    if gesture == StripWheel::PointerScopedRunning {
        let cut = field.get().1;
        assert!(cut.bottom() > back.top() && cut.contains(at), "the pointer {at:?} remains inside the field {cut:?} cut by {back:?}");
    }
    let before = (*value.borrow(), top.get());
    fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::wheel(-40.0)]);
    if matches!(gesture, StripWheel::Running | StripWheel::Focused | StripWheel::PointerScopedRunning) {
        assert_ne!(*value.borrow(), before.0, "the hidden field keeps its active or focused wheel route");
        assert!((top.get() - before.1).abs() < SAME, "the active field keeps the viewport still");
    } else {
        assert_eq!(*value.borrow(), before.0, "the blank area cannot start a field gesture");
        assert!(top.get() < before.1 - SAME, "the wheel moves the outer view over the blank area");
    }
}

#[trial]
fn a_cut_multiline_field_leaves_wheel_scrolling_to_the_strip_view() {
    wheel_at_multiline_strip_field(false, true);
}

#[trial]
fn a_cut_multiline_field_keeps_its_swipe_momentum() {
    wheel_at_multiline_strip_field(true, false);
}

#[trial]
fn late_momentum_over_a_cut_multiline_field_scrolls_the_strip_view() {
    wheel_at_multiline_strip_field(true, true);
}

fn wheel_at_multiline_strip_field(momentum: bool, wait_for_gap: bool) {
    use craft_ui::contract::STRIP_FORWARD;
    use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, TouchPhase};

    let swipe =
        |dy, phase, source| Event::MouseWheel { unit: MouseWheelUnit::Point, delta: Vec2::new(0.0, dy), phase, modifiers: Modifiers::NONE, source };

    let state = Rc::new((Cell::new(0.0), Cell::new(Rect::NOTHING), Cell::new(VIEW.y / 2.0)));
    let observed = Rc::clone(&state);
    let panel = Id::unique("strip text scroll panel");
    let mut fixture = Fixture::new(move |ui| {
        let (top, field, gap) = &*observed;
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical().strips())).id(panel).show(ui, |ui, _| {
                top.set(ui.next_widget_position().y);
                Block::new(Vec2::new(LINE.x, gap.get())).show(ui);
                let text = "A line of text\n".repeat(16);
                let out = TextField::new("Notes", Bind::given(text)).lines(2).max_lines(2).show(ui);
                if !ui.is_sizing_pass() {
                    field.set(out.response.rect);
                }
                Block::new(Vec2::new(LINE.x, VIEW.y)).show(ui);
            });
        });
    });
    fixture.room(VIEW + ORIGIN.to_vec2() * 2.0).settle();
    let (top, field, gap) = &*state;
    let edge = fixture.part_rect(panel, STRIP_FORWARD).expect("the bottom strip").top();
    let height = field.get().height();
    gap.set(gap.get() + edge - field.get().bottom() - height / 4.0);
    fixture.settle();
    let before = top.get();
    let at = Pos2::new(field.get().center().x, field.get().bottom() - height / 8.0);
    fixture.frame(vec![pointer::moved(at)]).frame(vec![swipe(-10.0, TouchPhase::Start, MouseWheelSource::Trackpad)]);
    assert!((top.get() - before).abs() < SAME, "the visible text part takes the new gesture");
    fixture.frame(vec![swipe(0.0, TouchPhase::End, MouseWheelSource::Trackpad)]);

    gap.set(gap.get() + height / 2.0);
    if wait_for_gap {
        fixture.advance(craft_behavior::GESTURE_GAP * 2.0);
    }
    fixture.frame(vec![]).frame(vec![]);
    assert!(field.get().bottom() > edge && at.y < edge && field.get().contains(at), "the stationary pointer still overlaps the cut field");
    let input = if momentum { swipe(-10.0, TouchPhase::Move, MouseWheelSource::Momentum) } else { pointer::wheel(-10.0) };
    fixture.frame(vec![input]);
    if wait_for_gap {
        assert!(top.get() < before - SAME, "the view takes a new gesture where the text part is clipped out");
    } else {
        assert!((top.get() - before).abs() < SAME, "the cut text part retains its swipe momentum and the strip view stays still");
    }
}

#[derive(MemoProps)]
struct MemoWheelField {
    multiline: bool,
}

fn memo_wheel_field(props: &mut MemoWheelField, ui: &mut Ui) -> Rect {
    if props.multiline {
        TextField::new("Notes", Bind::given("A line of text\n".repeat(16))).lines(2).max_lines(2).show(ui).response.rect
    } else {
        craft_ui::text::NumberField::new("Amount", Bind::given(Some(50.0))).show(ui).edit.response.rect
    }
}

fn wheel_at_memo_field_after_clip_change(multiline: bool) {
    use craft_behavior::WheelTaker;
    use craft_ui::runtime::env::{WheelScope, with_env};
    use craft_ui::testing::wheel::{register, take};

    let cut = Cell::new(false);
    let field = Cell::new(Rect::NOTHING);
    let scroll = Cell::new(None);
    let panel = Id::unique("memo wheel panel");
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            register(ui.ctx(), WheelTaker::new(panel, ui.max_rect()).vertical(true).scrolls(true));
            scroll.set(take(ui.ctx(), panel));
            with_env(
                ui,
                |set| set.wheel = Some(WheelScope::Free),
                |ui| {
                    if cut.get() {
                        ui.set_clip_rect(Rect::NOTHING);
                    }
                    let rect = MemoView::new("memo wheel field", MemoWheelField { multiline }, memo_wheel_field).show(ui);
                    field.set(rect.expect("the memo field returns its bounds"));
                },
            );
        });
    };
    let mut frames = Frames::new();
    frames.screen(VIEW + ORIGIN.to_vec2() * 2.0);
    frames.idle(10, &mut show);
    let at = field.get().center();
    cut.set(true);
    frames.frame(vec![], &mut show);
    let runs = last_frame_memo_runs(&frames.ctx);
    let field_run = runs.iter().rfind(|(name, _, _)| name.ends_with("::MemoWheelField"));
    assert_eq!(field_run.map(|(_, _, run)| *run), Some(MemoRun::Ran), "the newly hidden field runs: {runs:?}");
    assert!(field.get().contains(at), "the clipped field stays under the pointer");
    frames.frame(vec![pointer::moved(at), pointer::wheel(-STEP)], &mut show);
    assert!(scroll.get().is_some_and(|delta| delta.y < 0.0), "a newly clipped memoized field leaves the wheel to the enclosing view");
}

#[trial]
fn a_memoized_number_field_loses_positional_wheel_when_its_clip_empties() {
    wheel_at_memo_field_after_clip_change(false);
}

#[trial]
fn a_memoized_multiline_field_loses_positional_wheel_when_its_clip_empties() {
    wheel_at_memo_field_after_clip_change(true);
}

#[trial]
fn hovering_a_short_bottom_strip_scrolls_a_two_axis_body() {
    use craft_ui::contract::{STRIP_FORWARD, scroll_position};

    let panel = Id::unique("short two-axis strip body");
    let content = VIEW * 2.0;
    let height = Rc::new(Cell::new(LINE.y / 2.0));
    let view_height = Rc::clone(&height);
    let mut fixture = Fixture::new(move |ui| {
        let view = Vec2::new(VIEW.x, view_height.get());
        in_region(ui, Rect::from_min_size(ORIGIN, view), |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::both().strips())).id(panel).show(ui, |ui, _| {
                Block::new(content).show(ui);
            });
        });
    });
    fixture.room(VIEW + ORIGIN.to_vec2() * 2.0).settle();
    let strip = fixture.part_rect(panel, STRIP_FORWARD).expect("the bottom strip");
    let at = strip.left_center() + Vec2::new(strip.width() / 4.0, 0.0);
    let before = scroll_position(fixture.ctx(), panel);
    fixture.frame(vec![pointer::moved(at)]).idle(2);
    let after = scroll_position(fixture.ctx(), panel);
    assert!(after.y > before.y, "hovering in the bottom strip scrolls the body down: {before:?} -> {after:?}");
    let horizontal_track = PartKey::new("body_scroll_x");
    assert!(fixture.part_rect(panel, horizontal_track).is_none(), "the strip has no invisible track");

    height.set(content.y + LINE.y);
    fixture.room(Vec2::new(VIEW.x, height.get()) + ORIGIN.to_vec2() * 2.0).frame(vec![pointer::gone()]).settle();
    assert!(fixture.part_rect(panel, STRIP_FORWARD).is_none(), "the taller view has room for the content");
    let track = fixture.part_rect(panel, horizontal_track).expect("the horizontal track is available when there are no strips");
    let at = track.center() + Vec2::new(track.width() / 4.0, 0.0);
    fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::press(at)]).frame(vec![pointer::release(at)]);
    assert!(scroll_position(fixture.ctx(), panel).x > after.x, "the horizontal track scrolls when it is visible");
}
