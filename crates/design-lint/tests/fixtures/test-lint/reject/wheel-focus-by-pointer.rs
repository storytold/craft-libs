//! A file in which only one of the tests has a root that sends the wheel to the field under the pointer.

#[trial]
fn the_wheel_goes_by_the_pointer() {
    let mut h = scoped();
    h.fixture.click(&h.target("X position")).type_text("130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(close(h.number("Width"), 2.0));
}

fn scoped() -> Harness {
    harness(RootEnv::default().pointer_scoped_field_wheel(true))
}

#[trial]
fn the_wheel_goes_to_the_focused_field() {
    let mut h = harness(RootEnv::default());
    h.fixture.click(&h.target("X position")).type_text("130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(close(h.number("Width"), 2.0));
}

/// The caller can give it either root.
fn step_width(h: &mut Harness) {
    h.fixture.click(&h.target("X position")).type_text("130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    h.fixture.click(&h.target("X position")).type_text("0");
}
