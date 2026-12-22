//! A content-sized `Stack`'s width roles: `least_width` keeps it at least the role's width with narrow content (a
//! File page's side menu, `LeastWidth::SideMenu`), and `wrap_width` breaks a long paragraph at the role's line length
//! instead of letting it widen the stack (a Print page's settings column, `WrapWidth::Column`), and breaks a wrapping
//! row there too.

use craft_ui::buttons::Button;
use craft_ui::choice::{Radio, RadioGroup};
use craft_ui::contract::{
    Bind, FieldLayout, Gap, LeastWidth, Pad, Props as _, RowAlign, Scroll, Show as _, ShowContainer as _, SideLabel, Sizing, WrapWidth,
};
use craft_ui::display::Text;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, Vec2};
use std::cell::Cell;
use std::rc::Rc;

/// A paragraph far longer than any column.
const LONG: &str = "Save a copy in another format. Printing goes through a PDF you can print from any viewer, and the pages you pick \
                    here are the ones that print, at the size and orientation set below.";

/// The rects of the stack and its one child from the last real run, the stack built by `stack`.
fn shown(stack: fn() -> Stack<'static>, long: bool) -> (Rect, Rect) {
    let seen = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING)));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let child = Cell::new(Rect::NOTHING);
        let shown = stack().show(ui, |ui, _| {
            let rect = if long { Text::new(LONG).show(ui).rect } else { Button::new("Home").show(ui).rect };
            child.set(rect);
        });
        if !ui.is_sizing_pass() {
            out.set((shown.output.rect, child.get()));
        }
    });
    fixture.room(Vec2::new(1600.0, 600.0)).settle();
    seen.get()
}

#[trial]
fn a_stacks_least_width_holds_it_wider_than_narrow_content() {
    let (plain, button) = shown(Stack::new, false);
    let (menu, _) = shown(|| Stack::new().least_width(LeastWidth::SideMenu), false);
    assert!(plain != Rect::NOTHING && menu != Rect::NOTHING, "both stacks showed");
    assert!(plain.width() < button.width() + 2.0, "a plain stack is as wide as its button: {plain:?} for {button:?}");
    assert!(menu.width() > plain.width() + 60.0, "the side menu's least width holds it wider: {menu:?} against {plain:?}");
}

/// A stack given a width role is that wide with narrow content and with a paragraph that would widen it to the room: a
/// scene browser beside a 3D view keeps its width.
#[trial]
fn a_stacks_width_role_holds_it_at_that_width_with_narrow_and_wide_content() {
    let (menu, _) = shown(|| Stack::new().least_width(LeastWidth::SideMenu), false);
    let (narrow, _) = shown(|| Stack::new().width(LeastWidth::SideMenu), false);
    let (wide, _) = shown(|| Stack::new().width(LeastWidth::SideMenu), true);
    assert!(menu != Rect::NOTHING && narrow != Rect::NOTHING && wide != Rect::NOTHING, "the stacks showed");
    assert!((narrow.width() - menu.width()).abs() < 0.5, "narrow content takes the role's width: {narrow:?} against {menu:?}");
    assert!((wide.width() - narrow.width()).abs() < 0.5, "a long paragraph does not widen the stack past the role: {wide:?} against {narrow:?}");
}

/// A stack given a width role measures a wrapping row at that width, so a row that holds the stack takes every line the
/// wrapping row breaks onto: the last button lies inside the outer row (a Color Picker's swatch view left its last row of
/// swatches below the dialog).
#[trial]
fn a_stacks_width_role_measures_a_wrapping_row_at_that_width() {
    let seen = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING, Rect::NOTHING)));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let (first, last) = (Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING));
        let shown = Row::new().show(ui, |ui, _| {
            let _ = Stack::new().width(LeastWidth::SideMenu).show(ui, |ui, _| {
                Row::new().wrap(true).show(ui, |ui, _| {
                    for at in 0..40 {
                        let rect = Button::new(format!("Item {at}")).id_salt(at).show(ui).rect;
                        if at == 0 {
                            first.set(rect);
                        }
                        last.set(rect);
                    }
                });
            });
            let _ = Button::new("Side").id_salt("side").show(ui);
        });
        if !ui.is_sizing_pass() {
            out.set((shown.output.rect, first.get(), last.get()));
        }
    });
    fixture.room(Vec2::new(1600.0, 900.0)).settle();
    let (row, first, last) = seen.get();
    let dump = format!("row {row:?}, first {first:?}, last {last:?}");
    assert!(last.top() >= first.bottom(), "the buttons wrap onto more than one line: {dump}");
    assert!(last.bottom() <= row.bottom() + 0.5, "the outer row takes the last line: {dump}");
}

