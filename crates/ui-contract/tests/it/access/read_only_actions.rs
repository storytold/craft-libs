//! A read-only node offers Expand and Collapse only where the request is served: not on a component's own node, on a
//! focus stop or on a part whose click opens and closes, which take it as an activation the read-only component
//! refuses, and still on a part that takes the request itself. Each still reports its state. Click on the component's own
//! node goes with them, and stays where a read-only component has a use for it: on text and with parts that take the
//! focus.

use craft_behavior::{AccessAction, Input, PartKey, PartRef, Sense};
use craft_ui::contract::{Access, Common, Component, Cx, Focus as _, MeasureCx, Name, PartsCx, Props as _, Role, Show as _};
use craft_ui::runtime::focus::KeyUse;
use craft_ui::style::StyleCx;
use craft_ui::testing::access::Declared;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Id, Rect, Vec2, pos2};
use std::cell::Cell;
use std::rc::Rc;

const FACE: PartKey = PartKey::new("face");
const STOP: PartKey = PartKey::new("stop");
const CHEVRON: PartKey = PartKey::new("chevron");
const LATER: PartKey = PartKey::new("later");

/// A closed disclosure button.
#[derive(craft_ui::contract::Component)]
struct Fold {
    #[common]
    common: Common,
}

impl Component for Fold {
    const ROLE: Role = Role::BUTTON;
    type Style = PlainStyle;
    type Output = egui::Response;

    fn style(_: &StyleCx<'_>, _: FoldStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(120.0, 30.0)
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        access.expanded(false);
    }

