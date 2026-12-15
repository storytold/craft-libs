//! A field label offers an accessible Click to focus one enabled control or activate a link. A pointer double-click
//! can reset a control even when the label has no control to focus.

use craft_behavior::{Input, PartKey, PlainText, Sense};
use craft_ui::buttons::Button;
use craft_ui::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, MeasureCx, PaintUi, PartsCx, Props as _, Role, Show as _,
    ShowContainer as _, SideLabel, TooltipSpec,
};
use craft_ui::display::Text;
use craft_ui::form::Field;
use craft_ui::primitives::{TextKey, TextOptions};
use craft_ui::runtime::inspect;
use craft_ui::runtime::memory::sub;
use craft_ui::style::StyleCx;
use craft_ui::testing::access::{Declared, NodeKey};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::NumberField;
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Id, Pos2, Rect, Response, Ui, Vec2};
use std::cell::Cell;
use std::rc::Rc;

const TEXT: PartKey = PartKey::new("text");
const INITIAL_VALUE: f64 = 40.0;
const RESET_VALUE: f64 = 25.0;

/// What the trial's field holds.
#[derive(Clone, Copy, Debug)]
enum Body {
    /// A static text.
    Value,
    /// One number field, enabled or not. A disabled one shows why in its tooltip, so it is still a Tab stop.
    One { enabled: bool },
    /// Two number fields, the first with a reset value.
    Two,
    /// One read-only number field, whose text can be selected but which Tab passes over.
    ReadOnly,
    /// An editable number field, then a read-only one.
    EditableAndReadOnly,
    /// An editable number field, then an invisible one with a disabled-reason tooltip.
    EditableAndInvisible,
    /// An enabled field whose text part is disabled.
    DisabledText,
    /// A composite alone.
    Wrapper(Shown),
    /// An editable number field, then a composite.
    EditableAndWrapper(Shown),
}

/// What a `Wrapper` shows.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Shown {
    /// Nothing.
    Nothing,
    /// A disabled button, which has no stop.
    Button,
    /// A disabled button that shows why in its tooltip, so it is still a Tab stop.
    ExplainedButton,
    /// A disabled button, in a pass in which the composite reports no role.
    ButtonWithoutRole,
    /// An enabled field whose text part is disabled.
    DisabledText,
}

/// An enabled field whose text part is disabled.
#[derive(craft_ui::contract::Component)]
struct DisabledText<'a> {
    #[common]
    common: Common,
    value: Bind<'a, String>,
}

impl Component for DisabledText<'_> {
    const ROLE: Role = Role::TEXT_INPUT;
    const INPUT: Input = Input::Text;
    type Style = PlainStyle;
    type Output = EditResponse<String>;

    fn style(_: &StyleCx<'_>, _: DisabledTextStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(120.0, 24.0)
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let mut options = TextOptions::new();
        options.enabled = false;
        let (shown, rect) = (cx.value().cloned().unwrap_or_default(), cx.content_rect);
        cx.text(TextKey::<String>::new(TEXT), rect, &PlainText, &shown, &options);
    }

    fn bind(&mut self) -> Option<BindMut<'_, String>> {
        Some(self.value.reborrow())
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<String> {
        cx.edit_response()
    }
}

/// An enabled composite that takes no focus itself and shows what it holds as its own control (`PaintUi::inner`).
#[derive(craft_ui::contract::Component)]
struct Wrapper {
    #[common]
    common: Common,
    shown: Shown,
}

impl Wrapper {
    fn show_at(shown: Shown, ui: &mut Ui) {
        Wrapper { common: Common::new(), shown }.label("Wrapper").id_salt("wrapper").show(ui);
    }
}