/// The rects of a fill-width stack with the side menu's width role, and of the first and last of 40 buttons in the
/// wrapping row it holds, from the last real run. With `scrolled` the stack sits in a stack that scrolls along x.
fn wrapping_in_filled(scrolled: bool) -> (Rect, Rect, Rect) {
    let seen = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING, Rect::NOTHING)));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let (first, last) = (Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING));
        let inner = |ui: &mut egui::Ui| {
            Stack::new().fill_width().width(LeastWidth::SideMenu).show(ui, |ui, _| {
                Row::new().wrap(true).show(ui, |ui, _| {
                    for at in 0..40 {
                        let rect = Button::new(format!("Item {at}")).id_salt(at).show(ui).rect;
                        if at == 0 {
                            first.set(rect);
                        }
                        last.set(rect);
                    }
                });
            })
        };
        let stack = if scrolled {
            let held = Cell::new(Rect::NOTHING);
            let _ = Stack::new().fill_width().scroll(Scroll::horizontal()).show(ui, |ui, _| held.set(inner(ui).output.rect));
            held.get()
        } else {
            inner(ui).output.rect
        };
        if !ui.is_sizing_pass() {
            out.set((stack, first.get(), last.get()));
        }
    });
    fixture.room(Vec2::new(1600.0, 900.0)).settle();
    seen.get()
}

/// A stack with a width role that fills the width it is given lays its wrapping row across that whole width, and is as
/// tall as the lines the row breaks onto there: it is not measured at the role's narrower width.
#[trial]
fn a_stack_given_its_width_measures_a_wrapping_row_at_that_width() {
    let (stack, first, last) = wrapping_in_filled(false);
    let dump = format!("stack {stack:?}, first {first:?}, last {last:?}");
    assert!(stack.width() > 1000.0, "the stack takes the width it is given: {dump}");
    assert!(last.bottom() <= stack.bottom() + 0.5, "the stack holds the last line: {dump}");
    assert!(stack.bottom() - last.bottom() < 2.0 * first.height(), "the stack is no taller than the lines its row takes: {dump}");
}

/// A stack with a width role shown at a rect wider than the role lays its wrapping row out at the role's width, and is
/// measured there: its footer sits below the last line.
#[trial]
fn a_stack_with_a_width_role_shown_at_a_wide_rect_puts_its_footer_below_its_wrapping_row() {
    let seen = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING, Rect::NOTHING)));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let (first, last, footer) = (Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING), Rc::new(Cell::new(Rect::NOTHING)));
        let room = Rect::from_min_size(ui.max_rect().min, Vec2::new(1600.0, 900.0));
        let foot = Rc::clone(&footer);
        let stack = Stack::new().width(LeastWidth::SideMenu).footer(move |ui, _| foot.set(Button::new("Done").id_salt("done").show(ui).rect));
        let _ = stack.show_at(ui, room, |ui, _| {
            Row::new().wrap(true).show(ui, |ui, _| {
                for at in 0..40 {
                    let rect = Button::new(format!("Item {at}")).id_salt(at).show(ui).rect;
                    if at == 0 {
                        first.set(rect);
                    }
                    last.set(rect);
                }
            });
        });
        if !ui.is_sizing_pass() {
            out.set((footer.get(), first.get(), last.get()));
        }
    });
    fixture.room(Vec2::new(1600.0, 900.0)).settle();
    let (footer, first, last) = seen.get();
    let dump = format!("footer {footer:?}, first {first:?}, last {last:?}");
    assert!(last.top() >= first.bottom(), "the buttons wrap onto more than one line: {dump}");
    assert!(last.right() <= first.left() + 400.0, "the row breaks at the role's width: {dump}");
    assert!(footer.top() >= last.bottom() - 0.5, "the footer sits below the last line: {dump}");
}

