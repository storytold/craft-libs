//! Vertical placement of the line in a control.

use craft_theme::ControlSize;
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Entry, Props as _, Show as _};
use craft_ui::pickers::Select;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{NumberField, TextField};
use std::cell::RefCell;
use std::rc::Rc;

/// The single line of a button, select, text field and number field sits at the vertical centre of its box, at either
/// control size. Guards against a field style whose padding put the top inset where the end inset belongs, a select that
/// painted top aligned, and a text part that took the host's egui `interact_size` as its least height: an app's own
/// egui theme sets it taller than a small field, and the text then sat low.
#[trial]
fn a_single_line_is_centred_in_its_control() {
    let boxes: Rc<RefCell<Vec<(&'static str, egui::Rect)>>> = Rc::default();
    let b = boxes.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut v = b.borrow_mut();
        v.clear();
        ui.spacing_mut().interact_size = egui::vec2(24.0, 32.0);
        v.push(("button", Button::new("Hamburg").show(ui).rect));
        let entries = [Entry::new(0u8, "Hamburg"), Entry::new(1, "Multiply")];
        let mut mode = 0u8;
        v.push(("select", Select::new("Blend", Bind::bound(&mut mode), &entries).show(ui).response.rect));
        let mut t = String::from("Hamburg");
        v.push(("text", TextField::new("T", Bind::bound(&mut t)).show(ui).response.rect));
        v.push(("number", NumberField::new("N", Bind::bound(&mut Some(12.0f64))).show(ui).response.rect));
        v.push(("small text", TextField::new("S", Bind::bound(&mut t)).size(ControlSize::Sm).show(ui).response.rect));
        v.push(("small number", NumberField::new("M", Bind::bound(&mut Some(12.0f64))).size(ControlSize::Sm).show(ui).response.rect));
    });
    fixture.settle();
    fixture.idle(3);
    for (name, r) in boxes.borrow().iter() {
        let text = fixture.texts().iter().find(|text| r.contains_rect(text.rect)).unwrap_or_else(|| panic!("{name} paints no text"));
        let (above, below) = (text.rect.top() - r.top(), r.bottom() - text.rect.bottom());
        assert!((above - below).abs() < above.min(below), "{name}: {above} above the text, {below} below it");
    }
}

/// A centred plain text field keeps its editable string in the middle in either direction,
/// while an ordinary text field keeps the default start alignment.
#[trial]
fn a_plain_text_field_can_centre_its_editable_value() {
    for direction in [craft_i18n::Direction::Ltr, craft_i18n::Direction::Rtl] {
        let fields: Rc<RefCell<Vec<egui::Rect>>> = Rc::default();
        let recorded = fields.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut boxes = recorded.borrow_mut();
            boxes.clear();
            let mut value = String::from("17");
            let (a, _) = ui.allocate_exact_size(egui::vec2(180.0, 32.0), egui::Sense::hover());
            boxes.push(TextField::new("Centred", Bind::bound(&mut value)).centred().show_at(ui, a).response.rect);
            let (b, _) = ui.allocate_exact_size(egui::vec2(180.0, 32.0), egui::Sense::hover());
            boxes.push(TextField::new("Default", Bind::bound(&mut value)).show_at(ui, b).response.rect);
        });
        fixture.direction(direction).settle();
        fixture.idle(3);
        let rects = fields.borrow();
        let text =
            |r: egui::Rect| fixture.texts().iter().find(|t| t.text == "17" && r.contains_rect(t.rect)).expect("the field paints its value").rect;
        let centered = text(rects[0]);
        let default = text(rects[1]);
        assert!((centered.center().x - rects[0].center().x).abs() <= 1.0, "{direction:?}: {centered:?} in {:?}", rects[0]);
        assert!((default.center().x - rects[1].center().x).abs() > 5.0, "default remains start-aligned: {direction:?}");
    }
}
