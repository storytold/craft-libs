//! A closed section is its header: nothing it keeps for its body stands under the header.

use std::cell::Cell;
use std::rc::Rc;

use craft_ui::contract::{Bind, Role, Show as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::layout_components::Stack;
use craft_ui::sections::{HeaderStrength, Section, SectionHeaderLook};
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, Vec2};

/// In a stack of a section titled "Text" (open when `open`) over a row, the room from the section's last thing (its
/// header when closed, its body's row when open) to the row under it, under `look`.
fn room_under(look: SectionHeaderLook, open: bool) -> f32 {
    let (body, after) = (Rc::new(Cell::new(Rect::NOTHING)), Rc::new(Cell::new(Rect::NOTHING)));
    let (body_in, after_in) = (Rc::clone(&body), Rc::clone(&after));
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().show(ui, |ui, _| {
            let mut shown = open;
            Section::new("Text").strength(HeaderStrength::Strong).open(Bind::bound(&mut shown)).show(ui, |ui, _| {
                body_in.set(Text::new("Font").show(ui).rect);
            });
            after_in.set(Text::new("Next").show(ui).rect);
        });
    });
    fixture.root_value(look).room(Vec2::new(400.0, 300.0)).settle();
    let last = if open { body.get() } else { fixture.by_role(Role::HEADING).first().expect("the closed section shows its header").rect };
    after.get().top() - last.bottom()
}

/// Regression: a closed section stood about 9 px taller than its header, so the row under it stood further from the
/// header than the row under an open section stood from its body. Closed, the section ends where its header does.
#[trial]
fn a_closed_section_leaves_no_more_room_under_its_header_than_an_open_one_under_its_body() {
    for look in [SectionHeaderLook::Panel, SectionHeaderLook::Row] {
        let (closed, open) = (room_under(look, false), room_under(look, true));
        assert!(closed <= open + 0.5, "{look:?}: closed, {closed} px under the header; open, {open} px under the body");
    }
}

/// While a section closes, its body is covered from the bottom up and the section under it rises; the body's row is not
/// slid up by the gap under the header as that gap shrinks, so it keeps its place, and its pixels, until it is covered.
#[trial]
fn a_closing_sections_body_keeps_its_place_while_it_is_covered() {
    use craft_behavior::MotionMode;
    let open = Rc::new(Cell::new(true));
    let (row, next) = (Rc::new(Cell::new(Rect::NOTHING)), Rc::new(Cell::new(Rect::NOTHING)));
    let (open_in, row_in, next_in) = (Rc::clone(&open), Rc::clone(&row), Rc::clone(&next));
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().show(ui, |ui, _| {
            let mut shown = open_in.get();
            Section::new("Rulers").open(Bind::bound(&mut shown)).show(ui, |ui, _| {
                row_in.set(Text::new("Pixels").show(ui).rect);
            });
            next_in.set(Text::new("Next").show(ui).rect);
        });
    });
    fixture.motion(MotionMode::Full).room(Vec2::new(400.0, 300.0)).settle();
    let (rest, rest_next) = (row.get(), next.get());
    open.set(false);
    let mut rose = false;
    for _ in 0..4 {
        fixture.advance(0.016).frame(Vec::new());
        rose |= next.get().top() < rest_next.top() - 0.5;
        if next.get().top() > rest.top() {
            let top = row.get().top();
            assert!((top - rest.top()).abs() < 0.01, "the closing body's row stays where it stood open: {top} against {}", rest.top());
        }
    }
    assert!(rose, "the section under it rises while the body closes: {:?} from {rest_next:?}", next.get());
}