/// In a stack that scrolls along x, a fill-width stack with a width role lays its wrapping row across the unbounded
/// room on one line, and is measured there: it is as tall as that line, not as the lines the role's width would take.
#[trial]
fn a_filled_stack_in_a_stack_that_scrolls_along_x_is_as_tall_as_its_row() {
    let (stack, first, last) = wrapping_in_filled(true);
    let dump = format!("stack {stack:?}, first {first:?}, last {last:?}");
    assert!((last.top() - first.top()).abs() < 0.5, "the row stays on one line: {dump}");
    assert!(last.bottom() <= stack.bottom() + 0.5, "the stack holds the last line: {dump}");
    assert!(stack.bottom() - last.bottom() < 2.0 * first.height(), "the stack is no taller than the lines its row takes: {dump}");
}

/// In a row beside a page that fills, a full-height side menu keeps its least width: the row places its children by
/// their measure, and that measure held only the menu's content (a File page's rail came out at its widest name).
#[trial]
fn a_side_menu_in_a_row_keeps_its_least_width() {
    let shown = |least: bool| {
        let seen = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING)));
        let out = Rc::clone(&seen);
        let mut fixture = Fixture::new(move |ui| {
            let (menu, page) = (Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING));
            let _ = Row::new().fill().show(ui, |ui, _| {
                let mut stack = Stack::new().sizing(Sizing::FillHeight).gap(Gap::None).scroll(Scroll::vertical()).footer(|ui, _| {
                    let _ = Button::new("About").sizing(Sizing::FillWidth).show(ui);
                });
                if least {
                    stack = stack.least_width(LeastWidth::SideMenu);
                }
                menu.set(
                    stack
                        .show(ui, |ui, _| {
                            let _ = Button::new("Home").sizing(Sizing::FillWidth).show(ui);
                        })
                        .output
                        .rect,
                );
                page.set(
                    Stack::new()
                        .fill()
                        .show(ui, |ui, _| {
                            let _ = Text::new("Page").show(ui);
                        })
                        .output
                        .rect,
                );
            });
            if !ui.is_sizing_pass() {
                out.set((menu.get(), page.get()));
            }
        });
        fixture.room(Vec2::new(1440.0, 900.0)).settle();
        seen.get()
    };
    let (plain, _) = shown(false);
    let (menu, page) = shown(true);
    assert!(plain != Rect::NOTHING && menu != Rect::NOTHING && page != Rect::NOTHING, "the menu and the page showed");
    assert!(menu.width() > plain.width() + 60.0, "the side menu's least width holds in the row: {menu:?} against {plain:?}");
    assert!(page.left() >= menu.right() - 0.5, "the page starts after the menu: {page:?} after {menu:?}");
    assert!(menu.height() > 800.0, "the menu is as tall as the row: {menu:?}");
}

