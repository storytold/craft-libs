//! An earlier hint reader and a tooltip on plain text.

use craft_ui::contract::tooltip::hovered_hint;
use craft_ui::contract::{Props as _, Show as _};
use craft_ui::display::Text;
use craft_ui::testing::{Fixture, pointer, trial};
use std::cell::Cell;
use std::rc::Rc;

#[trial]
fn a_pointer_resting_on_plain_text_keeps_its_hint_without_repeated_passes() {
    const HINT: &str = "All files are up to date";
    let seen = Rc::new(Cell::new(false));
    let reader = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        reader.set(hovered_hint(ui.ctx()).as_deref() == Some(HINT));
        Text::new("Ready").tooltip(HINT).show(ui);
    });
    fixture.settle();
    let idle = fixture.passes();
    let text = fixture.by_label("Ready").expect("the status text is shown");
    fixture.frame(vec![pointer::moved(text.center())]);
    assert!(seen.get(), "the reader shows the hint on arrival");
    fixture.idle(1);
    assert!(seen.get(), "the earlier reader still sees the hint");
    assert_eq!(fixture.passes(), idle, "resting on the text costs no extra pass");
    fixture.frame(vec![pointer::gone()]);
    assert!(!seen.get(), "the hint clears when the pointer leaves");
}
