//! Wheels over the focused field, over something that is no field, and tests of where the wheel goes.

#[trial]
fn a_click_moves_the_focus_first() {
    h.type_into("Width", "1");
    h.type_into("X position", "130");
    let field = h.target("Width");
    h.fixture.click(&field);
    h.fixture.frame(vec![moved(field.center())]);
    h.fixture.frame(vec![wheel_lines(-1.0)]).idle(1);
    assert!(close(h.number("Width"), 0.0));
}

#[trial]
fn the_typed_field_keeps_the_focus() {
    h.type_into("X position", "130");
    h.type_into("Width", "1");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(-1.0)]).idle(1);
    assert!(close(h.number("Width"), 0.0));
}

/// The test reads the focused field, so it checks which of the two steps.
#[trial]
fn the_focused_field_takes_the_wheel_wherever_the_pointer_is() {
    h.type_into("Width", "10");
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(close(h.number("Width"), 10.0) && close(h.number("X position"), 131.0));
}

#[trial]
fn the_wheel_over_a_list_scrolls_it() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Presets").center()), wheel_lines(-3.0)]).settle();
    assert!(h.fixture.by_label("Last preset").is_some());
}

#[trial]
fn the_focus_moves_in_another_way() {
    h.type_into("Width", "1");
    let over = h.target("Width").center();
    h.type_into("X position", "130");
    h.fixture.key(Key::Tab, Modifiers::NONE);
    h.fixture.frame(vec![moved(over), wheel_lines(1.0)]).idle(1);
    h.type_into("X position", "140");
    focus_named(&mut h.fixture, "Width");
    h.fixture.frame(vec![moved(over), wheel_lines(1.0)]).idle(1);
    h.type_into("X position", "150");
    h.leave();
    h.fixture.frame(vec![moved(over), wheel_lines(1.0)]).idle(1);
    if linked {
        h.type_into("X position", "160");
    }
    h.fixture.frame(vec![moved(over), wheel_lines(1.0)]).idle(1);
    assert!(close(h.number("Width"), 4.0));
}

#[trial]
fn a_local_with_another_field() {
    h.type_into("Width", "1");
    h.type_into("X position", "130");
    let mut over = h.target("Width").center();
    over = h.target("X position").center();
    h.fixture.frame(vec![moved(over), wheel_lines(1.0)]).idle(1);
    let mut either = h.target("Width").center();
    if moved_away {
        either = away;
    }
    h.fixture.frame(vec![moved(either), wheel_lines(1.0)]).idle(1);
    assert!(close(h.number("Width"), 1.0));
}

#[trial]
fn the_fields_are_read_after_tab() {
    h.type_into("Width", "1");
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    h.fixture.key(Key::Tab, Modifiers::NONE);
    assert!(close(h.number("X position"), 131.0));
}

/// Each fixture has a focus of its own.
#[trial]
fn two_fixtures() {
    before.type_into("Width", "1");
    before.type_into("X position", "130");
    after.fixture.frame(vec![moved(after.target("Width").center()), wheel_lines(1.0)]).idle(1);
    before.fixture.frame(vec![wheel_lines(1.0)]).idle(1);
    assert!(close(after.number("Width"), 100.0));
    rig.left.type_into("X position", "130");
    rig.right.fixture.frame(vec![moved(rig.right.target("Width").center()), wheel_lines(1.0)]).idle(1);
    let mut h = harness();
    h.type_into("X position", "130");
    let mut h = harness();
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(close(h.number("Width"), 100.0));
}

/// A text field leaves the wheel to the panel around it.
#[trial]
fn text_typed_into_a_name() {
    h.type_into("Width", "1");
    h.type_into("Name", "Sample");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(-3.0)]).settle();
    assert!(h.scrolled());
}

/// With Command or Alt held, the wheel goes to the view under the pointer.
#[trial]
fn a_zoom_over_a_field() {
    h.type_into("Width", "1");
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center())]);
    h.fixture.frame(vec![Event::MouseWheel { unit, delta, phase, modifiers: Modifiers::COMMAND, source }]);
    h.fixture.frame(vec![Event::MouseWheel { unit, delta, phase, modifiers: Modifiers::ALT, source }]);
    h.fixture.frame(vec![Event::MouseWheel { unit, delta, phase, modifiers: Modifiers { alt: true, ..Modifiers::NONE }, source }]);
    h.fixture.hold(Modifiers::ALT);
    h.fixture.frame(vec![wheel_lines(1.0)]);
    h.type_into("X position", "140");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]);
    step_width(&mut h);
    h.fixture.hold(Modifiers::NONE);
    assert!(view.zoom() > 1.0);
}

