//! A menu taller than its room: it stays inside the room at the width of its rows, scrolls by the strips above and
//! below its rows and by the wheel, and reopens at its first row; one that fits shows no strips. A menu asked for a
//! scroll bar shows one beside its rows instead, which its submenus follow and leave uncovered. A submenu closes when
//! its row scrolls out of the menu's view. A tall submenu of a low row opens upward. A context menu that fits on neither side of the pointer, or of the control a key asked it
//! for, but fits the window covers its anchor instead of scrolling; a menu a control opened hangs below it, or above
//! it where only that side fits, or slides over it where neither fits, and then a click without a drag runs no row; a
//! tooltip at the pointer never covers the pointer.

use craft_behavior::PartKey;
use craft_host::target::Os;
use craft_i18n::Direction;
use craft_ui::buttons::Button;
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{Bind, Entry, Props as _, Role, STRIP_BACK, STRIP_FORWARD, Show as _, ShowContainer as _, TooltipAt, TooltipSpec, Trigger};
use craft_ui::menu::bar::{MenuBar, MenuTitle};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::pickers::Select;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Id, Key, Modifiers, Rect, Vec2};
use std::cell::Cell;
use std::rc::Rc;

const ROWS: usize = 40;

fn row(at: usize) -> String {
    format!("Row {at}")
}

/// A menu of `ROWS` rows opened from a button, in a window `height` tall (at least the fixture's 600), with the
/// menu's id.
fn long_menu(height: f32) -> (Fixture, Rc<Cell<Option<Id>>>) {
    let menu = Rc::new(Cell::new(None));
    let seen = Rc::clone(&menu);
    let mut fixture = Fixture::new(move |ui| {
        let opener = Button::new("Open").show(ui);
        let shown = Menu::new("Long").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            for at in 0..ROWS {
                MenuItem::new(row(at)).show(ui);
            }
        });
        seen.set(Some(shown.output.response.id));
    });
    fixture.room(Vec2::new(600.0, height)).settle();
    let opener = fixture.by_label("Open").expect("the opener");
    fixture.click(&opener).settle();
    (fixture, menu)
}

fn strips(fixture: &Fixture, menu: Id) -> Option<(Rect, Rect)> {
    fixture.part_rect(menu, STRIP_BACK).zip(fixture.part_rect(menu, STRIP_FORWARD))
}

/// Whether the row `at` is shown whole between the strips.
fn in_view(fixture: &Fixture, menu: Id, at: usize) -> bool {
    let Some((back, forward)) = strips(fixture, menu) else { return false };
    let view = Rect::from_min_max(egui::pos2(back.min.x, back.max.y), egui::pos2(forward.max.x, forward.min.y)).expand(0.5);
    fixture.by_label(&row(at)).is_some_and(|row| view.contains_rect(row.rect))
}

fn menu_rect(fixture: &Fixture) -> Rect {
    fixture.by_role(Role::MENU).first().expect("the menu is open").rect
}

/// The clock a frame resting on a strip moves on beyond its own: a strip scrolls by the pass's elapsed time, taken up
/// to a tenth of a second, so each frame takes the longest step a strip takes.
const STRIP_STEP: f64 = 0.1;

/// Runs frames until `done` holds, at most `frames` of them; whether it held.
fn until(fixture: &mut Fixture, frames: usize, events: impl Fn() -> Vec<egui::Event>, done: impl Fn(&Fixture) -> bool) -> bool {
    until_stepped(fixture, frames, 0.0, events, done)
}

/// [`until`] with the clock moved on by `step` before each frame, beyond the frame's own.
fn until_stepped(fixture: &mut Fixture, frames: usize, step: f64, events: impl Fn() -> Vec<egui::Event>, done: impl Fn(&Fixture) -> bool) -> bool {
    for _ in 0..frames {
        if done(fixture) {
            return true;
        }
        fixture.advance(step).frame(events());
    }
    done(fixture)
}

