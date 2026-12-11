//! Keyboard commits in Canvas Size keep the field and resulting pixel size in agreement.

use craft_behavior::PixelSize;
use craft_ui::contract::Bind;
use craft_ui::dialog::{DialogHost, DialogResult, StackDialog};
use craft_ui::patterns::form_dialogs::{CanvasSize, CanvasSizeValues, HostedCanvasSize};
use craft_ui::runtime::env::UnitKind;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// A 400 × 300 px document at the dialog's default 72 ppi, measured in photocraft#14580.
const SIZE: PixelSize = PixelSize::new(400, 300);

fn build_canvas(values: Bind<'_, CanvasSizeValues>) -> CanvasSize<'_> {
    CanvasSize::new(values)
}

fn check_fields(unit: UnitKind, relative: bool, cases: &[(&str, &str, f64)], expected: PixelSize) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let values = CanvasSizeValues::new(SIZE).unit(unit).relative(relative);
    host.borrow_mut().open(HostedCanvasSize::new(values, build_canvas));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(vec2(1400.0, 1000.0)).idle(10);

    for &(field, input, expected_value) in cases {
        let label = if field == "width" { "Width" } else { "Height" };
        let number = fixture.by_label(label).expect("the size field");
        fixture.click(&number).idle(2);
        fixture.key(Key::A, Modifiers::COMMAND).type_text(input).key(Key::Tab, Modifiers::NONE).idle(4);
        let fields = host
            .borrow_mut()
            .get_mut::<HostedCanvasSize>()
            .and_then(|dialog| dialog.json_fields())
            .expect("Canvas Size stays open after the keyboard commit");
        assert_eq!(fields[field].as_f64(), Some(expected_value), "{unit:?}, relative={relative}, {field} typed {input}");
    }

    let ok = fixture.by_label("OK").expect("the clamped size needs no alert");
    fixture.click(&ok).idle(4);
    let size = host.borrow_mut().take::<HostedCanvasSize>().and_then(DialogResult::ok).map(|result| result.size);
    assert_eq!(size, Some(expected), "the accepted pixel size follows the displayed fields");
}

#[trial]
fn relative_canvas_fields_clamp_to_the_result_size_in_pixels_and_percent() {
    check_fields(
        UnitKind::Pixels,
        true,
        &[("width", "-399", -399.0), ("width", "-400", -399.0), ("width", "-1000", -399.0), ("width", "-5", -5.0), ("height", "300000", 299_700.0)],
        PixelSize::new(395, 300_000),
    );
    check_fields(
        UnitKind::Percent,
        true,
        &[("width", "-100", -99.75), ("width", "-1.25", -1.25), ("height", "110000", 99_900.0)],
        PixelSize::new(395, 300_000),
    );
}

#[trial]
fn absolute_canvas_fields_keep_their_existing_clamps() {
    check_fields(UnitKind::Pixels, false, &[("width", "0", 1.0), ("width", "-5", 1.0), ("height", "300001", 300_000.0)], PixelSize::new(1, 300_000));
    check_fields(
        UnitKind::Percent,
        false,
        &[("width", "0", 0.25), ("width", "0.001", 0.25), ("width", "99999", 75_000.0)],
        PixelSize::new(300_000, 300),
    );
}