/// `Sizing::RoleWidth`: a column exactly a role's width (a mixer's track strip), whatever its content asks and whatever
/// room its row has. A long paragraph lays out in it instead of widening it, and a child that fills takes its width.
#[trial]
fn a_role_width_stack_keeps_the_roles_width_whatever_its_content_and_room() {
    let shown = |width: f32| {
        let seen = Rc::new(Cell::new([Rect::NOTHING; 5]));
        let out = Rc::clone(&seen);
        let mut fixture = Fixture::new(move |ui| {
            let rects = [(); 5].map(|()| Cell::new(Rect::NOTHING));
            let _ = Row::new().fill().show(ui, |ui, _| {
                let strip = || Stack::new().sizing(Sizing::RoleWidth(LeastWidth::Strip));
                let short = strip().show(ui, |ui, _| rects[1].set(Button::new("M").show(ui).rect));
                rects[0].set(short.output.rect);
                let long = strip().show(ui, |ui, _| {
                    rects[3].set(Text::new(LONG).show(ui).rect);
                    rects[4].set(Button::new("Gain").sizing(Sizing::FillWidth).show(ui).rect);
                });
                rects[2].set(long.output.rect);
            });
            if !ui.is_sizing_pass() {
                out.set(rects.each_ref().map(Cell::get));
            }
        });
        fixture.room(Vec2::new(width, 600.0)).settle();
        seen.get()
    };
    let [short, button, long, text, fill] = shown(1600.0);
    let dump = format!("short {short:?} with {button:?}, long {long:?} with {text:?} and {fill:?}");
    assert!(short != Rect::NOTHING && long != Rect::NOTHING, "both strips showed: {dump}");
    assert!(short.width() > button.width() + 20.0, "narrow content does not narrow the strip: {dump}");
    assert!((short.width() - long.width()).abs() < 0.5, "long content does not widen the strip: {dump}");
    assert!(long.expand(0.5).contains_rect(text), "the paragraph lays out in the strip: {dump}");
    assert!((fill.width() - long.width()).abs() < 1.0, "the child that fills takes the strip's width: {dump}");
    assert!(short.height() > 500.0, "the strip is as tall as the row: {dump}");
    let [narrow, ..] = shown(260.0);
    assert!((narrow.width() - short.width()).abs() < 0.5, "a narrower row keeps the strip's width: {narrow:?} against {short:?}");
}

/// The rects of four `Sizing::RoleWidthAtMost` strips, each holding the same short word, side by side in a row `width` wide,
/// and of the row.
fn at_most_strips(width: f32) -> ([Rect; 4], Rect) {
    let seen = Rc::new(Cell::new(([Rect::NOTHING; 4], Rect::NOTHING)));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let rects = [(); 4].map(|()| Cell::new(Rect::NOTHING));
        let row = Row::new().fill().show(ui, |ui, _| {
            for rect in &rects {
                let strip = Stack::new().sizing(Sizing::RoleWidthAtMost(LeastWidth::Strip));
                rect.set(strip.show(ui, |ui, _| Text::new("M").show(ui)).output.rect);
            }
        });
        if !ui.is_sizing_pass() {
            out.set((rects.each_ref().map(Cell::get), row.output.rect));
        }
    });
    fixture.room(Vec2::new(width, 400.0)).settle();
    seen.get()
}

/// `Sizing::RoleWidthAtMost` in a row with room to spare: each strip is the role's width, as `RoleWidth`, and takes
/// none of the room left over.
#[trial]
fn a_role_width_at_most_stack_takes_the_roles_width_where_its_row_has_room() {
    let ([exact, ..], _) = shown_role_width_strip();
    let (strips, row) = at_most_strips(1600.0);
    let dump = format!("{strips:?} in {row:?} against {exact:?}");
    assert!(strips.iter().all(|strip| *strip != Rect::NOTHING), "every strip showed: {dump}");
    assert!(strips.iter().all(|strip| (strip.width() - exact.width()).abs() < 0.5), "each strip is the role's width: {dump}");
    let used: f32 = strips.iter().map(Rect::width).sum();
    assert!(used < row.width() / 2.0, "the strips leave the row's spare room unused: {dump}");
    assert!(strips.iter().all(|strip| strip.height() > 300.0), "each strip is as tall as the row: {dump}");
}

/// `Sizing::RoleWidthAtMost` in a row too short for every strip at the role's width: the strips narrow together to
/// fit it, each still wider than its word.
#[trial]
fn a_role_width_at_most_stack_narrows_to_fit_a_short_row() {
    let (wide, _) = at_most_strips(1600.0);
    let room = wide[0].width() * 3.0;
    let (strips, row) = at_most_strips(room);
    let dump = format!("{strips:?} in {row:?}, wide {:?}", wide[0]);
    assert!(strips.iter().all(|strip| strip.width() < wide[0].width() - 1.0), "every strip narrowed: {dump}");
    assert!(strips.iter().all(|strip| (strip.width() - strips[0].width()).abs() < 0.5), "the strips narrowed together: {dump}");
    assert!(strips[3].right() <= row.right() + 0.5, "the last strip ends inside the row: {dump}");
}

