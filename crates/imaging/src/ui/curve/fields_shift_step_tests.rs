use super::{Curve, CurveEditor};
use craft_theme::{Contrast, Mode};
use craft_ui::contract::Bind;
use craft_ui::testing::{Fixture, style, trial};
use egui::{Key, Modifiers, vec2};
use std::cell::RefCell;
use std::rc::Rc;

#[trial]
fn shift_arrows_add_ten_to_the_current_input_and_output() {
    let curve = Rc::new(RefCell::new(Curve::smooth(vec![[0.0, 0.0], [128.0, 160.0], [255.0, 255.0]])));
    let shown = curve.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = CurveEditor::new("Curve", Bind::bound(&mut *shown.borrow_mut())).selection(Some(1)).show(ui);
    });
    let unit = style::tokens(Mode::Light, Contrast::Standard).size.plot.width;
    fixture.room(vec2(unit * 5.0, unit * 7.0));
    fixture.settle();
    let middle = || curve.borrow().points().expect("a point curve")[1];

    let input = fixture.by_label("Input").expect("the input field");
    fixture.click(&input).settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(middle(), [127.0, 160.0]);
    fixture.key(Key::ArrowDown, Modifiers::SHIFT).settle();
    assert_eq!(middle(), [117.0, 160.0]);

    let output = fixture.by_label("Output").expect("the output field");
    fixture.click(&output).settle();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(middle(), [117.0, 161.0]);
    fixture.key(Key::ArrowUp, Modifiers::SHIFT).settle();
    assert_eq!(middle(), [117.0, 171.0]);

    for _ in 0..9 {
        fixture.key(Key::ArrowUp, Modifiers::SHIFT).settle();
    }
    assert_eq!(middle(), [117.0, 255.0]);
}
