//! An AccessKit request that would act on a disabled node does not reach its component: no Expand, Collapse, Click,
//! context menu, step, value or custom action, on the component's own node or on its sub-nodes. The same requests on
//! an enabled component do.

use craft_behavior::{AccessAction, AccessData, Input, PartKey, PlainText, Sense};
use craft_ui::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Focus as _, MeasureCx, Name, Numeric, Overlays as _, PaintUi, PartsCx,
    Pointer as _, Props as _, Role, Show as _, Trigger,
};
use craft_ui::primitives::{TextKey, TextOptions};
use craft_ui::runtime::focus::KeyUse;
use craft_ui::style::StyleCx;
use craft_ui::testing::{Fixture, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::accesskit::{ActionRequest, NodeId, TreeId};
use egui::{Event, Id, Rect, Vec2, pos2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const CHEVRON: PartKey = PartKey::new("chevron");
const SECTION: PartKey = PartKey::new("section");
const KNOB: PartKey = PartKey::new("knob");
const NUDGE: PartKey = PartKey::new("nudge");
const TEXT: PartKey = PartKey::new("text");

/// What reached the components in their latest run.
#[derive(Default)]
struct Seen {
    menu_open: Cell<bool>,
    context_open: Cell<bool>,
    activations: Cell<usize>,
    moves: Cell<usize>,
    values: RefCell<Vec<f64>>,
    requests: RefCell<Vec<AccessAction>>,
    opener: Cell<Option<Id>>,
    dial: Cell<Option<Id>>,
}

impl Seen {
    fn requested(&self, action: AccessAction) -> bool {
        self.requests.borrow().contains(&action)
    }
}

/// A button whose chevron part, with no node of its own, opens a menu, with a context menu, a custom action and three
/// sub-nodes: an open heading, a stepped knob and a part that steps something with no number.
#[derive(craft_ui::contract::Component)]
struct Opener {
    #[common]
    common: Common,
    seen: Rc<Seen>,
}

impl Component for Opener {
    const ROLE: Role = Role::BUTTON;
    type Style = PlainStyle;
    type Output = egui::Response;

    fn style(_: &StyleCx<'_>, _: OpenerStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(160.0, 30.0)
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let chevron = Rect::from_min_max(pos2(rect.max.x - 30.0, rect.min.y), rect.max);
        cx.part(CHEVRON, chevron).sense(Sense::CLICK).toggles("menu");
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        access.custom_action(1, "Reset".into());
        let section = access.node(SECTION, Role::HEADING).expanded(true);
        section.name = Name::Text("Section".to_owned());
        let knob = access.node(KNOB, Role::SLIDER);
        knob.name = Name::Text("Knob".to_owned());
        knob.numeric = Some(Numeric::new(3.0, 0.0..=10.0).step(1.0));
        let nudge = access.node(NUDGE, Role::BUTTON).steps();
        nudge.name = Name::Text("Nudge".to_owned());
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        cx.popup("context").trigger(Trigger::Context, cx);
        self.seen.menu_open.set(cx.popup("menu").is_open(cx));
        self.seen.context_open.set(cx.popup("context").is_open(cx));
        if cx.activation().is_some() {
            self.seen.activations.set(self.seen.activations.get() + 1);
        }
        if let Some(value) = cx.intents().take_set_value_at(KNOB) {
            self.seen.values.borrow_mut().push(value);
        }
        while let Some(request) = cx.intents().take_access() {
            self.seen.requests.borrow_mut().push(request.action);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

/// A stepped value in the middle of its range that takes the moves and values routed to it.
#[derive(craft_ui::contract::Component)]
struct Dial {
    #[common]
    common: Common,
    seen: Rc<Seen>,
}

impl Component for Dial {
    const ROLE: Role = Role::SLIDER;
    type Style = PlainStyle;
    type Output = egui::Response;

    fn keys(&self) -> KeyUse {
        KeyUse::of(Input::Pointer).with_moves()
    }

    fn style(_: &StyleCx<'_>, _: DialStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(120.0, 30.0)
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        access.numeric(Numeric::new(5.0, 0.0..=10.0).step(1.0));
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        while cx.intents().take_move().is_some() {
            self.seen.moves.set(self.seen.moves.get() + 1);
        }
        if let Some(value) = cx.intents().take_set_value() {
            self.seen.values.borrow_mut().push(value);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

/// The node a request targets.
#[derive(Clone, Copy)]
enum Aim {
    Opener,
    Dial,
    Part(PartKey),
}

/// One request and how the components show that it reached them.
struct Case {
    what: &'static str,
    aim: Aim,
    action: AccessAction,
    data: Option<AccessData>,
    reached: fn(&Seen) -> bool,
}

/// Shows the two components, enabled or not, sends the request of `case` and returns what reached them.
fn send(case: &Case, enabled: bool) -> Rc<Seen> {
    let seen = Rc::new(Seen::default());
    let shown = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let opener = Opener { common: Common::new(), seen: shown.clone() }.label("Opener").enabled(enabled).show(ui);
        shown.opener.set(Some(opener.id));
        let dial = Dial { common: Common::new(), seen: shown.clone() }.label("Dial").enabled(enabled).show(ui);
        shown.dial.set(Some(dial.id));
    });
    fixture.settle();
    let opener = seen.opener.get().expect("the opener ran");
    let node = match case.aim {
        Aim::Opener => opener.accesskit_id(),
        Aim::Dial => seen.dial.get().expect("the dial ran").accesskit_id(),
        Aim::Part(part) => NodeId(fixture.part(opener, part).expect("the part's node").node.raw()),
    };
    let request = ActionRequest { action: case.action, target_tree: TreeId::ROOT, target_node: node, data: case.data.clone() };
    fixture.frame(vec![Event::AccessKitActionRequest(request)]).settle();
    seen
}

#[trial]
fn a_disabled_component_takes_no_access_request_that_acts_on_it() {
    let cases = [
        Case {
            what: "Expand on the component opens its menu",
            aim: Aim::Opener,
            action: AccessAction::Expand,
            data: None,
            reached: |seen| seen.menu_open.get(),
        },
        Case {
            what: "ShowContextMenu on the component opens its context menu",
            aim: Aim::Opener,
            action: AccessAction::ShowContextMenu,
            data: None,
            reached: |seen| seen.context_open.get(),
        },
        Case {
            what: "Click on the component activates it",
            aim: Aim::Opener,
            action: AccessAction::Click,
            data: None,
            reached: |seen| seen.activations.get() > 0,
        },
        Case {
            what: "a custom action on the component reaches it",
            aim: Aim::Opener,
            action: AccessAction::CustomAction,
            data: Some(AccessData::CustomAction(1)),
            reached: |seen| seen.requested(AccessAction::CustomAction),
        },
        Case {
            what: "a text SetValue on the component reaches it",
            aim: Aim::Opener,
            action: AccessAction::SetValue,
            data: Some(AccessData::Value("Typed".into())),
            reached: |seen| seen.requested(AccessAction::SetValue),
        },
        Case {
            what: "Increment on the value steps it",
            aim: Aim::Dial,
            action: AccessAction::Increment,
            data: None,
            reached: |seen| seen.moves.get() > 0,
        },
        Case {
            what: "SetValue on the value sets it",
            aim: Aim::Dial,
            action: AccessAction::SetValue,
            data: Some(AccessData::NumericValue(8.0)),
            reached: |seen| !seen.values.borrow().is_empty(),
        },
        Case {
            what: "Collapse on the heading reaches the component",
            aim: Aim::Part(SECTION),
            action: AccessAction::Collapse,
            data: None,
            reached: |seen| seen.requested(AccessAction::Collapse),
        },
        Case {
            what: "Click on the heading reaches the component",
            aim: Aim::Part(SECTION),
            action: AccessAction::Click,
            data: None,
            reached: |seen| seen.requested(AccessAction::Click),
        },
        Case {
            what: "Increment on the nudge reaches the component",
            aim: Aim::Part(NUDGE),
            action: AccessAction::Increment,
            data: None,
            reached: |seen| seen.requested(AccessAction::Increment),
        },
        Case {
            what: "SetValue on the knob sets it",
            aim: Aim::Part(KNOB),
            action: AccessAction::SetValue,
            data: Some(AccessData::NumericValue(8.0)),
            reached: |seen| !seen.values.borrow().is_empty(),
        },
    ];
    let mut wrong = Vec::new();
    for case in &cases {
        for enabled in [true, false] {
            if (case.reached)(&send(case, enabled)) != enabled {
                wrong.push(format!("{} (enabled: {enabled})", case.what));
            }
        }
    }
    assert!(wrong.is_empty(), "each request reaches the components only while they are enabled: {wrong:#?}");
}

/// An enabled field over a string whose text part is enabled or not, recording the access requests that reach it.
#[derive(craft_ui::contract::Component)]
struct Field<'a> {
    #[common]
    common: Common,
    value: Bind<'a, String>,
    text_enabled: bool,
    requests: Rc<RefCell<Vec<AccessAction>>>,
}

impl Component for Field<'_> {
    const ROLE: Role = Role::TEXT_INPUT;
    const INPUT: Input = Input::Text;
    type Style = PlainStyle;
    type Output = EditResponse<String>;

    fn style(_: &StyleCx<'_>, _: FieldStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(120.0, 24.0)
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let options = TextOptions { enabled: self.text_enabled, ..TextOptions::default() };
        let (shown, rect) = (cx.value().cloned().unwrap_or_default(), cx.content_rect);
        cx.text(TextKey::<String>::new(TEXT), rect, &PlainText, &shown, &options);
    }

    fn bind(&mut self) -> Option<BindMut<'_, String>> {
        Some(self.value.reborrow())
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        while let Some(request) = cx.intents().take_access() {
            self.requests.borrow_mut().push(request.action);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<String> {
        cx.edit_response()
    }
}

/// Shows the field with its text part enabled or not, sends `action` to the field's node and returns the access
/// requests that reached the field and its value.
fn send_to_field(text_enabled: bool, action: AccessAction, data: AccessData) -> (Vec<AccessAction>, String) {
    let value = Rc::new(RefCell::new(String::from("Kept")));
    let requests = Rc::new(RefCell::new(Vec::new()));
    let id = Rc::new(Cell::new(Id::NULL));
    let (held, taken, seen) = (value.clone(), requests.clone(), id.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut text = held.borrow_mut();
        let field = Field { common: Common::new(), value: Bind::bound(&mut *text), text_enabled, requests: taken.clone() };
        seen.set(field.label("Field").show(ui).response.id);
    });
    fixture.settle();
    requests.borrow_mut().clear();
    let request = ActionRequest { action, target_tree: TreeId::ROOT, target_node: id.get().accesskit_id(), data: Some(data) };
    fixture.frame(vec![Event::AccessKitActionRequest(request)]).settle();
    let reached = requests.borrow().clone();
    let value = value.borrow().clone();
    (reached, value)
}

/// The node of an enabled field stands for its text part and is disabled with it: a request that acts on the node
/// reaches the field, or sets its value, only while the text part is enabled.
#[trial]
fn a_disabled_text_part_disables_its_owners_node_for_requests_that_act_on_it() {
    let replace = |enabled| send_to_field(enabled, AccessAction::ReplaceSelectedText, AccessData::Value("Typed".into())).0;
    assert!(replace(true).contains(&AccessAction::ReplaceSelectedText), "an enabled text part takes ReplaceSelectedText");
    assert!(replace(false).is_empty(), "a disabled text part takes no ReplaceSelectedText");
    let set = |enabled| send_to_field(enabled, AccessAction::SetValue, AccessData::Value("Typed".into())).1;
    assert_eq!(set(true), "Typed", "an enabled text part takes the value");
    assert_eq!(set(false), "Kept", "a disabled text part keeps its value");
}

/// An enabled component that shows the field as its own control (`PaintUi::inner`), recording the access requests
/// that reach it.
#[derive(craft_ui::contract::Component)]
struct Wrapper {
    #[common]
    common: Common,
    value: Rc<RefCell<String>>,
    text_enabled: bool,
    requests: Rc<RefCell<Vec<AccessAction>>>,
}

impl Component for Wrapper {
    const ROLE: Role = Role::TEXT_INPUT;
    type Style = PlainStyle;
    type Output = egui::Response;

    fn style(_: &StyleCx<'_>, _: WrapperStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(120.0, 24.0)
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let mut text = self.value.borrow_mut();
        let field = Field { common: Common::new(), value: Bind::bound(&mut *text), text_enabled: self.text_enabled, requests: self.requests.clone() };
        ui.inner("field", cx.rect, field.label("Field"));
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        while let Some(request) = cx.intents().take_access() {
            self.requests.borrow_mut().push(request.action);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

/// Shows the wrapper with its inner field's text part enabled or not, sends `action` to the wrapper's node and returns
/// the access requests that reached the inner field and its value.
fn send_to_wrapper(text_enabled: bool, action: AccessAction, data: AccessData) -> (Vec<AccessAction>, String) {
    let value = Rc::new(RefCell::new(String::from("Kept")));
    let requests = Rc::new(RefCell::new(Vec::new()));
    let id = Rc::new(Cell::new(Id::NULL));
    let (held, taken, seen) = (value.clone(), requests.clone(), id.clone());
    let mut fixture = Fixture::new(move |ui| {
        let wrapper = Wrapper { common: Common::new(), value: held.clone(), text_enabled, requests: taken.clone() };
        seen.set(wrapper.label("Wrapper").show(ui).id);
    });
    fixture.settle();
    requests.borrow_mut().clear();
    let request = ActionRequest { action, target_tree: TreeId::ROOT, target_node: id.get().accesskit_id(), data: Some(data) };
    fixture.frame(vec![Event::AccessKitActionRequest(request)]).settle();
    let reached = requests.borrow().clone();
    let value = value.borrow().clone();
    (reached, value)
}

/// The node of a component that shows a field through `PaintUi::inner` stands for the field's text part and is
/// disabled with it: a request that acts on the node reaches the field, or sets its value, only while the text part
/// is enabled.
#[trial]
fn a_disabled_inner_text_part_disables_the_wrappers_node_for_requests_that_act_on_it() {
    let replace = |enabled| send_to_wrapper(enabled, AccessAction::ReplaceSelectedText, AccessData::Value("Typed".into())).0;
    assert!(replace(true).contains(&AccessAction::ReplaceSelectedText), "an enabled inner text part takes ReplaceSelectedText");
    assert!(replace(false).is_empty(), "a disabled inner text part takes no ReplaceSelectedText");
    let set = |enabled| send_to_wrapper(enabled, AccessAction::SetValue, AccessData::Value("Typed".into())).1;
    assert_eq!(set(true), "Typed", "an enabled inner text part takes the value");
    assert_eq!(set(false), "Kept", "a disabled inner text part keeps its value");
}

/// An enabled component that shows the wrapper as its own control (`PaintUi::inner`), so the field is nested two
/// owners deep.
#[derive(craft_ui::contract::Component)]
struct Outer {
    #[common]
    common: Common,
    value: Rc<RefCell<String>>,
    text_enabled: bool,
    requests: Rc<RefCell<Vec<AccessAction>>>,
}

impl Component for Outer {
    const ROLE: Role = Role::TEXT_INPUT;
    type Style = PlainStyle;
    type Output = egui::Response;

    fn style(_: &StyleCx<'_>, _: OuterStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(120.0, 24.0)
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let wrapper = Wrapper { common: Common::new(), value: self.value.clone(), text_enabled: self.text_enabled, requests: self.requests.clone() };
        ui.inner("wrapper", cx.rect, wrapper.label("Wrapper"));
    }

    fn finish(self, cx: Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

/// Shows the outer component with the nested field's text part enabled or not, sends `action` to the outer node and
/// returns the access requests that reached the wrapper or the field.
fn send_to_outer(text_enabled: bool, action: AccessAction, data: AccessData) -> Vec<AccessAction> {
    let value = Rc::new(RefCell::new(String::from("Kept")));
    let requests = Rc::new(RefCell::new(Vec::new()));
    let id = Rc::new(Cell::new(Id::NULL));
    let (taken, seen) = (requests.clone(), id.clone());
    let mut fixture = Fixture::new(move |ui| {
        let outer = Outer { common: Common::new(), value: value.clone(), text_enabled, requests: taken.clone() };
        seen.set(outer.label("Outer").show(ui).id);
    });
    fixture.settle();
    requests.borrow_mut().clear();
    let request = ActionRequest { action, target_tree: TreeId::ROOT, target_node: id.get().accesskit_id(), data: Some(data) };
    fixture.frame(vec![Event::AccessKitActionRequest(request)]).settle();
    requests.borrow().clone()
}

/// A disabled text part two `PaintUi::inner` owners deep disables the outermost node too: the intermediate owner
/// passes its inner component's disabled state on to its own owner, so a request that acts on the outer node reaches
/// the wrapper only while the text part is enabled.
#[trial]
fn a_disabled_text_part_nested_two_owners_deep_disables_the_outer_node() {
    let replace = |enabled| send_to_outer(enabled, AccessAction::ReplaceSelectedText, AccessData::Value("Typed".into()));
    assert!(replace(true).contains(&AccessAction::ReplaceSelectedText), "an enabled nested text part takes ReplaceSelectedText");
    assert!(replace(false).is_empty(), "a disabled nested text part takes no ReplaceSelectedText");
}