    fn finish(self, cx: Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

/// A closed picker whose face, a part with no node, opens the list.
#[derive(craft_ui::contract::Component)]
struct Picker {
    #[common]
    common: Common,
}

impl Component for Picker {
    const ROLE: Role = Role::BUTTON;
    type Style = PlainStyle;
    type Output = egui::Response;

    fn style(_: &StyleCx<'_>, _: PickerStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(120.0, 30.0)
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        cx.part(FACE, rect).sense(Sense::CLICK).pointer_only("the picker opens with the keys").toggles("list");
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        access.expanded(false);
    }

    fn finish(self, cx: Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

/// What `Panel` was asked: Collapse requests it took on its chevron, and clicks on its later part.
#[derive(Default)]
struct Seen {
    collapsed: Cell<usize>,
    clicked: Cell<usize>,
    /// Whether the app has closed the later part.
    closed: Cell<bool>,
    /// Whether a click on the later part no longer opens or closes anything.
    plain: Cell<bool>,
}

/// Three open parts: a focus stop, a pointer-only chevron that takes the request itself, and a pointer-only part whose
/// click opens and closes.
#[derive(craft_ui::contract::Component)]
struct Panel {
    #[common]
    common: Common,
    seen: Rc<Seen>,
}

impl Component for Panel {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = egui::Response;

    fn keys(&self) -> KeyUse {
        KeyUse::of(Input::Pointer)
    }

    fn style(_: &StyleCx<'_>, _: PanelStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(150.0, 30.0)
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let third = rect.width() / 3.0;
        let cell = |at: f32| Rect::from_min_max(pos2(rect.min.x + third * at, rect.min.y), pos2(rect.min.x + third * (at + 1.0), rect.max.y));
        cx.part(STOP, cell(0.0)).sense(Sense::CLICK | Sense::FOCUS).focusable();
        cx.part(CHEVRON, cell(1.0)).sense(Sense::CLICK).pointer_only("the stop opens and closes with the keys");
        cx.part(LATER, cell(2.0)).sense(Sense::CLICK).pointer_only("the stop opens and closes with the keys");
    }

    fn part_expanded(&self, _: PartRef, _: bool) -> Option<bool> {
        (!self.seen.plain.get()).then(|| !self.seen.closed.get())
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        for (part, name) in [(STOP, "Stop"), (CHEVRON, "Chevron"), (LATER, "Later")] {
            let node = access.node(part, Role::BUTTON).expanded(part != LATER || !self.seen.closed.get());
            node.name = Name::Text(name.to_owned());
            if part == LATER {
                node.expands_by_click();
            }
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let collapses = |request: &craft_behavior::AccessRequest| request.target == Some(CHEVRON.into()) && request.action == AccessAction::Collapse;
        if cx.intents().take_access_where(collapses).is_some() {
            self.seen.collapsed.set(self.seen.collapsed.get() + 1);
        }
        if cx.part_activated(LATER).is_some() {
            self.seen.clicked.set(self.seen.clicked.get() + 1);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

#[trial]
fn a_read_only_node_offers_expand_and_collapse_only_where_they_are_served() {
    let read_only = Rc::new(Cell::new(false));
    let root = Rc::new(Cell::new(Id::NULL));
    let seen = Rc::new(Seen::default());
    let (gate, shown, held) = (read_only.clone(), root.clone(), seen.clone());
    let mut fixture = Fixture::new(move |ui| {
        Fold { common: Common::new() }.label("Fold").read_only(gate.get()).show(ui);
        Picker { common: Common::new() }.label("Picker").read_only(gate.get()).show(ui);
        shown.set(Panel { common: Common::new(), seen: held.clone() }.label("Panel").read_only(gate.get()).show(ui).id);
    });
    for on in [false, true] {
        read_only.set(on);
        fixture.settle();
        let tree = fixture.tree();
        let fold = fixture.by_label("Fold").expect("the disclosure");
        let part = |key: PartKey| fixture.part(root.get(), key).expect("the part's node");
        let (stop, chevron, later) = (part(STOP), part(CHEVRON), part(LATER));
        assert_eq!(tree.expanded_of(fold.node), Some(false), "the disclosure reports it is closed (read-only: {on})");
        for node in [stop.node, chevron.node, later.node] {
            assert_eq!(tree.expanded_of(node), Some(true), "each part reports it is open (read-only: {on})");
        }
        assert_eq!(tree.declares_key(fold.node, Declared::Click), !on, "the disclosure's Click (read-only: {on})");
        assert_eq!(tree.declares_key(fold.node, Declared::Expand), !on, "the disclosure's Expand (read-only: {on})");
        let picker = fixture.by_label("Picker").expect("the picker");
        assert!(tree.declares_key(picker.node, Declared::Expand), "the picker's face takes Expand (read-only: {on})");
        assert_eq!(tree.declares_key(picker.node, Declared::Click), !on, "the picker's Click (read-only: {on})");
        assert_eq!(tree.declares_key(stop.node, Declared::Collapse), !on, "the focus stop's Collapse (read-only: {on})");
        assert_eq!(tree.declares_key(later.node, Declared::Collapse), !on, "the clicked part's Collapse (read-only: {on})");
        assert!(tree.declares_key(chevron.node, Declared::Collapse), "the chevron takes Collapse itself (read-only: {on})");
        let before = (seen.collapsed.get(), seen.clicked.get());
        fixture.access(AccessActionKind::Collapse, &chevron).settle();
        fixture.access(AccessActionKind::Collapse, &later).settle();
        assert_eq!(seen.collapsed.get(), before.0 + 1, "the chevron's Collapse is served (read-only: {on})");
        assert_eq!(seen.clicked.get(), before.1 + usize::from(!on), "Collapse clicks the later part only while editable (read-only: {on})");
    }
    // A request on the node an editable panel left, in the pass that turns the panel read-only.
    read_only.set(false);
    fixture.settle();
    let later = fixture.part(root.get(), LATER).expect("the later part's node");
    assert!(fixture.tree().declares_key(later.node, Declared::Collapse), "the editable part offers Collapse again");
    let before = seen.clicked.get();
    read_only.set(true);
    fixture.access(AccessActionKind::Collapse, &later).settle();
    assert_eq!(seen.clicked.get(), before, "a panel that has turned read-only takes no click from an earlier Collapse");
    // A request on the node of a part that the app opens or closes in the pass that takes the request.
    read_only.set(false);
    for (closes, request) in [(true, AccessActionKind::Collapse), (false, AccessActionKind::Expand)] {
        fixture.settle();
        let later = fixture.part(root.get(), LATER).expect("the later part's node");
        assert_eq!(fixture.tree().expanded_of(later.node), Some(closes), "the part still reports its earlier state");
        seen.closed.set(closes);
        fixture.access(request, &later).settle();
        assert_eq!(seen.clicked.get(), before, "a part that is already as {request:?} asks takes no click");
    }
    // A request on the node of a part whose click means something else in the pass that takes the request.
    let later = fixture.part(root.get(), LATER).expect("the later part's node");
    seen.plain.set(true);
    fixture.access(AccessActionKind::Collapse, &later).settle();
    assert_eq!(seen.clicked.get(), before, "a part that no longer opens and closes takes no click from an earlier Collapse");
}