/// `Sizing::RoleWidthAtMost` in a row too short even for every strip at its least: no strip is cut below what it
/// takes in a row it just fits, never past the role's width, and the strips run past the row's room (a body around it
/// scrolls), by the row's shrink rule (`shrink_widths`).
#[trial]
fn a_role_width_at_most_stack_overflows_a_row_too_short_for_it() {
    let (wide, _) = at_most_strips(1600.0);
    let (narrowed, _) = at_most_strips(wide[0].width() * 3.0);
    let (strips, row) = at_most_strips(24.0);
    let dump = format!("{strips:?} in {row:?}, narrowed {:?}, wide {:?}", narrowed[0], wide[0]);
    assert!(strips.iter().all(|strip| strip.width() >= narrowed[0].width() - 0.5), "no strip is cut below a fitting row's: {dump}");
    assert!(strips.iter().all(|strip| strip.width() <= wide[0].width() + 0.5), "no strip passes the role's width: {dump}");
    assert!(strips[3].right() > row.left() + 24.0 + 1.0, "the strips run past the row's room: {dump}");
}

/// The rects of a `Sizing::RoleWidth` strip and its one short child in a wide row: the role's exact width.
fn shown_role_width_strip() -> ([Rect; 2], Rect) {
    let seen = Rc::new(Cell::new(([Rect::NOTHING; 2], Rect::NOTHING)));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let (strip, child) = (Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING));
        let row = Row::new().fill().show(ui, |ui, _| {
            let shown = Stack::new().sizing(Sizing::RoleWidth(LeastWidth::Strip)).show(ui, |ui, _| child.set(Text::new("M").show(ui).rect));
            strip.set(shown.output.rect);
        });
        if !ui.is_sizing_pass() {
            out.set(([strip.get(), child.get()], row.output.rect));
        }
    });
    fixture.room(Vec2::new(1600.0, 400.0)).settle();
    seen.get()
}

/// A page's padding stands its content off the edges by two and a half roomy pads: a File page's margin.
#[trial]
fn a_pages_padding_is_two_and_a_half_roomy_pads() {
    let inset = |pad: Pad| {
        let seen = Rc::new(Cell::new(Vec2::ZERO));
        let out = Rc::clone(&seen);
        let mut fixture = Fixture::new(move |ui| {
            let child = Cell::new(Rect::NOTHING);
            let shown = Stack::new().pad(pad).show(ui, |ui, _| child.set(Button::new("Home").show(ui).rect));
            if !ui.is_sizing_pass() {
                out.set(child.get().min - shown.output.rect.min);
            }
        });
        fixture.room(Vec2::new(800.0, 600.0)).settle();
        seen.get()
    };
    let (roomy, page) = (inset(Pad::Roomy), inset(Pad::Page));
    assert!(roomy.x > 0.0, "a roomy stack pads its content: {roomy:?}");
    assert!((page.x - roomy.x * 2.5).abs() < 0.6 && (page.y - roomy.y * 2.5).abs() < 0.6, "a page pads 2.5 roomy pads: {page:?} for {roomy:?}");
}

#[trial]
fn a_stacks_wrap_width_breaks_a_long_paragraph_at_the_column() {
    let (plain, one_line) = shown(Stack::new, true);
    let (column, wrapped) = shown(|| Stack::new().wrap_width(WrapWidth::Column), true);
    assert!(plain.width() > 600.0, "without a wrap width the paragraph widens the stack to the room: {plain:?}");
    assert!(column.width() < plain.width() / 2.0, "the column's wrap width keeps the stack narrow: {column:?} against {plain:?}");
    assert!(wrapped.height() > one_line.height() * 2.0, "the paragraph breaks into lines: {wrapped:?} against {one_line:?}");
}

/// Labels whose row is far wider than a column.
const KINDS: [&str; 6] = ["No grid", "Lines only", "Lines and characters", "Text snaps to characters", "Left-to-right", "Right-to-left"];

