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

/// Neither the test nor the function it calls reads X after the wheel.
#[trial]
fn a_function_reads_the_wrong_field() {
    step_width(&mut h);
    check_width(&h);
}

fn step_width(h: &mut Harness) {
    h.type_into("Width", "10");
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
}

fn check_width(h: &Harness) {
    assert!(close(h.number("Width"), 11.0));
}

/// Released and other modifiers leave the wheel to the focused field.
#[trial]
fn without_a_view_key() {
    h.type_into("Width", "10");
    h.type_into("X position", "130");
    h.fixture.hold(Modifiers::ALT).hold(Modifiers::NONE);
    h.fixture.frame(vec![moved(h.target("Width").center()), trackpad(-60.0)]).idle(1);
    h.type_into("X position", "140");
    h.fixture.frame(vec![moved(h.target("Width").center())]);
    h.fixture.frame(vec![Event::MouseWheel {
        unit,
        delta,
        phase,
        modifiers: Modifiers { alt: false, ctrl: false, shift: true, mac_cmd: false, command: false },
        source,
    }]);
    assert!(close(h.number("Width"), 12.0));
}

/// Nothing reads X after the wheel of a closure, whether it runs or not.
#[trial]
fn in_a_closure() {
    let mut step = || {
        h.type_into("X position", "130");
        h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    };
    step();
    let unused = || {
        h.type_into("X position", "130");
        h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    };
    assert!(close(h.number("Width"), 12.0));
}

/// The function lets go of Alt before its wheel.
#[trial]
fn after_a_function_lets_go() {
    h.type_into("X position", "130");
    h.fixture.hold(Modifiers::ALT);
    h.fixture.frame(vec![moved(h.target("Width").center())]);
    let_go_and_step(&mut h);
    assert!(close(h.number("Width"), 12.0));
}

fn let_go_and_step(h: &mut Harness) {
    h.fixture.hold(Modifiers::NONE);
    h.fixture.frame(vec![wheel_lines(1.0)]).idle(1);
}

/// The wheel is more calls away than the rule follows.
#[trial]
fn through_many_functions() {
    step_6(&mut h);
    assert!(close(h.number("Width"), 12.0));
}

fn step_6(h: &mut Harness) {
    step_5(h);
}

fn step_5(h: &mut Harness) {
    step_4(h);
}

fn step_4(h: &mut Harness) {
    step_3(h);
}

fn step_3(h: &mut Harness) {
    step_2(h);
}

fn step_2(h: &mut Harness) {
    step_1(h);
}

fn step_1(h: &mut Harness) {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
}

/// The test reads the X of another fixture that it built and drove.
#[trial]
fn a_read_of_another_fixture() {
    let mut left = harness();
    let mut right = harness();
    right.type_into("X position", "130");
    left.type_into("X position", "130");
    left.fixture.frame(vec![moved(left.target("Width").center()), wheel_lines(1.0)]).idle(1);
    check_x(&right);
    assert!(close(left.number("Width"), 2.0));
}

fn check_x(h: &Harness) {
    assert!(close(h.number("X position"), 131.0));
}

/// Only the branch without the wheel reads X.
#[trial]
fn a_read_on_another_branch() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center())]);
    if linked {
        h.fixture.frame(vec![wheel_lines(1.0)]).idle(1);
        assert!(close(h.number("Width"), 2.0));
    } else {
        assert!(close(h.number("X position"), 130.0));
    }
}

/// The pointer moves over X, and nothing reads the value.
#[trial]
fn a_pointer_over_the_focused_field() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    h.fixture.frame(vec![moved(h.target("X position").center())]);
    assert!(close(h.number("Width"), 2.0));
}

/// The function reads X between its two wheels, and nothing reads it after the second one.
#[trial]
fn a_function_turns_the_wheel_twice() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center())]);
    step_check_step(&mut h);
    assert!(close(h.number("Width"), 2.0));
}

fn step_check_step(h: &mut Harness) {
    h.fixture.frame(vec![wheel_lines(1.0)]).idle(1);
    check_x(h);
    h.fixture.frame(vec![wheel_lines(1.0)]).idle(1);
}

/// X takes another value before the test reads it.
#[trial]
fn a_field_typed_over() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    h.fixture.click(&h.target("Height"));
    h.type_into("X position", "5");
    assert!(close(h.number("X position"), 5.0));
}

/// The message of an assertion checks nothing.
#[trial]
fn only_the_message_reads_the_focused_field() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(close(h.number("Width"), 2.0), "X is {}", h.number("X position"));
}