#[trial]
fn a_menu_taller_than_its_room_scrolls_by_its_strips_and_the_wheel_at_the_width_of_its_rows() {
    let (tall, _) = long_menu(2000.0);
    let width = menu_rect(&tall).width();
    let (mut fixture, menu) = long_menu(600.0);
    let menu = menu.get().expect("the menu's id");
    let (back, forward) = strips(&fixture, menu).expect("an overflowing menu shows its strips");
    let room = fixture.ctx().content_rect();
    let rect = menu_rect(&fixture);
    assert!(room.contains_rect(rect), "the menu {rect:?} stays inside the window {room:?}");
    assert!(back.max.y <= forward.min.y && rect.contains_rect(back) && rect.contains_rect(forward));
    assert!((rect.width() - width).abs() < 0.5, "the strips do not widen the menu: {} for rows {width} wide", rect.width());
    assert!(in_view(&fixture, menu, 0) && !in_view(&fixture, menu, ROWS - 1));

    let rest_on = |at: Rect| move || vec![pointer::moved(at.center())];
    assert!(
        until_stepped(&mut fixture, 400, STRIP_STEP, rest_on(forward), |f| in_view(f, menu, ROWS - 1)),
        "resting on the lower strip reaches the last row"
    );
    assert!(!in_view(&fixture, menu, 0));
    assert!(until_stepped(&mut fixture, 400, STRIP_STEP, rest_on(back), |f| in_view(f, menu, 0)), "resting on the upper strip reaches the first row");

    let middle = Rect::from_min_max(back.center(), forward.center()).center();
    assert!(
        until(&mut fixture, 200, || vec![pointer::moved(middle), pointer::wheel(-240.0)], |f| in_view(f, menu, ROWS - 1)),
        "the wheel reaches the last row"
    );
    assert!((menu_rect(&fixture).width() - width).abs() < 0.5, "scrolling keeps the width");

    // Closed at its end, the menu opens again at its first row.
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    let opener = fixture.by_label("Open").expect("the opener");
    fixture.click(&opener).settle();
    assert!(in_view(&fixture, menu, 0), "a reopened menu starts at its first row");
}

/// Production 9c090c4, b6107c1 (F8): the row the keyboard moves to in a menu taller than its room scrolls into the
/// menu's view, past the strips: End shows the last row, Home the first again. The pointer rests away from the menu,
/// so no strip scrolls under it.
#[trial]
fn the_keyboard_scrolls_the_focused_row_of_a_tall_menu_into_its_view() {
    let (mut fixture, menu) = long_menu(600.0);
    let menu = menu.get().expect("the menu's id");
    let away = egui::pos2(fixture.ctx().content_rect().right() - 10.0, fixture.ctx().content_rect().center().y);
    fixture.frame(vec![pointer::moved(away)]).settle();
    fixture.key(Key::End, Modifiers::NONE).settle();
    assert!(in_view(&fixture, menu, ROWS - 1) && !in_view(&fixture, menu, 0), "End shows the last row");
    fixture.key(Key::Home, Modifiers::NONE).settle();
    assert!(in_view(&fixture, menu, 0) && !in_view(&fixture, menu, ROWS - 1), "Home shows the first row again");
}

#[trial]
fn menu_scroll_strips_only_show_whole_rows() {
    let mut clipped_rows = 0;
    for height in [600.0, 608.0, 616.0, 624.0] {
        let (mut fixture, menu) = long_menu(height);
        let menu = menu.get().expect("the menu's id");
        let (back, forward) = strips(&fixture, menu).expect("the menu overflows");
        for last in [false, true] {
            let painted = fixture.frame_clipped_shapes();
            let view = Rect::from_min_max(back.left_bottom(), forward.right_top()).expand(0.5);
            for at in 0..ROWS {
                let label = row(at);
                let Some(target) = fixture.by_label(&label) else { continue };
                if view.intersects(target.rect) && !view.contains_rect(target.rect) {
                    clipped_rows += 1;
                    assert!(
                        !painted.iter().any(|(clip, shape)| {
                            clip.is_positive()
                                && clip.intersects(shape.visual_bounding_rect())
                                && matches!(shape, egui::Shape::Text(text) if text.galley.job.text == label)
                        }),
                        "{label} paints across a scroll strip at window height {height}, last row {last}"
                    );
                }
            }
            if !last {
                assert!(
                    until_stepped(&mut fixture, 400, STRIP_STEP, || vec![pointer::moved(forward.center())], |f| in_view(f, menu, ROWS - 1)),
                    "the lower strip reaches the last row"
                );
            }
        }
    }
    assert!(clipped_rows > 0, "the fixture puts at least one row across a strip boundary");
}

/// The scroll bar of a menu along its rows.
const BAR: PartKey = PartKey::new("body_scroll_y");

/// What [`bar_menu`] shows: the fixture, the menu's id, its submenu's id while one shows, and how many rows ran.
struct BarMenu {
    fixture: Fixture,
    menu: Id,
    submenu: Rc<Cell<Option<Id>>>,
    ran: Rc<Cell<usize>>,
}

impl BarMenu {
    fn bar(&self) -> Option<Rect> {
        self.fixture.part_rect(self.menu, BAR)
    }

    fn row(&self, at: usize) -> Rect {
        self.fixture.by_label(&row(at)).expect("the row").rect
    }

    /// Whether the row `at` is shown whole beside the bar.
    fn shows(&self, at: usize) -> bool {
        let (view, row) = (self.bar().expect("the menu shows its bar").expand(0.5), self.row(at));
        view.top() <= row.top() && row.bottom() <= view.bottom()
    }
}

