//! The pointer over `ColorRamp`: an eyedropper over the bar and the end boxes, unless the ramp is disabled.

use std::cell::Cell;
use std::rc::Rc;

use craft_behavior::Cursor;
use craft_theme::Srgba;
use craft_ui::contract::{Bind, Props as _, Show as _};
use craft_ui::runtime::cursor;
use craft_ui::testing::{Fixture, trial};
use egui::{Event, Id, vec2};

use super::{BAR, BLACK, ColorRamp, RampKind, RampPick, WHITE};
use crate::ui::eyedropper_cursor;

/// The pointer over each part of a ramp.
fn pointers(kind: RampKind, web_safe: bool, enabled: bool) -> Vec<Option<Cursor>> {
    let id = Rc::new(Cell::new(None::<Id>));
    let shown = Rc::clone(&id);
    let mut fixture = Fixture::new(move |ui| {
        let pick = RampPick::new(Srgba::rgb(0.5, 0.5, 0.5), false);
        let out = ColorRamp::new("Color ramp", kind, Bind::given(pick)).web_safe(web_safe).enabled(enabled).show(ui);
        shown.set(Some(out.edit.response.id));
    });
    fixture.room(vec2(320.0, 80.0));
    fixture.settle();
    let id = id.get().expect("the ramp is shown");
    [BAR, WHITE, BLACK]
        .into_iter()
        .map(|part| {
            let at = fixture.part_rect(id, part).expect("the part").center();
            fixture.frame(vec![Event::PointerMoved(at)]);
            fixture.idle(2);
            cursor::current(fixture.ctx())
        })
        .collect()
}

#[trial]
fn the_ramp_and_its_boxes_show_the_eyedropper() {
    let eyedropper = Some(Cursor::from(eyedropper_cursor()));
    for kind in [RampKind::Spectrum, RampKind::CmykSpectrum, RampKind::Grayscale, RampKind::Between] {
        for web_safe in [false, true] {
            for pointer in pointers(kind, web_safe, true) {
                assert_eq!(pointer, eyedropper, "{kind:?}, web safe: {web_safe}");
            }
        }
    }
}

#[trial]
fn a_disabled_ramp_keeps_the_arrow() {
    let eyedropper = Some(Cursor::from(eyedropper_cursor()));
    for pointer in pointers(RampKind::Spectrum, false, false) {
        assert_ne!(pointer, eyedropper);
    }
}