/// The function turns the wheel on one branch and reads X on the other, or types over X after its wheel.
#[trial]
fn functions_that_check_no_wheel() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center())]);
    step_or_check(&mut h);
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center())]);
    step_and_type_over(&mut h);
    assert!(close(h.number("X position"), 5.0));
}

fn step_or_check(h: &mut Harness) {
    if linked {
        h.fixture.frame(vec![wheel_lines(1.0)]).idle(1);
    } else {
        check_x(h);
    }
}

fn step_and_type_over(h: &mut Harness) {
    h.fixture.frame(vec![wheel_lines(1.0)]).idle(1);
    h.type_into("X position", "5");
}

/// The assertions name X only for a function that clicks it and a closure that points at it.
#[trial]
fn functions_that_only_aim_at_the_focused_field() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(click_there(&mut h, "X position"));
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    let point = |label: &str| h.fixture.frame(vec![moved(h.target(label).center())]).settled();
    assert!(point("X position"));
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(click_place(&mut h, h.target("X position").rect.center()));
}

fn click_place(h: &mut Harness, place: Pos2) -> bool {
    h.fixture.click_at(place);
    h.fixture.settled()
}

fn click_there(h: &mut Harness, label: &str) -> bool {
    click_field(h, label)
}

fn click_field(h: &mut Harness, label: &str) -> bool {
    let field = h.target(label);
    h.fixture.click(&field);
    h.fixture.settled()
}

/// Beside its center, with its value from before the wheel, and in the message of an assertion.
#[trial]
fn assertions_that_name_the_focused_field_and_do_not_read_it() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(click_place(&mut h, h.target("X position").center() + vec2(2.0, 0.0)));
    h.type_into("X position", "130");
    let before = h.number("X position");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    h.fixture.click(&h.target("Height"));
    assert!(close(before, 130.0));
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(click_and_tell(&mut h, "X position"));
}

fn click_and_tell(h: &mut Harness, label: &str) -> bool {
    h.fixture.click(&h.target(label));
    assert!(h.fixture.settled(), "{}", format!("clicked {label}"));
    h.fixture.settled()
}

/// Beside its center by the width of another field, and with a value that it had before the wheel.
#[trial]
fn assertions_on_another_value() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(click_place(&mut h, h.target("X position").center() + vec2(scale("Width"), 0.0)));
    h.type_into("X position", "130");
    let before = h.number("X position");
    let copied = before;
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    h.fixture.click(&h.target("Height"));
    assert!(close(copied, 130.0));
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center())]);
    save_step_check(&mut h);
}

fn save_step_check(h: &mut Harness) {
    let before = h.target("X position").value;
    h.fixture.frame(vec![wheel_lines(1.0)]).idle(1);
    assert_eq!(before, "130");
}

/// The saved value is the X of another fixture.
#[trial]
fn a_saved_value_of_another_fixture() {
    let mut left = harness();
    let mut right = harness();
    right.type_into("X position", "130");
    left.type_into("X position", "130");
    left.fixture.frame(vec![moved(left.target("Width").center()), wheel_lines(1.0)]).idle(1);
    left.fixture.click(&left.target("Height"));
    let other = right.target("X position").value;
    let copied = other.clone();
    assert_eq!(copied, "130");
}

/// The value of X may not be read.
#[trial]
fn a_saved_condition_that_can_skip_the_read() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    h.fixture.click(&h.target("Height"));
    let stepped = linked || h.target("X position").value == "131";
    assert!(stepped);
}

/// The functions read the X of a fixture that they build.
#[trial]
fn functions_that_check_their_own_fixture() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    check_own_value();
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    check_own_saved_value();
}

fn check_own_value() {
    let mut own = harness();
    own.fixture.click(&own.target("Height"));
    assert!(close(own.number("X position"), 130.0));
}

fn check_own_saved_value() {
    let mut own = harness();
    own.fixture.click(&own.target("Height"));
    let shown = own.target("X position").value;
    assert_eq!(shown, "130");
}

/// The name of its fixture means another value when the function checks the saved one.
#[trial]
fn a_function_that_reuses_the_name_of_its_fixture() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    check_own_value_later();
}

fn check_own_value_later() {
    let mut own = harness();
    own.fixture.click(&own.target("Height"));
    let shown = own.target("X position").value;
    let own = own.fixture.tree();
    assert_eq!(shown, "130");
}