/// An open menu with a scroll bar in a window `height` tall, reading in `direction`: `ROWS` rows, the second of which
/// opens a submenu of `ROWS` rows.
fn bar_menu(height: f32, direction: Direction) -> BarMenu {
    let (menu, submenu, ran) = (Rc::new(Cell::new(None)), Rc::new(Cell::new(None)), Rc::new(Cell::new(0)));
    let (seen, inner, count) = (Rc::clone(&menu), Rc::clone(&submenu), Rc::clone(&ran));
    let mut fixture = Fixture::new(move |ui| {
        let opener = Button::new("Open").show(ui);
        let shown = Menu::new("Long").scroll_bar(true).opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            for at in 0..ROWS {
                if at == 1 {
                    let more = Menu::submenu_row(ui, row(at), |ui, _| {
                        for at in 0..ROWS {
                            MenuItem::new(format!("Inside {at}")).show(ui);
                        }
                    });
                    inner.set(Some(more.response.id.with("submenu")));
                } else if MenuItem::new(row(at)).show(ui).ran {
                    count.set(count.get() + 1);
                }
            }
        });
        seen.set(Some(shown.output.response.id));
    });
    fixture.direction(direction).room(Vec2::new(600.0, height)).settle();
    let opener = fixture.by_label("Open").expect("the opener");
    fixture.click(&opener).settle();
    let menu = menu.get().expect("the menu's id");
    BarMenu { fixture, menu, submenu, ran }
}

#[trial]
fn a_menu_with_a_scroll_bar_scrolls_by_the_bar_the_wheel_and_the_keys_and_shows_no_strips() {
    let mut shown = bar_menu(600.0, Direction::Ltr);
    let bar = shown.bar().expect("an overflowing menu shows its bar");
    assert!(strips(&shown.fixture, shown.menu).is_none(), "the bar takes the place of the strips");
    let rect = menu_rect(&shown.fixture);
    assert!(shown.fixture.ctx().content_rect().contains_rect(rect) && rect.contains_rect(bar), "{bar:?} in {rect:?}");
    assert!(shown.row(0).right() <= bar.left() + 0.5, "the bar covers no row: {bar:?} beside {:?}", shown.row(0));
    assert!(shown.shows(0) && !shown.shows(ROWS - 1));

    // The drag starts on the thumb and ends over the last row.
    let from = bar.center_top() + egui::vec2(0.0, 6.0);
    shown.fixture.frame(vec![pointer::moved(from)]).frame(vec![pointer::press(from)]);
    shown.fixture.frame(vec![pointer::moved(bar.center_bottom())]).settle();
    let over = shown.row(ROWS - 1).center();
    shown.fixture.frame(vec![pointer::moved(over)]).settle();
    assert!(shown.shows(ROWS - 1) && !shown.shows(0), "dragging the bar down reaches the last row");
    assert!(shown.row(ROWS - 1).contains(over), "the pointer is over the last row");
    shown.fixture.frame(vec![pointer::release(over)]).settle();
    assert_eq!(shown.ran.get(), 0, "the release of the bar over a row runs no row");
    assert!(!shown.fixture.by_role(Role::MENU).is_empty(), "the menu stays open after the drag");

    for _ in 0..200 {
        if shown.shows(0) {
            break;
        }
        shown.fixture.frame(vec![pointer::moved(rect.center()), pointer::wheel(240.0)]);
    }
    assert!(shown.shows(0), "the wheel reaches the first row");

    shown.fixture.key(Key::End, Modifiers::NONE).settle();
    assert!(shown.shows(ROWS - 1), "End shows the last row");
}

#[trial]
fn a_menu_with_a_scroll_bar_that_fits_shows_no_bar_and_keeps_the_width_of_its_rows() {
    let fits = bar_menu(2000.0, Direction::Ltr);
    assert!(fits.bar().is_none() && strips(&fits.fixture, fits.menu).is_none());
    let (rect, first) = (menu_rect(&fits.fixture), fits.row(0));
    assert!(((first.left() - rect.left()) - (rect.right() - first.right())).abs() < 0.5, "no lane beside the rows: {first:?} in {rect:?}");
}

#[trial]
fn a_menu_whose_scroll_bar_is_turned_off_again_shows_its_strips() {
    let menu = Rc::new(Cell::new(None));
    let seen = Rc::clone(&menu);
    let mut fixture = Fixture::new(move |ui| {
        let opener = Button::new("Open").show(ui);
        let shown = Menu::new("Long").scroll_bar(true).scroll_bar(false).opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            for at in 0..ROWS {
                MenuItem::new(row(at)).show(ui);
            }
        });
        seen.set(Some(shown.output.response.id));
    });
    fixture.settle();
    let opener = fixture.by_label("Open").expect("the opener");
    fixture.click(&opener).settle();
    let menu = menu.get().expect("the menu's id");
    assert!(strips(&fixture, menu).is_some() && fixture.part_rect(menu, BAR).is_none());
}

