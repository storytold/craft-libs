//! The reset a double click asks for: a pointer control's value goes back to its binding's reset value, and a text
//! field's double click is left to its text.

use craft_behavior::{EditEvent, Input};
use craft_ui::contract::{Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Props as _, Role, Show as _};
use craft_ui::style::StyleCx;
use craft_ui::testing::{Frames, pointer, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Pos2, Ui, Vec2};

/// A pointer leaf over a `u8` binding.
#[derive(Component)]
struct Knob<'a> {
    #[common]
    common: Common,
    value: Bind<'a, u8>,
}

impl Component for Knob<'_> {
    const ROLE: Role = Role::None;
    type Style = PlainStyle;
    type Output = EditResponse<u8>;

    fn style(_: &StyleCx<'_>, _: KnobStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::splat(40.0))
    }

    fn bind(&mut self) -> Option<BindMut<'_, u8>> {
        Some(self.value.reborrow())
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<u8> {
        cx.edit_response()
    }
}

/// A leaf over a `u8` binding that takes text input.
#[derive(Component)]
struct Field<'a> {
    #[common]
    common: Common,
    value: Bind<'a, u8>,
}

impl Component for Field<'_> {
    const ROLE: Role = Role::None;
    const INPUT: Input = Input::Text;
    type Style = PlainStyle;
    type Output = EditResponse<u8>;

    fn style(_: &StyleCx<'_>, _: FieldStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::splat(40.0))
    }

    fn bind(&mut self) -> Option<BindMut<'_, u8>> {
        Some(self.value.reborrow())
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<u8> {
        cx.edit_response()
    }
}

/// Double-clicks the component `show` draws over a binding that holds `start`, and returns the value afterwards with
/// the edit events of every pass.
fn double_click(start: u8, mut show: impl FnMut(&mut Ui, &mut u8) -> EditResponse<u8>) -> (u8, Vec<EditEvent<u8>>) {
    let mut frames = Frames::new();
    let mut value = start;
    let mut events = Vec::new();
    let mut at = Pos2::ZERO;
    let mut pass = |frames: &mut Frames, input: Vec<egui::Event>, value: &mut u8, events: &mut Vec<EditEvent<u8>>, at: &mut Pos2| {
        frames.frame(input, |ui| {
            let response = show(ui, value);
            *at = response.response.rect.center();
            events.extend(response.events.iter().cloned());
        });
    };
    pass(&mut frames, vec![], &mut value, &mut events, &mut at);
    let center = at;
    pass(&mut frames, vec![pointer::moved(center)], &mut value, &mut events, &mut at);
    for _ in 0..2 {
        pass(&mut frames, vec![pointer::press(center)], &mut value, &mut events, &mut at);
        pass(&mut frames, vec![pointer::release(center)], &mut value, &mut events, &mut at);
    }
    pass(&mut frames, vec![], &mut value, &mut events, &mut at);
    (value, events)
}

/// A double click on a pointer control sets its binding's reset value with one `Set`, and reports nothing when the
/// value is already that. A double click on a text field leaves the value as it is.
#[trial]
fn a_double_click_resets_a_pointer_control_and_not_a_text_field() {
    let knob = |ui: &mut Ui, value: &mut u8| Knob { common: Common::new(), value: Bind::bound(value).reset(0) }.id_salt("knob").show(ui);
    let (value, events) = double_click(7, knob);
    assert_eq!(value, 0, "the knob goes back to its reset value");
    assert!(matches!(events.as_slice(), [EditEvent::Set { after: 0, .. }]), "with one Set: {events:?}");
    let (value, events) = double_click(0, knob);
    assert_eq!(value, 0);
    assert!(events.is_empty(), "a knob already at its reset value reports no edit: {events:?}");

    let (value, events) = double_click(7, |ui, value| Field { common: Common::new(), value: Bind::bound(value).reset(0) }.id_salt("field").show(ui));
    assert_eq!(value, 7, "the text field keeps its value");
    assert!(events.is_empty(), "and reports no edit: {events:?}");
}

/// A click on one knob that puts another in its place is not the first click of a double click on the other: the next
/// press there resets nothing, and the one after it does.
#[trial]
fn a_press_on_a_knob_that_follows_a_click_on_another_resets_nothing() {
    let mut frames = Frames::new();
    let mut value = 7;
    let mut at = Pos2::ZERO;
    let mut pass = |frames: &mut Frames, input: Vec<egui::Event>, salt: &str| {
        frames.frame(input, |ui| {
            at = Knob { common: Common::new(), value: Bind::bound(&mut value).reset(0) }.id_salt(salt).show(ui).response.rect.center();
        });
        (at, value)
    };
    let (center, _) = pass(&mut frames, vec![], "first");
    pass(&mut frames, vec![pointer::moved(center)], "first");
    pass(&mut frames, vec![pointer::press(center)], "first");
    pass(&mut frames, vec![pointer::release(center)], "first");
    let (moved_to, _) = pass(&mut frames, vec![], "second");
    assert_eq!(moved_to, center, "the second knob stands where the first did");
    for expected in [7, 0] {
        pass(&mut frames, vec![pointer::press(center)], "second");
        let (_, value) = pass(&mut frames, vec![pointer::release(center)], "second");
        assert_eq!(value, expected, "the value after this press on the second knob");
    }
}
