//! The filter bar in a narrow panel (photocraft#28299): every control stays whole and apart from its neighbours.

use craft_layers::ui::filter::{FilterBy, LayerFilter, LayerFilterBar};
use craft_ui::contract::{Bind, Role};
use craft_ui::testing::{Fixture, trial};
use egui::Rect;
use std::cell::RefCell;
use std::rc::Rc;

const KINDS: [&str; 5] =
    ["Filter for pixel layers", "Filter for adjustment layers", "Filter for type layers", "Filter for shape layers", "Filter for smart objects"];
const SWITCH: &str = "Turn layer filtering on or off";

/// The bar with its switch in a room `width` wide, filtering by `by`.
fn bar(width: f32, by: FilterBy) -> Fixture {
    let mut filter = LayerFilter::default();
    filter.by = by;
    let filter = Rc::new(RefCell::new(filter));
    let mut fixture = Fixture::new(move |ui| {
        let _ = LayerFilterBar::new(Bind::bound(&mut *filter.borrow_mut())).switch(Bind::given(true)).show(ui);
    });
    fixture.room(egui::vec2(width, 100.0)).settle();
    fixture
}

fn select(fixture: &Fixture) -> Rect {
    fixture.by_role(Role::COMBO_BOX).first().expect("the type select").rect
}

fn named(fixture: &Fixture, name: &str) -> Rect {
    fixture.by_label(name).unwrap_or_else(|| panic!("{name} shows")).rect
}

#[trial]
fn a_narrow_bar_puts_the_kind_buttons_and_the_switch_whole_below_the_type_select() {
    let wide = bar(400.0, FilterBy::Kind);
    assert!((select(&wide).center().y - named(&wide, SWITCH).center().y).abs() < 2.0, "a wide bar is one line");

    // From just short of one line to a narrow panel's room.
    let one_line = named(&wide, SWITCH).right() - select(&wide).left();
    for width in [one_line - 1.0, one_line - 14.0, 220.0, 192.0] {
        let narrow = bar(width, FilterBy::Kind);
        let select = select(&narrow);
        let mut controls = vec![select];
        controls.extend(KINDS.iter().map(|name| named(&narrow, name)));
        controls.push(named(&narrow, SWITCH));
        for (at, rect) in controls.iter().enumerate() {
            assert!(rect.left() >= select.left() - 0.5 && rect.right() <= select.left() + width + 0.5, "at {width} control {at} {rect:?} is inside");
            for other in &controls[at + 1..] {
                let shared = rect.intersect(*other);
                assert!(shared.width() < 0.5 || shared.height() < 0.5, "at {width} {rect:?} and {other:?} are apart");
            }
        }
        assert!(controls[1..].iter().all(|rect| rect.top() >= select.bottom() - 0.5), "at {width} the buttons and the switch share the second line");
    }
}

#[trial]
fn a_narrow_bar_keeps_the_switch_beside_every_types_control() {
    for by in [FilterBy::Name, FilterBy::Effect, FilterBy::Attribute, FilterBy::Color, FilterBy::Group] {
        let narrow = bar(192.0, by);
        let (select, switch) = (select(&narrow), named(&narrow, SWITCH));
        assert!(switch.right() <= select.left() + 192.5, "{by:?}: the switch {switch:?} is inside");
        assert!(switch.top() >= select.bottom() - 0.5, "{by:?}: the switch {switch:?} is below the type select {select:?}");
    }
}

#[trial]
fn a_narrow_bar_keeps_the_switch_beside_the_objects_search() {
    let wide = bar(500.0, FilterBy::Objects);
    let one_line = named(&wide, SWITCH).right() - select(&wide).left();
    assert!((select(&wide).center().y - named(&wide, SWITCH).center().y).abs() < 2.0, "a wide bar is one line");
    for width in [one_line - 1.0, one_line - 14.0, 192.0] {
        let narrow = bar(width, FilterBy::Objects);
        let (select, button, switch) = (select(&narrow), named(&narrow, "Filter"), named(&narrow, SWITCH));
        assert!(
            (button.center().y - switch.center().y).abs() < 2.0,
            "at {width} the Filter button {button:?} and the switch {switch:?} share a line"
        );
        assert!(button.right() <= switch.left() + 0.5, "at {width} {button:?} and {switch:?} are apart");
        assert!(switch.right() <= select.left() + width + 0.5, "at {width} the switch {switch:?} is inside");
    }
}