/// A wrapping row in a stack with a wrap width breaks at the stack's line length, as its paragraphs do (a dialog's
/// row of radios takes a second line), instead of widening the stack to keep its children on one line.
#[trial]
fn a_wrapping_row_breaks_at_the_stacks_wrap_width() {
    let shown = |wrap: Option<WrapWidth>| {
        let seen = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING, Rect::NOTHING)));
        let out = Rc::clone(&seen);
        let mut fixture = Fixture::new(move |ui| {
            let (first, last) = (Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING));
            let stack = match wrap {
                Some(wrap) => Stack::new().wrap_width(wrap),
                None => Stack::new(),
            };
            let shown = stack.show(ui, |ui, _| {
                Row::new().wrap(true).show(ui, |ui, _| {
                    for (at, kind) in KINDS.into_iter().enumerate() {
                        let rect = Button::new(kind).id_salt(kind).show(ui).rect;
                        if at == 0 {
                            first.set(rect);
                        }
                        last.set(rect);
                    }
                });
            });
            if !ui.is_sizing_pass() {
                out.set((shown.output.rect, first.get(), last.get()));
            }
        });
        fixture.room(Vec2::new(1600.0, 600.0)).settle();
        seen.get()
    };
    let (plain, plain_first, plain_last) = shown(None);
    let (column, first, last) = shown(Some(WrapWidth::Column));
    assert!((plain_first.center().y - plain_last.center().y).abs() < 1.0, "without a wrap width the row keeps one line: {plain:?}");
    assert!(last.top() >= first.bottom(), "the row breaks onto a second line: {first:?} then {last:?}");
    assert!(column.width() < plain.width() * 0.75, "the wrap width keeps the stack narrow: {column:?} against {plain:?}");
}

/// Labelled radios (a group's `labelled` children, label after the circle) in a wrapping row break onto further lines
/// as buttons do: a radio whose label would not fit what is left of the line starts the next one, at the row's start
/// edge, and keeps its label on one line. The label step places a labelled leaf in the rest of the line before egui
/// allocates its space, so the row used to keep every radio on its first line and squeeze the last label into the
/// sliver left at the end (Page Setup's "Text snaps to characters").
#[trial]
fn labelled_radios_in_a_wrapping_row_break_onto_a_new_line() {
    let mut fixture = Fixture::new(move |ui| {
        let _ = Stack::new().wrap_width(WrapWidth::Column).show(ui, |ui, _| {
            let after = SideLabel::new().layout(FieldLayout::After);
            let _ = RadioGroup::new("Grid", Bind::given(0u8)).show(ui, |ui, cx| {
                Row::new().wrap(true).show(ui, |ui, _| {
                    for (value, kind) in (0u8..).zip(KINDS) {
                        let _ = cx.labelled(ui, kind, kind.into(), after.clone(), Radio::new(value));
                    }
                });
            });
        });
    });
    fixture.room(Vec2::new(1600.0, 600.0)).settle();
    let rect = |kind: &str| fixture.by_label(kind).unwrap_or_else(|| panic!("the {kind} radio")).rect;
    let (first, last) = (rect(KINDS[0]), rect(KINDS[KINDS.len() - 1]));
    assert!(last.top() >= first.bottom(), "the row breaks onto a further line: {first:?} then {last:?}");
    let starts = KINDS.iter().filter(|kind| (rect(kind).left() - first.left()).abs() < 0.5).count();
    assert!(starts >= 2, "a radio that wraps starts its line at the row's start edge: {starts} radios do");
}

/// The rects of the stack, the first and the last child, and the wrap width, of a wrapping `SpaceBetween` row that
/// fills a stack its least width makes wider than its wrap width (`wrap_width`, else none), under the root value
/// `span`.
fn spread_row(wrap_width: bool, span: craft_ui::layout::ParagraphSpan) -> (Rect, Rect, Rect, f32) {
    use craft_ui::runtime::env::{Env, with_env};
    let seen = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING, Rect::NOTHING, 0.0)));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(span);
            },
            |ui| {
                let (first, last, wrap) = (Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING), Cell::new(0.0));
                let stack = Stack::new().least_width(LeastWidth::WideDialog);
                let stack = if wrap_width { stack.wrap_width(WrapWidth::Dialog) } else { stack };
                let shown = stack.show(ui, |ui, _| {
                    wrap.set(WrapWidth::Dialog.points(Env::of(ui).tokens.tokens()));
                    Row::new().wrap(true).align(RowAlign::SpaceBetween).sizing(Sizing::FillWidth).show(ui, |ui, _| {
                        first.set(Button::new("Home").id_salt("home").show(ui).rect);
                        last.set(Button::new("Next").id_salt("next").show(ui).rect);
                    });
                });
                if !ui.is_sizing_pass() {
                    out.set((shown.output.rect, first.get(), last.get(), wrap.get()));
                }
            },
        );
    });
    fixture.room(Vec2::new(1600.0, 600.0)).settle();
    seen.get()
}