/// The caller of a function or closure that turns the wheel reads the focused field.
#[trial]
fn the_caller_reads_the_focused_field() {
    step_width(&mut h);
    assert!(close(h.number("X position"), 131.0));
    let mut step = || {
        h.type_into("X position", "130");
        h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    };
    step();
    assert!(close(h.number("X position"), 131.0));
}

fn step_width(h: &mut Harness) {
    h.type_into("Width", "10");
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
}

/// A function or closure that the test calls after the wheel reads the focused field, also before it moves the focus.
#[trial]
fn a_function_reads_the_focused_field() {
    h.type_into("Width", "10");
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    check_x(&h);
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    check_and_clear(&mut h, "X position");
    h.type_into("X position", "130");
    let check = || assert!(close(h.number("X position"), 131.0));
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    check();
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center())]);
    step_and_check(&mut h);
}

fn check_x(h: &Harness) {
    assert!(close(h.number("X position"), 131.0));
}

fn check_and_clear(h: &mut Harness, label: &str) {
    assert!(close(h.number(label), 131.0));
    h.type_into(label, "0");
}

fn step_and_check(h: &mut Harness) {
    h.fixture.frame(vec![wheel_lines(1.0)]).idle(1);
    check_x(h);
}

impl Harness {
    fn type_into(&mut self, label: &str, text: &str) {
        let field = self.target(label);
        self.fixture.click(&field);
        self.fixture.key(Key::A, Modifiers::COMMAND);
        self.fixture.type_text(text);
        self.fixture.key(Key::Enter, Modifiers::NONE);
    }

    fn leave(&mut self) {
        self.fixture.key(Key::Escape, Modifiers::NONE);
    }
}

/// A click on another control leaves the stepped value in the field.
#[trial]
fn the_focused_field_is_read_after_a_click() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    h.fixture.click(&h.target("Height"));
    assert!(close(h.number("X position"), 131.0));
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    click_and_check(&mut h);
}

fn click_and_check(h: &mut Harness) {
    h.fixture.click(&h.target("Height"));
    check_x(h);
}

/// The test reads the X of the fixture whose wheel it turned, by itself or in a copy of its tree.
#[trial]
fn one_of_two_fixtures() {
    let mut left = harness();
    let mut right = harness();
    right.type_into("X position", "130");
    left.type_into("X position", "130");
    left.fixture.frame(vec![moved(left.target("Width").center()), wheel_lines(1.0)]).idle(1);
    check_x(&left);
    left.type_into("X position", "130");
    left.fixture.frame(vec![moved(left.target("Width").center()), wheel_lines(1.0)]).idle(1);
    let seen = left.fixture.tree();
    assert!(close(number(&seen, "X position"), 131.0));
}

/// A read on one branch counts for a wheel before the branches.
#[trial]
fn a_read_on_one_branch() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    if linked {
        assert!(close(h.number("X position"), 131.0));
    }
}

/// The function reads X after each of its wheels.
#[trial]
fn a_function_checks_each_wheel() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center())]);
    step_and_check_twice(&mut h);
}

fn step_and_check_twice(h: &mut Harness) {
    h.fixture.frame(vec![wheel_lines(1.0)]).idle(1);
    check_x(h);
    h.fixture.frame(vec![wheel_lines(1.0)]).idle(1);
    assert!(close(h.number("X position"), 132.0));
}

/// The second wheel of the function goes to a fixture of its own.
#[trial]
fn a_function_with_another_fixture() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center())]);
    step_both(&mut h);
}

fn step_both(h: &mut Harness) {
    h.fixture.frame(vec![wheel_lines(1.0)]).idle(1);
    check_x(h);
    let mut other = harness();
    other.fixture.frame(vec![moved(other.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(close(other.number("Width"), 100.0));
}

/// The digit goes after the stepped value.
#[trial]
fn text_after_the_stepped_value() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    h.fixture.type_text("5");
    assert!(close(h.number("X position"), 1315.0));
}

/// The functions click X and also tell the assertion what it shows.
#[trial]
fn functions_that_click_and_read_the_focused_field() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert_eq!(text_after_a_click(&mut h, "X position"), "131");
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(shows_after_a_click(&mut h, "X position"));
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(stepped_before_a_click(&mut h, "X position"));
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(click_beside(&mut h, "X position"));
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(click_at_the_value(&mut h, "X position"));
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(enter_text(&mut h, &h.target("X position").value));
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(click_target(&mut h, by_label(&h, "X position")));
}

/// The value is saved after the wheel, and the assertion checks it there.
#[trial]
fn a_value_saved_after_the_wheel() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    h.fixture.click(&h.target("Height"));
    let stepped = h.target("X position").value;
    assert_eq!(stepped, "131");
}