/// The closure and the function check the value from before the second wheel.
#[trial]
fn a_wheel_after_the_value_that_a_call_checks() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    let stepped = h.target("X position").value;
    let check = || assert_eq!(stepped, "131");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    h.fixture.click(&h.target("Height"));
    check();
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center())]);
    save_step_check_label(&mut h, "X position");
}

fn save_step_check_label(h: &mut Harness, label: &str) {
    let before = h.target(label).value;
    h.fixture.frame(vec![wheel_lines(1.0)]).idle(1);
    assert_eq!(before, "130");
}

/// A local names the X of another fixture.
#[trial]
fn a_target_of_another_fixture() {
    let mut left = harness();
    let mut right = harness();
    right.type_into("X position", "130");
    left.type_into("X position", "130");
    left.fixture.frame(vec![moved(left.target("Width").center()), wheel_lines(1.0)]).idle(1);
    let field = right.target("X position");
    assert_eq!(field.value, "130");
    left.type_into("X position", "130");
    left.fixture.frame(vec![moved(left.target("Width").center()), wheel_lines(1.0)]).idle(1);
    let field = right.target("X position");
    let shown = field.value;
    assert_eq!(shown, "130");
    left.type_into("X position", "130");
    left.fixture.frame(vec![moved(left.target("Width").center()), wheel_lines(1.0)]).idle(1);
    let field = right.target("X position");
    assert_eq!(text_of(&field), "130");
}

/// The functions take both fixtures, and read the X of the one without the wheel.
#[trial]
fn functions_that_take_two_fixtures() {
    let mut left = harness();
    let mut right = harness();
    right.type_into("X position", "130");
    left.type_into("X position", "130");
    left.fixture.frame(vec![moved(left.target("Width").center()), wheel_lines(1.0)]).idle(1);
    check_second(&left, &right);
    left.type_into("X position", "130");
    left.fixture.frame(vec![moved(left.target("Width").center()), wheel_lines(1.0)]).idle(1);
    check_second_label(&left, &right, "X position");
    left.type_into("X position", "130");
    left.fixture.frame(vec![moved(left.target("Width").center()), wheel_lines(1.0)]).idle(1);
    check_second_in_a_call(&left, &right);
    left.type_into("X position", "130");
    left.fixture.frame(vec![moved(left.target("Width").center())]);
    step_first_check_second(&mut left, &mut right);
}

fn check_second(left: &Harness, right: &Harness) {
    assert!(close(left.number("Width"), 2.0));
    assert!(close(right.number("X position"), 130.0));
}

fn check_second_label(left: &Harness, right: &Harness, label: &str) {
    assert!(close(left.number("Width"), 2.0));
    assert!(close(right.number(label), 130.0));
}

fn check_second_in_a_call(left: &Harness, right: &Harness) {
    assert!(close(left.number("Width"), 2.0));
    check_x(right);
}

fn step_first_check_second(left: &mut Harness, right: &mut Harness) {
    left.fixture.frame(vec![wheel_lines(1.0)]).idle(1);
    check_x(right);
}

