//! craft-draw's `transform_fields.rs`, whose wheel stepped X while the test expected W to step.

#[trial]
fn a_box_made_flat_again_by_an_undo_opens_again() {
    for pick in [false, true] {
        h.type_into("Width", "1");
        h.type_into("X position", "130");
        let over = h.target("Width").center();
        h.fixture.frame(vec![moved(over)]);
        h.fixture.frame(vec![wheel_lines(-1.0)]);
        h.fixture.frame(vec![wheel_lines(-1.0)]).idle(1);
        assert!(close(h.number("Width"), -1.0), "pick {pick}: {}", h.number("Width"));
        h.type_into("Width", "25");
    }
}

#[trial]
fn a_field_read_as_a_number() {
    let field = fixture.by_label("Size").expect("the size field");
    fixture.click(&field).type_text("12");
    let leading = fixture.by_label("Leading").expect("the leading field").rect;
    fixture.frame(vec![moved(leading.center() + vec2(2.0, 0.0)), wheel_lines(1.0)]).settle();
    assert_eq!(number(&fixture, "Leading"), 15.0);
}

/// Each helper leaves its field focused, and a helper turns the wheel.
#[trial]
fn through_helpers() {
    let mut retype = |label: &str, text: &str| h.type_into(label, text);
    retype("Height", "10");
    retype("Width", "10");
    wheel_over(&mut h.fixture, "Height", 1.0);
    assert!(close(h.number("Height"), 11.0));
    if linked {
        h.type_into("Width", "20");
    } else {
        h.type_into("Width", "30");
    }
    h.fixture.frame(vec![Event::PointerMoved(h.target("Height").center())]);
    h.fixture.frame(vec![Event::MouseWheel { unit, delta, phase, modifiers: Modifiers::NONE, source }]);
    assert!(close(h.number("Height"), 12.0));
}

/// The wheel over the list goes to X too, and the message of an assertion does not read X.
#[trial]
fn after_a_list() {
    h.type_into("Width", "10");
    clear(&mut h, "Offset");
    h.fixture.frame(vec![moved(h.target("Presets").center()), wheel_lines(-3.0)]);
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(close(h.number("Width"), 11.0), "Offset");
}

fn clear(h: &mut Harness, label: &str) {
    let field = h.target(label);
    h.fixture.click(&field).type_text("0");
}

impl Harness {
    /// Replaces the text of the field named `label` with `text` and commits it with Enter.
    fn type_into(&mut self, label: &str, text: &str) {
        let field = self.target(label);
        self.fixture.click(&field);
        self.fixture.key(Key::A, Modifiers::COMMAND);
        self.fixture.type_text(text);
        self.fixture.key(Key::Enter, Modifiers::NONE);
        self.fixture.idle(3);
    }
}

fn wheel_over(fixture: &mut Fixture, label: &str, lines: f32) {
    let over = fixture.by_label(label).expect("the field").center();
    fixture.frame(vec![moved(over)]).frame(vec![wheel_lines(lines)]).idle(1);
}

/// An event that waits in a local turns nothing yet, and the angle is only read.
#[trial]
fn a_field_that_a_method_reads() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Angle").center())]);
    let later = wheel_lines(-1.0);
    h.fixture.frame(vec![notch()]).idle(1);
    assert!(close(h.number("Angle"), 31.0));
}

fn notch() -> Event {
    wheel_lines(1.0)
}

impl Harness {
    fn number(&self, label: &str) -> f64 {
        self.target(label).value.parse().expect("a number")
    }
}
