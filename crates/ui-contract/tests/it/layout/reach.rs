//! How often a scrolling row counts its units again for the ones its narrowing brings into view (`reach_of`): each
//! count can also run the probe for the units' leasts, so both have to stay bounded.

use super::fill::{Asked, IDEAL, LINE, Stretch};
use craft_ui::contract::{ContainerProps, Lazy, Props as _, Scroll, Show as _, ShowContainer as _, Sizing};
use craft_ui::layout::BodyLayout;
use craft_ui::testing::{Fixture, is_measuring, shrink_least_runs, trial};
use craft_ui_test_kit::body::Slab;
use craft_ui_test_kit::contract::{Panel, Seen};
use egui::{Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// A scrolling row, `width` wide, of what `units` shows.
fn scrolling_row(width: f32, mut units: impl FnMut(&mut Ui) + 'static) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        Slab::new(ContainerProps::new().sizing(Sizing::Fill).scroll(Scroll::horizontal())).id_salt("view").show(ui, |ui, _| {
            Panel::new().layout(BodyLayout::row()).sizing(Sizing::FillWidth).id_salt("row").show(ui, |ui, _| units(ui));
        });
    });
    fixture.room(Vec2::new(width, 4.0 * LINE));
    fixture
}

/// How many times the rows asked for their units' leasts, in one pass, with `count` units that hold a body each.
fn probes(count: usize, width: f32) -> u32 {
    let shown = Rc::new(Cell::new(0));
    let seen_shown = Rc::clone(&shown);
    let mut fixture = scrolling_row(width, move |ui| {
        let real = !is_measuring(ui.ctx());
        let mut ran = 0;
        for unit in 0..count {
            let body = Lazy::new(("unit", unit), IDEAL).show(ui, |ui| {
                Panel::new().layout(BodyLayout::row()).id_salt(("body", unit)).show(ui, |ui, _| {
                    Stretch::new(&RefCell::new(Seen::default()), &Asked::default()).id_salt(("leaf", unit)).show(ui);
                });
            });
            ran += usize::from(body.is_some());
        }
        if real {
            seen_shown.set(ran);
        }
    });
    fixture.settle();
    let at_ideal = (width / IDEAL).ceil() as usize;
    assert!(shown.get() > at_ideal, "narrowing brings units into view past the {at_ideal} at their ideal: {}", shown.get());
    assert!(shown.get() < count, "some of the {count} units stay out of view: {}", shown.get());
    shrink_least_runs(fixture.ctx()).iter().map(|(_, runs)| runs).sum()
}

/// Each count of a scrolling row can ask its units for their leasts once more, for the ones it brought into view: no
/// more often than there are units to bring in, and no more often for a longer row that shows the same ones.
#[trial]
fn a_scrolling_row_asks_for_leasts_no_more_often_for_the_units_out_of_view() {
    for width in [500.0, 900.0, 1300.0] {
        let (short, long) = (probes(40, width), probes(100, width));
        assert!((1..=40).contains(&short), "at {width}: {short} probes for 40 units");
        assert_eq!(long, short, "at {width}: more units out of view ask no more often");
    }
}

/// A body must show the same units in every count. One that adds a unit each time it is counted, just past the view,
/// always has one more to bring in: the row stops at the units of its first count, and a debug build says so.
#[trial]
fn a_row_whose_body_adds_units_as_it_is_counted_stops_at_its_first_count() {
    const FIRST: usize = 3;
    let counts = Rc::new(Cell::new(0_usize));
    let counted = Rc::clone(&counts);
    let mut fixture = scrolling_row(700.0, move |ui| {
        if is_measuring(ui.ctx()) {
            counted.set(counted.get() + 1);
        }
        for unit in 0..FIRST + counted.get().saturating_sub(1) {
            Lazy::new(("unit", unit), IDEAL).show(ui, |ui| {
                Stretch::new(&RefCell::new(Seen::default()), &Asked::default()).id_salt(("leaf", unit)).show(ui);
            });
        }
    });
    let frame = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| fixture.frame(vec![]).passes()));
    if cfg!(debug_assertions) {
        let said = frame.expect_err("a debug build reports the row").downcast::<String>().expect("an assertion's message");
        // The row that stopped counted `first` units, then once more for each of them with one unit more a time, so
        // twice `first` in the last count.
        let first = (FIRST + counts.get() - 1) / 2;
        assert!(first >= FIRST && said.contains(&format!("after {} rounds of {first} units", first + 1)), "{} counts: {said}", counts.get());
    } else if let Err(panicked) = frame {
        // A release build shows the last count; its own panic says why it did not.
        std::panic::resume_unwind(panicked);
    }
}