/// So does an assertion on a copy of it, on a number made from it, and in a function that saves the value itself.
#[trial]
fn copies_of_a_value_saved_after_the_wheel() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    h.fixture.click(&h.target("Height"));
    let stepped = h.target("X position").value;
    let copied = stepped.clone();
    assert_eq!(copied, "131");
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    h.fixture.click(&h.target("Height"));
    let stepped = h.target("X position").value.parse::<f64>().unwrap();
    let change = stepped - 130.0;
    assert!(close(change, 1.0));
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    h.fixture.click(&h.target("Height"));
    check_saved(&h);
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center())]);
    step_and_check_saved(&mut h);
}

fn check_saved(h: &Harness) {
    let stepped = h.target("X position").value;
    assert_eq!(stepped, "131");
}

fn step_and_check_saved(h: &mut Harness) {
    h.fixture.frame(vec![wheel_lines(1.0)]).idle(1);
    h.fixture.click(&h.target("Height"));
    let stepped = h.target("X position").value;
    assert_eq!(stepped, "131");
}

/// A closure checks the value that the code around it saved, also when another closure calls it.
#[trial]
fn closures_that_check_a_saved_value() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    h.fixture.click(&h.target("Height"));
    let stepped = h.target("X position").value;
    let check = || assert_eq!(stepped, "131");
    check();
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    h.fixture.click(&h.target("Height"));
    let stepped = h.target("X position").value;
    let check = || assert_eq!(stepped, "131");
    let check_all = || check();
    check_all();
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    h.fixture.click(&h.target("Height"));
    let stepped = h.target("X position").value;
    (0..1).for_each(|_| assert_eq!(stepped, "131"));
}

/// The caller gives the label of the control whose value a function saves.
#[trial]
fn a_function_that_saves_the_value_of_a_label() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    h.fixture.click(&h.target("Height"));
    check_saved_label(&h, "X position");
}

fn check_saved_label(h: &Harness, label: &str) {
    let stepped = h.target(label).value;
    assert_eq!(stepped, "131");
}

/// The offset of the click reads X.
#[trial]
fn a_value_in_the_offset_of_a_click() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(click_point(&mut h, h.target("X position").center() + vec2(h.target("X position").value.len() as f32, 0.0)));
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    h.fixture.click(&h.target("Height"));
    let stepped = h.target("X position").value;
    assert!(click_point(&mut h, h.target("X position").center() + vec2(stepped.len() as f32, 0.0)));
}

fn click_point(h: &mut Harness, point: Pos2) -> bool {
    h.fixture.click_at(point);
    h.fixture.settled()
}

fn click_target(h: &mut Harness, target: Target) -> bool {
    h.fixture.click(&target);
    h.fixture.settled()
}

fn by_label(h: &Harness, label: &str) -> Target {
    let target = h.target(label);
    assert_eq!(target.value, "131");
    target
}

fn click_beside(h: &mut Harness, label: &str) -> bool {
    let point = h.target(label).center() + vec2(h.target(label).value.len() as f32, 0.0);
    h.fixture.click_at(point);
    h.fixture.settled()
}

fn click_at_the_value(h: &mut Harness, label: &str) -> bool {
    h.fixture.click_at(h.target(label).center() + vec2(h.number(label) as f32, 0.0));
    h.fixture.settled()
}

fn enter_text(h: &mut Harness, text: &str) -> bool {
    h.fixture.type_text(text);
    h.fixture.settled()
}

fn stepped_before_a_click(h: &mut Harness, label: &str) -> bool {
    let Ok(value) = h.target(label).value.parse::<f64>() else { return false };
    h.fixture.click(&h.target(label));
    close(value, 131.0)
}

fn text_after_a_click(h: &mut Harness, label: &str) -> String {
    let field = h.target(label);
    h.fixture.click(&field);
    h.fixture.text_of(&field)
}

