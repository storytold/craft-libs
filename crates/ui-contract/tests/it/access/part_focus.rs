//! A screen reader focusing a focusable sub-node with no focus stop of its own (a pointer-only part) hands the request
//! to the owner as an access intent naming the part; a sub-node with its own stop takes the focus as before.

use craft_behavior::{AccessAction, Input, Intent, PartKey, PartRef, Sense};
use craft_ui::contract::{Access, Common, Component, Cx, Focus as _, MeasureCx, Name, PartsCx, Pointer as _, Props as _, Role, Show as _};
use craft_ui::runtime::access::{SubDecl, SubNode, report_sub};
use craft_ui::runtime::focus::KeyUse;
use craft_ui::style::StyleCx;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Id, Rect, Vec2, pos2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const LOOSE: PartKey = PartKey::new("loose");
const STOP: PartKey = PartKey::new("stop");

/// What the owner saw.
struct Seen {
    focused: RefCell<Vec<Option<PartRef>>>,
    clicked: RefCell<Vec<Option<PartRef>>>,
    activations: Cell<usize>,
    root: Cell<Id>,
}

/// A pointer-only part reported as a focusable sub-node, and a part with a focus stop of its own.
#[derive(craft_ui::contract::Component)]
struct Spots {
    #[common]
    common: Common,
    seen: Rc<Seen>,
}

impl Component for Spots {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = egui::Response;

    fn keys(&self) -> KeyUse {
        KeyUse::of(Input::Pointer)
    }

    fn style(_: &StyleCx<'_>, _: SpotsStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(100.0, 40.0)
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let half = rect.width() / 2.0;
        let left = Rect::from_min_max(rect.min, pos2(rect.min.x + half, rect.max.y));
        let right = Rect::from_min_max(pos2(rect.min.x + half, rect.min.y), rect.max);
        cx.part(LOOSE.at(0), left).sense(Sense::CLICK).pointer_only("the owner moves its highlight with the keys");
        cx.part(STOP, right).sense(Sense::CLICK).focusable();
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let part = LOOSE.at(0);
        let mut node = SubNode::new(part, Role::MENU_ITEM);
        node.name = Name::Text("Loose".to_owned());
        report_sub(
            &cx.core.ctx,
            &SubDecl {
                owner: cx.core.id,
                component: "Spots",
                node: &node,
                rect: cx.part(part).rect,
                enabled: true,
                focusable: true,
                clickable: true,
                active: false,
                face: None,
                label: "Loose",
                parent: cx.core.id,
            },
        );
        access.node(STOP, Role::BUTTON).name = Name::Text("Stop".to_owned());
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        while let Some(request) = cx.intents().take_access_where(|request| request.action == AccessAction::Focus) {
            self.seen.focused.borrow_mut().push(request.target);
        }
        while let Some(request) = cx.intents().take_access_where(|request| request.action == AccessAction::Click) {
            self.seen.clicked.borrow_mut().push(request.target);
        }
        if cx.intents().take(Intent::Activate) {
            self.seen.activations.set(self.seen.activations.get() + 1);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

fn spots() -> (Fixture, Rc<Seen>) {
    let seen =
        Rc::new(Seen { focused: RefCell::new(Vec::new()), clicked: RefCell::new(Vec::new()), activations: Cell::new(0), root: Cell::new(Id::NULL) });
    let shown = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let response = Spots { common: Common::new(), seen: shown.clone() }.label("Spots").show(ui);
        shown.root.set(response.id);
    });
    fixture.settle();
    (fixture, seen)
}

#[trial]
fn focusing_a_sub_node_with_no_stop_hands_the_request_to_its_owner() {
    let (mut fixture, seen) = spots();
    let root = seen.root.get();
    let loose = fixture.part(root, LOOSE.at(0)).expect("the pointer-only part's sub-node");
    fixture.access(AccessActionKind::Focus, &loose);
    fixture.settle();
    assert_eq!(*seen.focused.borrow(), vec![Some(LOOSE.at(0))], "the owner is told which part was focused");
}

#[trial]
fn focusing_a_sub_node_with_its_own_stop_moves_the_focus_there() {
    let (mut fixture, seen) = spots();
    let root = seen.root.get();
    let stop = fixture.part(root, STOP).expect("the stop's sub-node");
    fixture.access(AccessActionKind::Focus, &stop);
    fixture.settle();
    assert!(seen.focused.borrow().is_empty(), "a part with its own stop takes the focus without a request to the owner");
    assert_eq!(fixture.focused_stop(), Some((root, Some(STOP.into()))), "the stop holds the focus");
}

#[trial]
fn clicking_a_sub_node_with_no_stop_hands_the_request_to_its_owner_and_one_with_a_stop_activates_as_before() {
    let (mut fixture, seen) = spots();
    let root = seen.root.get();
    let stop = fixture.part(root, STOP).expect("the stop's sub-node");
    fixture.access(AccessActionKind::Click, &stop);
    fixture.settle();
    assert!(seen.clicked.borrow().is_empty(), "a click on a part with its own stop names no part to the owner");
    assert_eq!(seen.activations.get(), 1, "a click on a part with its own stop activates the owner");
    let loose = fixture.part(root, LOOSE.at(0)).expect("the pointer-only part's sub-node");
    fixture.access(AccessActionKind::Click, &loose);
    fixture.settle();
    assert_eq!(*seen.clicked.borrow(), vec![Some(LOOSE.at(0))], "the owner is told which part was clicked");
    assert_eq!(seen.activations.get(), 1, "a click on a part with no stop does not also activate the owner");
}