#[trial]
fn a_submenu_follows_the_scroll_bar_of_its_menu_and_leaves_that_bar_uncovered() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let mut shown = bar_menu(600.0, direction);
        let bar = shown.bar().expect("the menu shows its bar");
        let more = shown.row(1).center();
        shown.fixture.frame(vec![pointer::moved(more)]).idle(1);
        let inside = shown.fixture.by_label("Inside 0").expect("the submenu is open").rect;
        assert!(!inside.x_range().contains(bar.center().x), "the submenu's rows {inside:?} leave the bar {bar:?} uncovered ({direction:?})");
        let submenu = shown.submenu.get().expect("the submenu's id");
        let inner = shown.fixture.part_rect(submenu, BAR).expect("the submenu shows a bar too");
        assert!(strips(&shown.fixture, submenu).is_none());
        assert!(!inner.intersects(bar), "{inner:?} and {bar:?} ({direction:?})");
        let menus = shown.fixture.by_role(Role::MENU);
        let layer = menus.iter().find(|menu| menu.rect.contains_rect(inside)).expect("the submenu's node").rect;
        assert!(!layer.shrink(0.5).intersects(bar), "the submenu {layer:?} leaves the bar {bar:?} uncovered ({direction:?})");
    }
}

fn long_menu_with_submenu() -> (Fixture, Id) {
    let menu = Rc::new(Cell::new(None));
    let seen = Rc::clone(&menu);
    let mut fixture = Fixture::new(move |ui| {
        let opener = Button::new("Open").show(ui);
        let shown = Menu::new("Long").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            MenuItem::new(row(0)).show(ui);
            Menu::submenu_row(ui, "More", |ui, _| {
                MenuItem::new("Inside").show(ui);
            });
            for at in 2..ROWS {
                MenuItem::new(row(at)).show(ui);
            }
        });
        seen.set(Some(shown.output.response.id));
    });
    fixture.room(Vec2::new(600.0, 600.0)).settle();
    let opener = fixture.by_label("Open").expect("the opener");
    fixture.click(&opener).settle();
    let menu = menu.get().expect("the menu's id");
    (fixture, menu)
}

#[trial]
fn a_submenu_scrolling_under_a_still_pointer_waits_for_the_pointer_to_move() {
    let (mut fixture, _) = long_menu_with_submenu();
    let first = fixture.by_label(&row(0)).expect("first row").center();
    let more = fixture.by_label("More").expect("submenu row").center();
    fixture.frame(vec![pointer::moved(first)]).settle();
    fixture.frame(vec![pointer::wheel(first.y - more.y)]).settle();
    let scrolled = fixture.by_label("More").expect("the submenu row scrolled into place");
    assert!(scrolled.rect.contains(first), "the wheel moved the submenu row under the pointer");
    assert!(fixture.by_label("Inside").is_none(), "scrolling past a submenu must not open it");
    fixture.frame(vec![pointer::moved(first + egui::vec2(1.0, 0.0))]).settle();
    assert!(fixture.by_label("Inside").is_some(), "moving on the row opens it");
}

#[trial]
fn a_submenu_closes_when_its_row_scrolls_out_of_the_menus_view() {
    let (mut fixture, menu) = long_menu_with_submenu();
    let more = fixture.by_label("More").expect("the menu is open").center();
    fixture.frame(vec![pointer::moved(more)]).idle(1);
    assert!(fixture.by_label("Inside").is_some(), "premise: the submenu is open");
    let (back, forward) = strips(&fixture, menu).expect("an overflowing menu shows its strips");

    // The pointer leaves the row for the lower strip, which scrolls the menu until the row lies above the view.
    let scrolled_out = |f: &Fixture| f.by_label("More").is_some_and(|row| row.rect.max.y <= back.max.y);
    fixture.frame(vec![pointer::moved(forward.center())]);
    assert!(!scrolled_out(&fixture) && fixture.by_label("Inside").is_some(), "premise: the submenu stays open while its row shows");
    assert!(
        until_stepped(&mut fixture, 400, STRIP_STEP, || vec![pointer::moved(forward.center())], scrolled_out),
        "premise: resting on the lower strip scrolls the row out of view"
    );
    fixture.frame(vec![]).idle(1);
    assert!(fixture.by_label("Inside").is_none(), "the submenu of a row the menu no longer shows closes");
}

