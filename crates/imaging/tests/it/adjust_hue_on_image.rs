//! Host-owned Hue/Saturation on-image arming, independent of adjustment values.
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::{Mixed, PointerButton};
use craft_imaging::ui::adjust::{HostedAdjustDialog, HueSaturation, HueSaturationEditor};
use craft_ui::canvas::Canvas;
use craft_ui::contract::{Bind, ShowContainer as _};
use craft_ui::dialog::DialogHost;
use craft_ui::testing::{Fixture, trial};
use egui::vec2;

#[trial]
fn hue_on_image_is_opt_in_and_keeps_values_and_range_bounds() {
    let original = HueSaturation::default();
    let mut ordinary = Fixture::new(move |ui| {
        HueSaturationEditor::new("Hue/Saturation", Bind::given(original)).show(ui);
    });
    ordinary.room(vec2(400.0, 640.0));
    ordinary.settle();
    assert!(ordinary.by_label("Adjust on image").is_none());

    let state = Rc::new(RefCell::new((original, false, Some(2))));
    let held = Rc::clone(&state);
    let mut offered = Fixture::new(move |ui| {
        let mut state = held.borrow_mut();
        let (value, armed, range) = &mut *state;
        let out = HueSaturationEditor::new("Hue/Saturation", Bind::bound(value)).range(*range).drag_on_image(*armed, None).show(ui);
        *range = out.shown_range;
        if let Some(next) = out.drag_on_image_changed {
            *armed = next;
        }
        assert!(out.edit.events.is_empty(), "arming does not edit the adjustment");
    });
    offered.room(vec2(400.0, 640.0));
    offered.settle();
    for expected in [false, true, false] {
        let toggle = offered.by_label("Adjust on image").expect("offered toggle");
        assert_eq!(offered.tree().toggled_of(toggle.node), Some(Mixed::Same(expected)));
        let master = offered.by_label("Master").expect("Master swatch");
        assert!(toggle.rect.right() <= master.rect.left(), "tool precedes swatches");
        assert_eq!(*state.borrow(), (original, expected, Some(2)));
        offered.click(&toggle).settle();
    }
}

#[trial]
fn hue_on_image_passes_primary_drags_only_while_armed() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let canvas = Rc::new(Cell::new(None));
    let document = Rc::clone(&canvas);
    let dragged = Rc::new(Cell::new(false));
    let observed = Rc::clone(&dragged);
    let mut fixture = Fixture::new(move |ui| {
        let out = Canvas::new("Document").show(ui, |_, _| {}).output;
        document.set(Some((out.response.id, out.response.rect.left_center() + vec2(60.0, 0.0))));
        let phase = out.press.phase;
        if phase.is_drag() && phase.start().is_some_and(|start| start.button == PointerButton::Primary) {
            observed.set(true);
        }
        shown.borrow_mut().run(ui);
    });
    fixture.room(vec2(1400.0, 1000.0)).settle();
    let (id, at) = canvas.get().expect("document canvas");
    let armed = Cell::new(false);
    let dialog = HostedAdjustDialog::<HueSaturation>::new(
        "image.adjustments.hueSaturation",
        "Hue/Saturation",
        HueSaturation::default(),
        move |ui, value, cx| {
            let out =
                HueSaturationEditor::new("Hue/Saturation", Bind::bound(value)).context(cx.context).drag_on_image(armed.get(), cx.canvas).show(ui);
            if let Some(next) = out.drag_on_image_changed {
                armed.set(next);
            }
            None
        },
    )
    .canvas(id);
    host.borrow_mut().open(dialog);
    fixture.idle(10);
    for expected in [false, true, false] {
        let toggle = fixture.by_label("Adjust on image").expect("on-image tool");
        assert_eq!(fixture.tree().toggled_of(toggle.node), Some(Mixed::Same(expected)));
        dragged.set(false);
        fixture.drag_at(at, vec2(40.0, 10.0)).settle();
        assert_eq!(dragged.get(), expected, "canvas primary drag with armed={expected}");
        fixture.click(&toggle).settle();
    }
}