/// A wrapping `SpaceBetween` row that fills a stack its least width makes wider than its wrap width, and whose children
/// fit one line, spreads them over the wrap width, the line length it wraps them at. Without a wrap width it spreads
/// them over the whole stack.
#[trial]
fn a_spread_wrapping_row_keeps_to_the_stacks_wrap_width() {
    use craft_ui::layout::ParagraphSpan;
    let (stack, first, last, wrap) = spread_row(true, ParagraphSpan::LineLength);
    let dump = format!("stack {stack:?}, first {first:?}, last {last:?}, wrap width {wrap}");
    assert!(stack.width() > wrap + 1.0, "the least width makes the stack wider than its wrap width: {dump}");
    assert!((first.center().y - last.center().y).abs() < 1.0, "the children share one line: {dump}");
    assert!(last.max.x <= first.min.x + wrap + 0.5, "the last child ends within the wrap width: {dump}");
    assert!(last.max.x > first.min.x + wrap - 0.5, "the last child ends at the wrap width's end: {dump}");
    let (stack, first, last, _) = spread_row(false, ParagraphSpan::LineLength);
    let dump = format!("stack {stack:?}, first {first:?}, last {last:?}");
    assert!((first.center().y - last.center().y).abs() < 1.0, "without a wrap width the children share one line: {dump}");
    assert!((last.max.x - stack.max.x).abs() < 0.5, "without a wrap width the last child ends at the stack's end: {dump}");
}

/// Under `ParagraphSpan::Column` (FilmCraft's) the same row spreads its children over the width the stack settles on,
/// as its paragraphs lay their lines across it: the wrap width bounds what the row adds to the stack's width, not the
/// width it shows at.
#[trial]
fn a_spread_wrapping_row_spans_the_width_its_stack_settles_on_under_column_span() {
    use craft_ui::layout::ParagraphSpan;
    let (stack, first, last, wrap) = spread_row(true, ParagraphSpan::Column);
    let dump = format!("stack {stack:?}, first {first:?}, last {last:?}, wrap width {wrap}");
    assert!(stack.width() > wrap + 1.0, "the least width makes the stack wider than its wrap width: {dump}");
    assert!((first.center().y - last.center().y).abs() < 1.0, "the children share one line: {dump}");
    assert!(last.max.x > first.min.x + wrap + 0.5, "the last child ends past the wrap width: {dump}");
    assert!((last.max.x - stack.max.x).abs() < 0.5, "the last child ends at the stack's end: {dump}");
}

/// A wrapping `SpaceBetween` row whose children fit one line sets them on the line an unwrapped row sets them on, and
/// takes that line's height: a nested row whose line is its first button's, above a column of two buttons beside it,
/// stays inside the row and clear of the button below it.
#[trial]
fn a_spread_wrapping_row_keeps_a_child_whose_line_is_above_its_middle_inside_it() {
    let seen = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING, Rect::NOTHING, Rect::NOTHING)));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let (row, nested, next, below) = (Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING));
        let _ = Stack::new().gap(Gap::None).show(ui, |ui, _| {
            let shown = Row::new().wrap(true).align(RowAlign::SpaceBetween).show(ui, |ui, _| {
                let shown = Row::new().show(ui, |ui, _| {
                    let _ = Button::new("Home").id_salt("home").show(ui);
                    let _ = Stack::new().show(ui, |ui, _| {
                        let _ = Button::new("Up").id_salt("up").show(ui);
                        let _ = Button::new("Down").id_salt("down").show(ui);
                    });
                });
                nested.set(shown.output.rect);
                next.set(Button::new("Next").id_salt("next").show(ui).rect);
            });
            row.set(shown.output.rect);
            below.set(Button::new("Below").id_salt("below").show(ui).rect);
        });
        if !ui.is_sizing_pass() {
            out.set((row.get(), nested.get(), next.get(), below.get()));
        }
    });
    fixture.room(Vec2::new(800.0, 600.0)).settle();
    let (row, nested, next, below) = seen.get();
    let dump = format!("row {row:?}, nested row {nested:?}, next {next:?}, below {below:?}");
    assert!(nested.height() > next.height() * 1.5, "the nested row is two buttons tall: {dump}");
    assert!(next.min.x > nested.max.x, "the children share one line: {dump}");
    assert!(nested.max.y <= row.max.y + 0.5, "the nested row stays inside the row: {dump}");
    assert!(nested.max.y <= below.min.y + 0.5, "the nested row stays clear of the button below: {dump}");
    assert!((next.center().y - (nested.min.y + next.height() / 2.0)).abs() < 1.0, "the button sits on the nested row's line: {dump}");
}

