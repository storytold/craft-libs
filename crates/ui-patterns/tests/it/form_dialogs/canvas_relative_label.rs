//! Canvas Size's checkbox under Width and Height reads "Relative to current dimension", as the reference application's
//! does, and still switches the fields between the size and the change in size (photocraft#14585).

use craft_behavior::PixelSize;
use craft_ui::dialog::{DialogHost, StackDialog};
use craft_ui::patterns::form_dialogs::{CanvasSize, CanvasSizeValues, HostedCanvasSize};
use craft_ui::testing::{Fixture, trial};
use egui::vec2;
use std::cell::RefCell;
use std::rc::Rc;

/// A 400 x 300 px document.
const SIZE: PixelSize = PixelSize::new(400, 300);

#[trial]
fn the_relative_checkbox_reads_relative_to_current_dimension_and_converts_the_fields() {
    let mut host = DialogHost::new();
    #[allow(clippy::redundant_closure, reason = "the builder must be generic over the bind's lifetime")]
    let dialog = HostedCanvasSize::new(CanvasSizeValues::new(SIZE), |values| CanvasSize::new(values));
    host.open(dialog);
    let host = Rc::new(RefCell::new(host));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(vec2(1400.0, 1000.0)).idle(10);
    let fields = |host: &Rc<RefCell<DialogHost>>| {
        host.borrow_mut().get_mut::<HostedCanvasSize>().and_then(|dialog| dialog.json_fields()).expect("Canvas Size is open")
    };

    assert!(fixture.by_label("Relative").is_none(), "the short label is gone");
    let check = fixture.by_label("Relative to current dimension").expect("the checkbox reads the reference wording");
    assert_eq!(fields(&host)["width"].as_f64(), Some(400.0), "the fields hold the size before the checkbox is on");

    fixture.click(&check).idle(4);
    let on = fields(&host);
    assert_eq!(on["relative"].as_bool(), Some(true), "a click turns Relative on");
    assert_eq!((on["width"].as_f64(), on["height"].as_f64()), (Some(0.0), Some(0.0)), "the fields hold the change in size");

    fixture.click(&check).idle(4);
    let off = fields(&host);
    assert_eq!(off["relative"].as_bool(), Some(false), "a second click turns it off");
    assert_eq!((off["width"].as_f64(), off["height"].as_f64()), (Some(400.0), Some(300.0)), "the fields hold the size again");
}
