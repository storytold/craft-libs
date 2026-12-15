//! A field label offers an accessible Click to focus one enabled control or activate a link. A pointer double-click
//! can reset a control even when the label has no control to focus.

use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _, SideLabel, TooltipSpec};
use craft_ui::display::Text;
use craft_ui::form::Field;
use craft_ui::runtime::memory::sub;
use craft_ui::testing::access::{Declared, NodeKey};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::NumberField;
use egui::{Id, Pos2, Ui};
use std::cell::Cell;
use std::rc::Rc;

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
}

impl Body {
    /// Shows the body, binding the first control to `value`. Returns that control's id when there is one.
    fn show(self, ui: &mut Ui, value: &mut Option<f64>) -> Option<Id> {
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

    for body in [Body::Two, Body::One { enabled: false }, Body::Value] {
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
        for body in [Body::One { enabled: true }, Body::One { enabled: false }, Body::Two, Body::Value] {
            let mut trial = Trial::new(SideLabel::new(), body);
            if !accesskit {
                trial.fixture.ctx().disable_accesskit();
            }
            trial.fixture.settle();
            let pos = trial.painted_label();
            trial.fixture.click_at(pos).settle();
            let focused = trial.fixture.focused_stop().map(|(id, _)| id);
            if matches!(body, Body::One { enabled: true }) {
                let control = trial.control.get().expect("the enabled number field was shown");
                assert_eq!(focused, Some(control), "the pointer click focuses the number field with AccessKit {accesskit}");
            } else {
                assert_eq!(focused, None, "{body:?} has no single enabled target with AccessKit {accesskit}");
            }
        }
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