#[trial]
fn a_programmatically_opened_context_menu_closes_when_its_opener_scrolls_under_the_pointer_outside_the_view() {
    use crate::overlay::kit::{Leaf, Seen};
    use std::cell::RefCell;

    let offset = Rc::new(Cell::new(0.0_f32));
    let wanted = Rc::new(Cell::new(false));
    let target = Rc::new(Cell::new(Rect::NOTHING));
    let visible = Rc::new(Cell::new(false));
    let seen = RefCell::new(Seen::default());
    let (scroll, open, rect, shown) = (offset.clone(), wanted.clone(), target.clone(), visible.clone());
    let mut fixture = Fixture::new(move |ui| {
        ui.add_space(200.0);
        let opening = open.replace(false);
        let view = egui::ScrollArea::vertical().max_height(100.0).vertical_scroll_offset(scroll.get()).show(ui, |ui| {
            let opener = Leaf::new(&seen, Vec2::new(80.0, 20.0)).id_salt("target").open_popup(opening).show(ui);
            ui.add_space(1000.0);
            opener
        });
        let opener = view.inner;
        rect.set(opener.rect);
        shown.set(opener.interact_rect.is_positive());
        Menu::context("Target menu", &opener).show(ui, |ui, _| {
            MenuItem::new("Inside").show(ui);
        });
    });
    fixture.settle();
    let at = target.get().center() - Vec2::new(0.0, 60.0);
    fixture.frame(vec![pointer::moved(at)]);
    wanted.set(true);
    fixture.settle();
    assert!(visible.get() && fixture.by_label("Inside").is_some(), "the programmatic open shows the menu beside the visible target");
    offset.set(60.0);
    fixture.settle();
    assert!(!visible.get() && target.get().contains(at), "the hidden target moved beneath the stationary pointer");
    assert!(fixture.by_label("Inside").is_none(), "the response-anchored menu closes when its target leaves the view");
}

#[trial]
fn a_menu_that_fits_shows_no_strips_and_hugs_its_rows() {
    let (fixture, menu) = long_menu(2000.0);
    let menu = menu.get().expect("the menu's id");
    assert!(strips(&fixture, menu).is_none());
    let rect = menu_rect(&fixture);
    let (first, last) = (fixture.by_label(&row(0)).expect("the first row").rect, fixture.by_label(&row(ROWS - 1)).expect("the last row").rect);
    assert!(((first.top() - rect.top()) - (rect.bottom() - last.bottom())).abs() < 0.5, "as tall as its rows: {rect:?}, rows {first:?} to {last:?}");
}

/// A context menu of `rows` rows on a target `top` down the fixture's 800 x 600 window, right-clicked at the target's
/// centre: the fixture, the menu's id and the pointer.
fn context_menu(top: f32, rows: usize) -> (Fixture, Id, egui::Pos2) {
    let menu = Rc::new(Cell::new(None));
    let seen = Rc::clone(&menu);
    let mut fixture = Fixture::new(move |ui| {
        ui.add_space(top);
        let target = Button::new("Target").show(ui);
        let shown = Menu::context("Target menu", &target).show(ui, |ui, _| {
            for at in 0..rows {
                MenuItem::new(row(at)).show(ui);
            }
        });
        seen.set(Some(shown.output.response.id));
    });
    fixture.settle();
    let at = fixture.by_label("Target").expect("the target").center();
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]);
    fixture.settle();
    (fixture, menu.get().expect("the menu's id"), at)
}

#[trial]
fn a_context_menu_too_tall_for_either_side_of_the_pointer_covers_it_and_shows_every_row_without_strips() {
    let rows = 18;
    let (fixture, menu, at) = context_menu(290.0, rows);
    let room = fixture.ctx().content_rect();
    let rect = menu_rect(&fixture);
    assert!(strips(&fixture, menu).is_none(), "the menu {rect:?} fits the window {room:?}: no strips");
    let (first, last) = (fixture.by_label(&row(0)).expect("the first row").rect, fixture.by_label(&row(rows - 1)).expect("the last row").rect);
    let tall = last.bottom() - first.top();
    assert!(tall > at.y - room.top() && tall > room.bottom() - at.y, "the rows ({tall}) fit on neither side of the pointer at {at:?}");
    assert!(room.contains_rect(rect), "the menu {rect:?} stays inside the window {room:?}");
    assert!(rect.contains_rect(first) && rect.contains_rect(last), "every row shows: {first:?} to {last:?} in {rect:?}");
}

/// The same menu asked for with Shift+F10 on the focused target: it hangs from the target's rect, which it covers.
#[trial]
fn a_context_menu_a_key_asked_for_covers_its_target_when_it_fits_neither_side() {
    let rows = 18;
    let (mut fixture, menu, _) = context_menu(290.0, rows);
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(fixture.by_role(Role::MENU).is_empty(), "Escape closes the menu the pointer opened");
    let target = fixture.by_label("Target").expect("the target").rect;
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::F10, Modifiers::SHIFT).settle();
    let room = fixture.ctx().content_rect();
    let rect = menu_rect(&fixture);
    assert!(strips(&fixture, menu).is_none(), "the menu {rect:?} fits the window {room:?}: no strips");
    let (first, last) = (fixture.by_label(&row(0)).expect("the first row").rect, fixture.by_label(&row(rows - 1)).expect("the last row").rect);
    assert!(rect.contains_rect(first) && rect.contains_rect(last), "every row shows: {first:?} to {last:?} in {rect:?}");
    assert!(rect.intersects(target), "the menu {rect:?} covers its target {target:?}");
}