fn shows_after_a_click(h: &mut Harness, label: &str) -> bool {
    h.fixture.click(&h.target(label));
    h.fixture.by_label(&format!("{label}: 131")).is_some()
}

/// A local names the X of the fixture with the wheel.
#[trial]
fn a_target_of_the_same_fixture() {
    let mut left = harness();
    let mut right = harness();
    right.type_into("X position", "130");
    left.type_into("X position", "130");
    left.fixture.frame(vec![moved(left.target("Width").center()), wheel_lines(1.0)]).idle(1);
    let field = left.target("X position");
    assert_eq!(field.value, "131");
    left.type_into("X position", "130");
    left.fixture.frame(vec![moved(left.target("Width").center()), wheel_lines(1.0)]).idle(1);
    let field = left.target("X position");
    let shown = field.value;
    assert_eq!(shown, "131");
}

/// The functions take both fixtures, and read the X of the one with the wheel.
#[trial]
fn functions_that_take_two_fixtures() {
    let mut left = harness();
    let mut right = harness();
    right.type_into("X position", "130");
    left.type_into("X position", "130");
    left.fixture.frame(vec![moved(left.target("Width").center()), wheel_lines(1.0)]).idle(1);
    check_second(&right, &left);
    left.type_into("X position", "130");
    left.fixture.frame(vec![moved(left.target("Width").center()), wheel_lines(1.0)]).idle(1);
    check_second_label(&right, &left, "X position");
    left.type_into("X position", "130");
    left.fixture.frame(vec![moved(left.target("Width").center()), wheel_lines(1.0)]).idle(1);
    check_both(&left, &right, "X position");
    left.type_into("X position", "130");
    left.fixture.frame(vec![moved(left.target("Width").center())]);
    step_second(&mut left, &mut right);
    left.type_into("X position", "130");
    left.fixture.frame(vec![moved(left.target("Width").center())]);
    step_second(&mut right, &mut left);
    check_x(&left);
}

fn check_second(left: &Harness, right: &Harness) {
    assert!(close(left.number("Width"), 100.0));
    assert!(close(right.number("X position"), 131.0));
}

fn check_second_label(left: &Harness, right: &Harness, label: &str) {
    assert!(close(left.number("Width"), 100.0));
    assert!(close(right.number(label), 131.0));
}

fn check_both(left: &Harness, right: &Harness, label: &str) {
    assert!(close(left.number(label), right.number(label) + 1.0));
}

fn step_second(left: &mut Harness, right: &mut Harness) {
    right.fixture.frame(vec![wheel_lines(1.0)]).idle(1);
    assert!(close(left.number("Width"), 100.0));
}