impl Component for Wrapper {
    const ROLE: Role = Role::GROUP;
    const ALT_ROLES: &'static [Role] = &[Role::None];
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: WrapperStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::HOVER
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(120.0, 24.0)
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let button = Button::new("Inner").enabled(false);
        match self.shown {
            Shown::Nothing => {}
            Shown::Button | Shown::ButtonWithoutRole => drop(ui.inner("button", cx.rect, button)),
            Shown::DisabledText => {
                let mut text = String::from("Kept");
                drop(ui.inner("text", cx.rect, DisabledText { common: Common::new(), value: Bind::bound(&mut text) }.label("Inner")));
            }
            Shown::ExplainedButton => {
                drop(ui.inner("button", cx.rect, button.tooltip(TooltipSpec::new("Inner").disabled_text("Pick an object first"))));
            }
        }
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        if self.shown == Shown::ButtonWithoutRole {
            access.role(Role::None);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Body {
    /// Shows the body, binding the first number field to `value`. Returns the id of the first field when there is one.
    fn show(self, ui: &mut Ui, value: &mut Option<f64>) -> Option<Id> {
        let read_only = |ui: &mut Ui, value: &mut Option<f64>| {
            NumberField::new("Total", Bind::bound(value)).id_salt("total").read_only(true).show(ui).response.id
        };
        let number = |ui: &mut Ui, name: &'static str, bind: Bind<'_, Option<f64>>, enabled: bool| {
            let tooltip = TooltipSpec::new(name).disabled_text("Pick an object first");
            NumberField::new(name, bind).id_salt(name).tooltip(tooltip).enabled(enabled).show(ui).response.id
        };
        match self {
            Body::Value => {
                Text::new("12").show(ui);
                None
            }
            Body::One { enabled } => Some(number(ui, "Slides", Bind::bound(value), enabled)),
            Body::Two => {
                let first = number(ui, "First", Bind::bound(value).reset(Some(RESET_VALUE)), true);
                number(ui, "Last", Bind::bound(&mut Some(90.0)), true);
                Some(first)
            }
            Body::ReadOnly => Some(read_only(ui, value)),
            Body::EditableAndReadOnly => {
                let first = number(ui, "Slides", Bind::bound(value), true);
                read_only(ui, &mut Some(90.0));
                Some(first)
            }
            Body::EditableAndInvisible => {
                let first = number(ui, "Slides", Bind::bound(value), true);
                ui.scope_builder(egui::UiBuilder::new().invisible(), |ui| {
                    number(ui, "Hidden", Bind::bound(&mut Some(90.0)), false);
                });
                Some(first)
            }
            Body::DisabledText => {
                let mut text = String::from("Kept");
                let response = DisabledText { common: Common::new(), value: Bind::bound(&mut text) }.label("Inner").id_salt("text").show(ui);
                Some(response.response.id)
            }
            Body::Wrapper(shown) => {
                Wrapper::show_at(shown, ui);
                None
            }
            Body::EditableAndWrapper(shown) => {
                let first = number(ui, "Slides", Bind::bound(value), true);
                Wrapper::show_at(shown, ui);
                Some(first)
            }
        }
    }
}

/// A fixture over one field whose body can change between frames.
struct Trial {
    fixture: Fixture,
    body: Rc<Cell<Body>>,
    field: Rc<Cell<Id>>,
    control: Rc<Cell<Option<Id>>>,
    value: Rc<Cell<Option<f64>>>,
}

impl Trial {
    fn new(side: SideLabel, body: Body) -> Trial {
        let (body, field, control) = (Rc::new(Cell::new(body)), Rc::new(Cell::new(Id::NULL)), Rc::new(Cell::new(None)));
        let (shown, at, first) = (Rc::clone(&body), Rc::clone(&field), Rc::clone(&control));
        let value = Rc::new(Cell::new(Some(INITIAL_VALUE)));
        let shown_value = Rc::clone(&value);
        let fixture = Fixture::new(move |ui| {
            let mut value = shown_value.get();
            let out = Field::new("Slides").side(side.clone()).id_salt("slides").show(ui, |ui, _| first.set(shown.get().show(ui, &mut value)));
            at.set(out.id);
            shown_value.set(value);
        });
        Trial { fixture, body, field, control, value }
    }

    /// Shows the new body for one frame.
    fn swap(&mut self, body: Body) {
        self.body.set(body);
        self.fixture.frame(Vec::new());
    }

    fn label(&self) -> NodeKey {
        NodeKey::of(sub(self.field.get(), "label"))
    }

    fn offers_click(&self) -> bool {
        self.fixture.tree().declares_key(self.label(), Declared::Click)
    }

    fn painted_label(&self) -> Pos2 {
        self.fixture.texts().iter().find(|run| run.text == "Slides").expect("the field's label is painted").rect.center()
    }
}

#[trial]
fn a_label_offers_a_click_while_it_has_one_control_to_focus() {
    let mut trial = Trial::new(SideLabel::new(), Body::Value);
    trial.fixture.frame(Vec::new());
    assert_eq!(trial.fixture.tree().name_of(trial.label()), Some("Slides"), "the label of a read-only value shows as a node");
    assert!(!trial.offers_click(), "a click on the label of a read-only value has nothing to focus");

    trial.swap(Body::One { enabled: true });
    assert!(trial.offers_click(), "the label offers a click once its row holds a control");
    let label = trial.fixture.target(trial.label()).expect("the label's node has a place");
    trial.fixture.access(AccessActionKind::Click, &label).settle();
    let control = trial.control.get();
    assert!(control.is_some() && trial.fixture.focused_stop().map(|(id, _)| id) == control, "the click focuses the control");

    for body in [Body::Two, Body::One { enabled: false }, Body::Value, Body::DisabledText, Body::Wrapper(Shown::DisabledText)] {
        trial.swap(body);
        assert!(!trial.offers_click(), "no click over {body:?}: it would focus nothing");
        trial.swap(Body::One { enabled: true });
        assert!(trial.offers_click(), "the label offers a click again after {body:?}");
    }
}

#[trial]
fn a_link_over_a_static_value_offers_click() {
    let mut link = Trial::new(SideLabel::new().link(), Body::Value);
    link.fixture.frame(Vec::new());
    assert!(link.offers_click(), "a link's click goes to the host");
}

#[trial]
fn a_pointer_click_on_a_label_focuses_one_enabled_control_with_or_without_accesskit() {
    for accesskit in [true, false] {
        for body in [
            Body::One { enabled: true },
            Body::One { enabled: false },
            Body::Two,
            Body::Value,
            Body::ReadOnly,
            Body::EditableAndReadOnly,
            Body::EditableAndInvisible,
            Body::DisabledText,
            Body::Wrapper(Shown::ExplainedButton),
            Body::Wrapper(Shown::DisabledText),
            Body::EditableAndWrapper(Shown::Button),
        ] {
            let mut trial = Trial::new(SideLabel::new(), body);
            if !accesskit {
                trial.fixture.ctx().disable_accesskit();
            }
            trial.fixture.settle();
            assert_eq!(trial.fixture.focused_stop(), None, "{body:?} leaves focus alone before a click with AccessKit {accesskit}");
            let pos = trial.painted_label();
            trial.fixture.click_at(pos).settle();
            let focused = trial.fixture.focused_stop().map(|(id, _)| id);
            if matches!(body, Body::One { enabled: true } | Body::ReadOnly | Body::EditableAndInvisible) {
                let control = trial.control.get().expect("the enabled number field was shown");
                assert_eq!(focused, Some(control), "the pointer click focuses the number field with AccessKit {accesskit}");
            } else {
                assert_eq!(focused, None, "{body:?} has no single enabled target with AccessKit {accesskit}");
            }
        }
    }
}

#[trial]
fn an_inspected_label_counts_only_its_visible_controls() {
    for (body, offers_click) in [(Body::One { enabled: true }, true), (Body::EditableAndInvisible, true), (Body::Value, false)] {
        assert_eq!(inspected_label_offers_click(body), Some(offers_click), "the inspected label's Click action for {body:?}");
    }
}

/// With AccessKit off, an inspected label still excludes a folded control with a disabled text part.
#[trial]
fn an_inspected_label_has_no_target_for_a_folded_disabled_text_part() {
    assert_eq!(inspected_label_offers_click(Body::Wrapper(Shown::DisabledText)), Some(false));
}

fn inspected_label_offers_click(body: Body) -> Option<bool> {
    let click = Rc::new(Cell::new(None));
    let seen = Rc::clone(&click);
    let mut fixture = Fixture::new(move |ui| {
        let (field, recorded) = inspect::record(ui, Id::NULL.with("trial.inspect.field_label"), |ui| {
            Field::new("Slides")
                .show(ui, |ui, _| {
                    body.show(ui, &mut Some(INITIAL_VALUE));
                })
                .id
        });
        if let Some(recorded) = recorded {
            let label = sub(field, "label");
            let element = recorded.elements.iter().find(|element| element.node() == label).expect("the label is recorded");
            let facts = element.facts.as_ref().expect("the label's facts are recorded");
            seen.set(Some(facts.actions.contains(&"click")));
        }
    });
    fixture.ctx().disable_accesskit();
    fixture.settle();
    click.get()
}

#[trial]
fn a_composites_earlier_control_does_not_count_once_it_is_gone() {
    for accesskit in [true, false] {
        let mut trial = Trial::new(SideLabel::new(), Body::Wrapper(Shown::ButtonWithoutRole));
        if !accesskit {
            trial.fixture.ctx().disable_accesskit();
        }
        trial.fixture.settle();
        let pos = trial.painted_label();
        trial.fixture.click_at(pos).settle();
        trial.swap(Body::EditableAndWrapper(Shown::Nothing));
        trial.fixture.settle();
        let pos = trial.painted_label();
        trial.fixture.click_at(pos).settle();
        let control = trial.control.get().expect("the number field was shown");
        assert_eq!(trial.fixture.focused_stop().map(|(id, _)| id), Some(control), "the number field is the one control with AccessKit {accesskit}");
    }
}

#[trial]
fn a_label_over_two_controls_resets_on_pointer_double_click() {
    for accesskit in [true, false] {
        let mut pair = Trial::new(SideLabel::new(), Body::Two);
        if !accesskit {
            pair.fixture.ctx().disable_accesskit();
        }
        pair.fixture.settle();
        if accesskit {
            assert!(!pair.offers_click(), "the reset value adds no accessible Click");
        }
        let pos = pair.painted_label();
        pair.fixture.click_at(pos);
        assert_eq!(pair.value.get(), Some(INITIAL_VALUE), "one pointer click leaves the value alone with AccessKit {accesskit}");
        pair.fixture.click_at(pos);
        assert_eq!(pair.value.get(), Some(RESET_VALUE), "the pointer double-click resets the first control with AccessKit {accesskit}");
    }
}