/// A menu of `rows` rows opened by clicking a button `top` down the fixture's 800 x 600 window: the fixture, the menu's
/// id and the button's rect.
fn control_menu(top: f32, rows: usize) -> (Fixture, Id, Rect) {
    let menu = Rc::new(Cell::new(None));
    let seen = Rc::clone(&menu);
    let mut fixture = Fixture::new(move |ui| {
        ui.add_space(top);
        let opener = Button::new("Open").show(ui);
        let shown = Menu::new("Control menu").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            for at in 0..rows {
                MenuItem::new(row(at)).show(ui);
            }
        });
        seen.set(Some(shown.output.response.id));
    });
    fixture.settle();
    let opener = fixture.by_label("Open").expect("the opener");
    fixture.click(&opener).settle();
    (fixture, menu.get().expect("the menu's id"), opener.rect)
}

/// The first and last rows' rects.
fn ends(fixture: &Fixture, rows: usize) -> (Rect, Rect) {
    (fixture.by_label(&row(0)).expect("the first row").rect, fixture.by_label(&row(rows - 1)).expect("the last row").rect)
}

#[trial]
fn a_control_menu_that_fits_below_its_opener_hangs_below_it() {
    let (fixture, menu, opener) = control_menu(0.0, 8);
    let rect = menu_rect(&fixture);
    assert!(strips(&fixture, menu).is_none() && rect.top() >= opener.bottom() - 0.5, "the menu {rect:?} hangs below {opener:?}");
}

#[trial]
fn a_control_menu_that_fits_only_above_its_opener_opens_above_it() {
    let (fixture, menu, opener) = control_menu(520.0, 8);
    let rect = menu_rect(&fixture);
    let (first, last) = ends(&fixture, 8);
    let room = fixture.ctx().content_rect();
    assert!(room.bottom() - opener.bottom() < last.bottom() - first.top(), "the rows do not fit below {opener:?}");
    assert!(strips(&fixture, menu).is_none() && rect.bottom() <= opener.top() + 0.5, "the menu {rect:?} opens above {opener:?}");
}

#[trial]
fn a_control_menu_taller_than_the_window_stays_inside_it_and_scrolls() {
    let (fixture, menu, opener) = control_menu(290.0, ROWS);
    let room = fixture.ctx().content_rect();
    let rect = menu_rect(&fixture);
    assert!(room.contains_rect(rect), "the menu {rect:?} stays inside the window {room:?}");
    assert!(strips(&fixture, menu).is_some() && !in_view(&fixture, menu, ROWS - 1), "the menu {rect:?} over {opener:?} scrolls to its last row");
}

#[trial]
fn a_control_menu_that_fits_neither_side_but_the_window_slides_over_its_opener_and_shows_every_row() {
    let rows = 18;
    let (fixture, menu, opener) = control_menu(290.0, rows);
    let room = fixture.ctx().content_rect();
    let rect = menu_rect(&fixture);
    let (first, last) = ends(&fixture, rows);
    let tall = last.bottom() - first.top();
    assert!(tall > opener.top() - room.top() && tall > room.bottom() - opener.bottom(), "the rows ({tall}) fit on neither side of {opener:?}");
    assert!(strips(&fixture, menu).is_none(), "the menu {rect:?} fits the window {room:?}: no strips");
    assert!(room.contains_rect(rect) && rect.contains_rect(first) && rect.contains_rect(last), "every row shows inside the window: {rect:?}");
    assert!(rect.intersects(opener), "the menu {rect:?} slides over its opener {opener:?}");
}

/// A menu of 18 rows that slides over the button opening it, `290` down the window, counting the rows it runs: the
/// fixture, the count and the button's centre. Nothing is open yet.
fn sliding_menu() -> (Fixture, Rc<Cell<usize>>, egui::Pos2) {
    let ran = Rc::new(Cell::new(0));
    let count = Rc::clone(&ran);
    let mut fixture = Fixture::new(move |ui| {
        ui.add_space(290.0);
        let opener = Button::new("Open").show(ui);
        Menu::new("Control menu").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            for at in 0..18 {
                if MenuItem::new(row(at)).show(ui).ran {
                    count.set(count.get() + 1);
                }
            }
        });
    });
    fixture.settle();
    let at = fixture.by_label("Open").expect("the opener").center();
    fixture.frame(vec![pointer::moved(at)]);
    (fixture, ran, at)
}

/// The press opens the menu over its opener, so its release lands on a row: a click that did not move picks nothing.
#[trial]
fn a_plain_click_on_an_opener_whose_menu_slides_over_it_runs_no_row() {
    let (mut fixture, ran, at) = sliding_menu();
    fixture.frame(vec![pointer::press(at)]).settle();
    let under = fixture.by_role(Role::MENU_ITEM).into_iter().find(|item| item.rect.contains(at)).map(|item| item.rect);
    assert!(under.is_some(), "the menu slid over the pointer at {at:?}, so the release lands on a row");
    fixture.frame(vec![pointer::release(at)]).settle();
    assert_eq!(ran.get(), 0, "the release of a click that did not move runs no row");
    assert!(!fixture.by_role(Role::MENU).is_empty(), "the menu stays open after the click");
}

