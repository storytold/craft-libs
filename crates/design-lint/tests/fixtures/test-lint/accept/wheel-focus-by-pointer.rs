//! Tests of a root in which the wheel goes to the field under the pointer.

#[trial]
fn the_wheel_goes_by_the_pointer() {
    let mut h = harness(RootEnv::default().pointer_scoped_field_wheel(true));
    h.fixture.click(&h.target("X position")).type_text("130");
    assert!(close(h.number("X position"), 130.0));
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(close(h.number("Width"), 2.0));
}