/// What the test reads is not the fixture with the wheel by its name, but can show the same field.
#[trial]
fn values_that_share_a_fixture() {
    let app = open_app();
    let mut rig = mount(app.clone());
    rig.type_into("X position", "130");
    rig.fixture.frame(vec![moved(rig.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(close(app.number("X position"), 131.0));
    let mut log = Log::new();
    rig.type_into("X position", "130");
    rig.fixture.frame(vec![moved(rig.target("Width").center()), wheel_lines(1.0)]).idle(1);
    log.record(&rig);
    assert!(close(log.number("X position"), 131.0));
    let mut copy = Log::new();
    rig.type_into("X position", "130");
    rig.fixture.frame(vec![moved(rig.target("Width").center()), wheel_lines(1.0)]).idle(1);
    record_into(&mut copy, &rig);
    assert!(close(copy.number("X position"), 131.0));
    let mut last = Log::new();
    rig.type_into("X position", "130");
    rig.fixture.frame(vec![moved(rig.target("Width").center()), wheel_lines(1.0)]).idle(1);
    last.tree = rig.fixture.tree();
    assert!(close(last.number("X position"), 131.0));
    let shared = open_app();
    let mut other = harness();
    attach(&mut other, &shared);
    other.type_into("X position", "130");
    other.fixture.frame(vec![moved(other.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(close(shared.number("X position"), 131.0));
    let shown = open_app();
    let handle = shown.clone();
    let mut third = mount(handle);
    third.type_into("X position", "130");
    third.fixture.frame(vec![moved(third.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(close(shown.number("X position"), 131.0));
    let drawn = open_app();
    let draw = || drawn.show();
    let mut fourth = mount(draw);
    fourth.type_into("X position", "130");
    fourth.fixture.frame(vec![moved(fourth.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(close(drawn.number("X position"), 131.0));
}

fn record_into(copy: &mut Log, h: &Harness) {
    copy.tree = h.fixture.tree();
}

/// The function reads X in the document that the fixture shows.
fn a_parameter_that_shares_a_fixture(h: &mut Harness, document: &Document) {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(close(document.number("X position"), 131.0));
}

/// The place that another function finds holds the value of X, and the closures read the X that their function takes.
#[trial]
fn functions_that_read_the_focused_field_through_another_one() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(click_the_end(&mut h, "X position"));
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(shows_in_a_closure(&h, "X position"));
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(click_and_match_in_a_closure(&mut h, "X position"));
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(click_the_value_in_a_closure(&mut h, "X position"));
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    h.fixture.frame(vec![moved(beside_width(&h))]);
}

fn x_offset(h: &Harness) -> f32 {
    h.number("X position") as f32
}

fn beside_width(h: &Harness) -> Pos2 {
    h.target("Width").center() + vec2(x_offset(h), 0.0)
}

fn end_of(h: &Harness, label: &str) -> Pos2 {
    let field = h.target(label);
    field.center() + vec2(field.value.len() as f32, 0.0)
}

fn click_the_end(h: &mut Harness, label: &str) -> bool {
    h.fixture.click_at(end_of(h, label));
    h.fixture.settled()
}

fn shows_in_a_closure(h: &Harness, label: &str) -> bool {
    let shows = |text: &str| h.target(label).value == text;
    shows("131")
}

fn click_and_match_in_a_closure(h: &mut Harness, label: &str) -> bool {
    let mut click = |wide: bool| {
        h.fixture.click(&h.target(label));
        matches!(h.fixture.text_at(label), Some("131") if wide)
    };
    click(true)
}

fn click_the_value_in_a_closure(h: &mut Harness, label: &str) -> bool {
    let mut click = || h.fixture.click_at(h.target(label).center() + vec2(scale(label), 0.0));
    click();
    h.fixture.settled()
}

/// `scale` gets the label of X in another form.
#[trial]
fn functions_that_give_the_changed_label_to_another_one() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(click_by_the_trimmed_label(&mut h, "X position"));
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(click_by_a_part_of_the_label(&mut h, "X position"));
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(click_by_the_formatted_label(&mut h, "X position"));
}

fn click_by_the_trimmed_label(h: &mut Harness, label: &str) -> bool {
    let mut click = || h.fixture.click_at(h.target(label).center() + vec2(scale(label.trim()), 0.0));
    click();
    h.fixture.settled()
}

fn click_by_a_part_of_the_label(h: &mut Harness, label: &str) -> bool {
    h.fixture.click_at(h.target(label).center() + vec2(scale(&label[..1]), 0.0));
    h.fixture.settled()
}

fn click_by_the_formatted_label(h: &mut Harness, label: &str) -> bool {
    h.fixture.click_at(h.target(label).center() + vec2(scale(&format!("{}", label)), 0.0));
    h.fixture.settled()
}

/// The pointer is over X, whatever label the function takes.
#[trial]
fn a_function_that_finds_the_focused_field_for_every_label() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(x_place(&h, "Width")), wheel_lines(1.0)]).idle(1);
    assert!(close(h.number("Width"), 10.0));
}

fn x_place(h: &Harness, _beside: &str) -> Pos2 {
    h.target("X position").center()
}

/// `find` looks for a digit in the value of X, and for no control.
#[trial]
fn a_digit_found_in_the_value() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(click_point(&mut h, h.target("Width").center() + vec2(first_one(&h).unwrap_or_default() as f32, 0.0)));
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(click_point(&mut h, h.target("Width").center() + vec2(first_one_of_the_digits(&h).unwrap_or_default() as f32, 0.0)));
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    h.fixture.click(&h.target("Height"));
    let at = h.target("X position").value.find("131");
    assert_eq!(at, Some(0));
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    h.fixture.click(&h.target("Height"));
    let stepped = h.target("X position").value;
    let at = stepped.find("131");
    assert_eq!(at, Some(0));
}

fn first_one(h: &Harness) -> Option<usize> {
    h.number("X position").to_string().find("1")
}

fn digits(h: &Harness) -> String {
    let stepped = h.number("X position");
    stepped.to_string()
}

fn first_one_of_the_digits(h: &Harness) -> Option<usize> {
    digits(h).find("1")
}