/// Press on the opener, drag to a row and release there: the row runs, wherever the menu was placed.
#[trial]
fn press_drag_release_from_an_opener_whose_menu_slides_over_it_runs_the_row() {
    let (mut fixture, ran, at) = sliding_menu();
    fixture.frame(vec![pointer::press(at)]).settle();
    let target = fixture.by_label(&row(2)).expect("the third row").center();
    assert!(target.distance(at) > 20.0, "the third row {target:?} lies away from the press at {at:?}");
    fixture.frame(vec![pointer::moved(target)]).settle();
    fixture.frame(vec![pointer::release(target)]).settle();
    assert_eq!(ran.get(), 1, "the release after the drag runs the row under it");
    assert!(fixture.by_role(Role::MENU).is_empty(), "the pick closes the menu");
}

/// A tooltip at the pointer too tall for either side of it stays off the pointer: it opens on its preferred side,
/// below, where the room is larger, and does not slide up over the pointer as a menu does.
#[trial]
fn a_tooltip_at_the_pointer_too_tall_for_either_side_does_not_cover_the_pointer() {
    let text = (0..40).map(|line| format!("Line {line}")).collect::<Vec<_>>().join("\n");
    let mut fixture = Fixture::new(move |ui| {
        ui.add_space(200.0);
        Button::new("Target").tooltip(TooltipSpec::new(text.clone()).at(TooltipAt::Pointer)).show(ui);
    });
    fixture.settle();
    let at = fixture.by_label("Target").expect("the target").center();
    fixture.frame(vec![pointer::moved(at)]);
    fixture.advance(DELAY);
    fixture.settle();
    let tips = fixture.by_role(Role::TOOLTIP);
    let tip = tips.first().expect("the tooltip shows").rect;
    let room = fixture.ctx().content_rect();
    let lines = fixture.texts().iter().filter(|run| run.text.starts_with("Line ")).fold(Rect::NOTHING, |all, run| all.union(run.rect));
    assert!(lines.height() > at.y - room.top() && lines.height() > room.bottom() - at.y, "the text ({lines:?}) fits on neither side of {at:?}");
    assert!(tip.top() >= at.y, "the tooltip {tip:?} opens below the pointer at {at:?} and does not cover it");
}

/// A menu of `above` rows over a submenu row whose submenu has `rows` rows, in the fixture's 800 x 600 window.
fn low_submenu(above: usize, rows: usize) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        let opener = Button::new("Open").show(ui);
        Menu::new("Main").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            for at in 0..above {
                MenuItem::new(row(at)).show(ui);
            }
            Menu::submenu_row(ui, "More", |ui, _| {
                for at in 0..rows {
                    MenuItem::new(format!("Sub {at}")).show(ui);
                }
            });
        });
    });
    fixture.settle();
    let opener = fixture.by_label("Open").expect("the opener");
    fixture.click(&opener).settle();
    let more = fixture.by_label("More").expect("the submenu row").center();
    fixture.frame(vec![pointer::moved(more)]).settle();
    fixture
}

#[trial]
fn a_tall_submenu_of_a_low_row_opens_upward() {
    let fixture = low_submenu(18, 8);
    let more = fixture.by_label("More").expect("the submenu row").rect;
    let (first, last) = (fixture.by_label("Sub 0").expect("the submenu is open").rect, fixture.by_label("Sub 7").expect("its last row").rect);
    let room = fixture.ctx().content_rect();
    assert!(more.top() + (last.bottom() - first.top()) > room.bottom(), "the submenu does not fit below its row");
    assert!(first.top() < more.top(), "the submenu opens upward: {first:?} over {more:?}");
    assert!((last.bottom() - more.bottom()).abs() < 0.5, "its last row is level with the submenu row: {last:?} and {more:?}");
}

#[trial]
fn a_menu_bar_menu_taller_than_the_window_stays_inside_and_the_wheel_reaches_its_last_row() {
    let mut fixture = Fixture::new(|ui| {
        let titles = vec![MenuTitle::new("&File", |ui| {
            for at in 0..ROWS {
                MenuItem::new(row(at)).show(ui);
            }
        })];
        MenuBar::new("Main menu", titles).show(ui);
    });
    // The in-window menu bar and its Alt, F10 and letter keys are PC behaviour: a Mac app's menu bar is native.
    fixture.os(Os::Linux);
    fixture.settle();
    let file = fixture.by_label("File").expect("the File title");
    fixture.click(&file).settle();
    let room = fixture.ctx().content_rect();
    let rect = menu_rect(&fixture);
    assert!(room.contains_rect(rect) && rect.top() >= file.rect.bottom(), "the menu {rect:?} hangs inside the window {room:?}");
    let last = |f: &Fixture| f.by_label(&row(ROWS - 1)).is_some_and(|last| rect.contains_rect(last.rect));
    assert!(!last(&fixture));
    assert!(until(&mut fixture, 200, || vec![pointer::moved(rect.center()), pointer::wheel(-60.0)], last), "the wheel reaches the last row");
}