/// The two parameters cannot be the same fixture.
fn type_and_step_first_check_second(left: &mut Harness, right: &Harness) {
    left.type_into("X position", "130");
    left.fixture.frame(vec![moved(left.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(close(right.number("X position"), 130.0));
}

/// Nothing drives the fixture whose X the test or the function reads.
#[trial]
fn a_fixture_that_is_only_read() {
    let mut left = harness();
    left.type_into("X position", "130");
    left.fixture.frame(vec![moved(left.target("Width").center()), wheel_lines(1.0)]).idle(1);
    let fresh = harness();
    assert!(close(fresh.number("X position"), 0.0));
    left.type_into("X position", "130");
    left.fixture.frame(vec![moved(left.target("Width").center()), wheel_lines(1.0)]).idle(1);
    check_fresh();
}

fn check_fresh() {
    let fresh = harness();
    assert!(close(fresh.number("X position"), 0.0));
}

/// The value of the other fixture's X goes to the fixture with the wheel, and the function finds the text of X in the other.
#[trial]
fn values_and_texts_of_another_fixture() {
    let mut left = harness();
    let mut right = harness();
    right.type_into("X position", "130");
    left.type_into("X position", "130");
    left.fixture.frame(vec![moved(left.target("Width").center()), wheel_lines(1.0)]).idle(1);
    let field = right.target("X position");
    assert!(left.has_width(field.value));
    left.type_into("X position", "130");
    left.fixture.frame(vec![moved(left.target("Width").center()), wheel_lines(1.0)]).idle(1);
    second_shows(&left, &right, "X position");
}

fn second_shows(left: &Harness, right: &Harness, label: &str) {
    assert!(close(left.number("Width"), 2.0));
    assert!(right.fixture.by_label(&format!("{label}: 130")).is_some());
}

/// Another function finds the place to click, or a closure clicks the X that its function takes.
#[trial]
fn functions_that_click_the_focused_field_through_another_one() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(click_spot(&mut h, "X position"));
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(click_x_spot(&mut h));
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(click_in_a_closure(&mut h, "X position"));
}

fn spot(h: &Harness, label: &str) -> Pos2 {
    let center = h.target(label).center();
    center + vec2(2.0, 0.0)
}

fn x_spot(h: &Harness) -> Pos2 {
    spot(h, "X position")
}

fn click_spot(h: &mut Harness, label: &str) -> bool {
    let place = spot(h, label);
    h.fixture.click_at(place);
    h.fixture.settled()
}

fn click_x_spot(h: &mut Harness) -> bool {
    h.fixture.click_at(x_spot(h));
    h.fixture.settled()
}

fn click_in_a_closure(h: &mut Harness, label: &str) -> bool {
    let mut click = || {
        let mut again = || h.fixture.click(&h.target(label));
        again();
    };
    click();
    h.fixture.settled()
}

/// The size of the X field and the text of a macro's words are no value of it.
#[trial]
fn functions_that_use_the_focused_field_and_not_its_value() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(click_beside(&mut h, h.target("X position").rect()));
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(click_and_name(&mut h, "X position"));
}

fn click_beside(h: &mut Harness, bounds: Rect) -> bool {
    h.fixture.click_at(bounds.center() + vec2(bounds.width() / 2.0, 0.0));
    h.fixture.settled()
}

fn click_and_name(h: &mut Harness, label: &str) -> bool {
    h.fixture.click(&h.target(label));
    h.fixture.has(stringify!(label: &str))
}

/// The function names the field itself, or takes the label of another one too.
#[trial]
fn functions_that_find_the_field_under_the_pointer() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(width_place(&h)), wheel_lines(1.0)]).idle(1);
    assert!(close(h.number("Width"), 11.0));
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(place_from(&h, "X position", "Width")), wheel_lines(1.0)]).idle(1);
    assert!(close(h.number("Width"), 11.0));
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.width_spot()), wheel_lines(1.0)]).idle(1);
    assert!(close(h.number("Width"), 11.0));
}

fn width_place(h: &Harness) -> Pos2 {
    h.target("Width").center()
}

fn place_from(h: &Harness, _from: &str, label: &str) -> Pos2 {
    h.target(label).center()
}

impl Rig {
    fn width_spot(&self) -> Pos2 {
        self.target("Width").center()
    }
}

/// The function leaves X focused, also when it gives its fixture to a local of the same name.
#[trial]
fn a_function_that_names_its_fixture_again() {
    type_again(&mut h, "X position");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(close(h.number("Width"), 11.0));
}

fn type_again(h: &mut Harness, label: &str) -> bool {
    let h = h;
    h.fixture.click(&h.target(label));
    h.fixture.type_text("130");
    h.fixture.settled()
}

/// The width of the X field and a `find` of the fixture read no value.
#[trial]
fn places_made_from_the_focused_field() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(click_past_the_end(&mut h, "X position"));
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(h.target("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(click_place(&mut h, h.fixture.find("X position").center()));
}

fn click_past_the_end(h: &mut Harness, label: &str) -> bool {
    h.fixture.click_at(h.target(label).center() + vec2(scale(h.target(label).rect().width()), 0.0));
    h.fixture.settled()
}

/// The function reads another field, and `find` looks for Width in the panel that it returns.
#[trial]
fn a_panel_from_a_function_that_reads_another_field() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(checked_panel(&h).find("Width").center()), wheel_lines(1.0)]).idle(1);
    assert!(close(h.number("Width"), 11.0));
}

fn checked_panel(h: &Harness) -> Panel {
    assert!(close(h.number("Height"), 10.0));
    h.side()
}

/// The function asks a method that takes no label.
#[trial]
fn a_place_from_a_method_without_a_label() {
    h.type_into("X position", "130");
    h.fixture.frame(vec![moved(place_of_width(&h)), wheel_lines(1.0)]).idle(1);
    assert!(close(h.number("Width"), 11.0));
}

fn place_of_width(h: &Harness) -> Pos2 {
    h.width_spot()
}