/// A body that scrolls keeps the bar's lane clear: a child that fills the width stops where the bar starts, not under it
/// (a Print page's buttons ran under the settings column's bar).
#[trial]
fn a_fill_width_child_of_a_scrolling_stack_leaves_the_bars_lane() {
    let seen = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING)));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let child = Cell::new(Rect::NOTHING);
        let shown = Stack::new().sizing(Sizing::FillHeight).least_width(LeastWidth::Dialog).scroll(Scroll::vertical()).show(ui, |ui, _| {
            for _ in 0..30 {
                child.set(Button::new("Save these pages as PDF…").sizing(Sizing::FillWidth).show(ui).rect);
            }
        });
        if !ui.is_sizing_pass() {
            out.set((shown.output.rect, child.get()));
        }
    });
    fixture.room(Vec2::new(1440.0, 300.0)).settle();
    let (stack, button) = seen.get();
    assert!(stack != Rect::NOTHING && button != Rect::NOTHING, "the stack showed");
    assert!(button.max.x <= stack.max.x - 4.0, "the button leaves the bar's lane: {button:?} in {stack:?}");
}

/// A display can use the same ink and fill as the canvas inside a frame, without losing space for its contents.
#[trial]
fn framing_a_canvas_keeps_its_fill_and_content_room() {
    use craft_ui::style::SurfaceKind;
    let bounds = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING)));
    let out = bounds.clone();
    let framed = Rc::new(Cell::new(false));
    let draw_frame = framed.clone();
    let mut fixture = Fixture::new(move |ui| {
        let row = Row::new().pad(Pad::Control);
        let row = if draw_frame.get() { row.framed_surface(SurfaceKind::Canvas) } else { row.surface(SurfaceKind::Canvas) };
        let child = Cell::new(Rect::NOTHING);
        let shown = row.show(ui, |ui, _| {
            child.set(Text::new("Position").show(ui).rect);
        });
        if !ui.is_sizing_pass() {
            out.set((shown.output.rect, child.get()));
        }
    });
    let read = |fixture: &mut Fixture| {
        fixture.settle();
        let shapes = fixture.frame_shapes();
        let (body, child) = bounds.get();
        let mut fill = None;
        let mut border = None;
        for shape in shapes {
            if let egui::Shape::Rect(rect) = shape
                && rect.rect.contains_rect(child)
                && (rect.rect.size() - body.size()).length() < 2.0
            {
                if rect.fill.a() > 0 {
                    fill = Some((rect.fill, rect.corner_radius));
                }
                if rect.stroke.width > 0.0 {
                    border = Some(rect.corner_radius);
                }
            }
        }
        (body, child, fill.expect("a painted canvas"), border)
    };
    let plain = read(&mut fixture);
    framed.set(true);
    let framed = read(&mut fixture);
    assert_eq!((plain.0, plain.1), (framed.0, framed.1));
    assert_eq!(plain.2.0, framed.2.0);
    assert!(plain.3.is_none());
    assert_eq!(framed.3, Some(framed.2.1), "the frame follows the canvas corners");
}