#[trial]
fn no_menu_or_submenu_of_a_menu_bar_covers_the_bar() {
    let mut fixture = Fixture::new(|ui| {
        let titles = vec![MenuTitle::new("&File", |ui| {
            for at in 0..8 {
                MenuItem::new(row(at)).show(ui);
            }
            Menu::submenu_row(ui, "More", |ui, _| {
                for at in 0..ROWS {
                    MenuItem::new(format!("Sub {at}")).show(ui);
                }
            });
        })];
        MenuBar::new("Main menu", titles).show(ui);
    });
    fixture.os(Os::Linux);
    fixture.settle();
    let file = fixture.by_label("File").expect("the File title");
    fixture.click(&file).settle();
    let more = fixture.by_label("More").expect("the submenu row").center();
    fixture.frame(vec![pointer::moved(more)]).settle();
    assert!(fixture.by_label("Sub 0").is_some(), "the submenu is open");
    let room = fixture.ctx().content_rect();
    let menus = fixture.by_role(Role::MENU);
    assert!(menus.len() >= 2, "the menu and its submenu: {menus:?}");
    for menu in menus {
        assert!(menu.rect.top() >= file.rect.bottom() - 0.5, "{:?} covers the bar ending at {}", menu.rect, file.rect.bottom());
        assert!(room.contains_rect(menu.rect), "{:?} stays inside the window {room:?}", menu.rect);
    }
}

/// A bar's File menu of `ROWS` rows with a submenu row among the last ones, opened and wheeled to its end.
fn scrolled_bar_menu() -> (Fixture, Rect) {
    let mut fixture = Fixture::new(|ui| {
        let titles = vec![MenuTitle::new("&File", |ui| {
            for at in 0..ROWS {
                MenuItem::new(row(at)).show(ui);
                if at == ROWS - 3 {
                    Menu::submenu_row(ui, "Recent", |ui, _| {
                        MenuItem::new("Report.txt").show(ui);
                    });
                }
            }
        })];
        MenuBar::new("Main menu", titles).show(ui);
    });
    fixture.os(Os::Linux);
    fixture.settle();
    let file = fixture.by_label("File").expect("the File title").rect;
    fixture.click_at(file.center()).settle();
    let menu = menu_rect(&fixture);
    let at_end = |f: &Fixture| f.by_label(&row(ROWS - 1)).is_some_and(|last| menu.contains_rect(last.rect));
    assert!(until(&mut fixture, 200, || vec![pointer::moved(menu.center()), pointer::wheel(-60.0)], at_end), "the wheel reaches the end");
    (fixture, file)
}

#[trial]
fn a_menu_bar_menu_closed_at_its_end_reopens_at_its_first_row_with_one_level_open() {
    let (mut fixture, file) = scrolled_bar_menu();
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(fixture.by_role(Role::MENU).is_empty(), "Escape closed the menu");
    fixture.click_at(file.center());
    for frame in 0..6 {
        fixture.frame(vec![]);
        let menus = fixture.by_role(Role::MENU);
        assert_eq!(menus.len(), 1, "frame {frame}: the menu is open and no submenu opened under the title");
        let first = fixture.by_label(&row(0)).expect("the first row");
        assert!(menus[0].rect.contains_rect(first.rect), "frame {frame}: the menu starts at its first row");
    }
}

#[trial]
fn a_dropdown_in_a_menu_bar_menu_keeps_its_cap() {
    let mut fixture = Fixture::new(|ui| {
        let titles = vec![MenuTitle::new("&View", |ui| {
            let entries: Vec<Entry<u8>> = (0..60u8).map(|at| Entry::new(at, format!("Zoom {at}"))).collect();
            let mut value = 0u8;
            Select::new("Zoom", Bind::bound(&mut value), &entries).show(ui);
        })];
        MenuBar::new("Main menu", titles).show(ui);
    });
    fixture.os(Os::Linux);
    fixture.settle();
    let view = fixture.by_label("View").expect("the View title");
    fixture.click(&view).settle();
    let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the select");
    fixture.click(&field).settle();
    let list = fixture.by_role(Role::LIST_BOX).first().expect("the list is open").rect;
    let window = fixture.ctx().content_rect();
    assert!(list.height() <= window.height() * 0.5, "the list {list:?} keeps the dropdown's share of the window {window:?}");
}

#[trial]
fn a_long_menu_and_its_submenu_keep_their_rects_from_frame_to_frame() {
    let mut fixture = low_submenu(18, 8);
    let rects = |fixture: &Fixture| fixture.by_role(Role::MENU).iter().map(|menu| menu.rect).collect::<Vec<_>>();
    let settled = rects(&fixture);
    assert!(settled.len() >= 2, "the menu and its submenu are open: {settled:?}");
    for frame in 0..3 {
        fixture.frame(vec![]);
        assert_eq!(rects(&fixture), settled, "frame {frame}: the menu and its submenu keep their rects");
    }
}
