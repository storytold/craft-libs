//! A component that reports `Role::PASS_THROUGH`: assistive technology passes over its node, so the node offers no
//! action and its parts carry theirs, and the parts still lie in the left-to-right axis the component declares. A part
//! whose press the whole component takes offers the click the component's own node does not (`SubNode::click`,
//! `Access::no_click`).

use craft_behavior::{PartKey, PartRef, Sense};
use craft_ui::contract::{Access, Common, Component, Cx, Focus as _, MeasureCx, Name, PartsCx, Pointer as _, Props as _, Role, Show as _};
use craft_ui::style::StyleCx;
use craft_ui::testing::access::Declared;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Id, Rect, Vec2, pos2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const CELL: PartKey = PartKey::new("cell");

/// What the owner saw: its id and the parts a key or a click activated.
#[derive(Default)]
struct Seen {
    root: Cell<Option<Id>>,
    activated: RefCell<Vec<Option<PartRef>>>,
}

/// Two focusable cells under one press the whole lane takes.
#[derive(craft_ui::contract::Component)]
struct Lane {
    #[common]
    common: Common,
    seen: Rc<Seen>,
    unnamed: bool,
    /// Whether the cells offer the click in place of the lane.
    cells_click: bool,
}

impl Component for Lane {
    const ROLE: Role = Role::GROUP;
    const ALT_ROLES: &'static [Role] = &[Role::PASS_THROUGH];
    type Style = PlainStyle;
    type Output = egui::Response;

    fn sense(&self) -> Sense {
        Sense::CLICK
    }

    fn style(_: &StyleCx<'_>, _: LaneStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(100.0, 40.0)
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let middle = rect.center().x;
        cx.part(CELL.at(0), Rect::from_min_max(rect.min, pos2(middle, rect.max.y))).sense(Sense::HOVER).focusable();
        cx.part(CELL.at(1), Rect::from_min_max(pos2(middle, rect.min.y), rect.max)).sense(Sense::HOVER).focusable();
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        if self.unnamed {
            access.role(Role::PASS_THROUGH);
        }
        access.custom_action(1, "Clear".into());
        if self.cells_click {
            access.no_click();
        }
        for n in 0..2 {
            let node = access.node(CELL.at(n), Role::BUTTON);
            node.name = Name::Text(format!("Cell {n}"));
            if self.cells_click {
                node.click();
            }
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if cx.activation().is_some() {
            self.seen.activated.borrow_mut().push(cx.active_part());
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> egui::Response {
        self.seen.root.set(Some(cx.response.id));
        cx.response.clone()
    }
}

fn lane(unnamed: bool, cells_click: bool) -> (Fixture, Rc<Seen>) {
    let seen = Rc::<Seen>::default();
    let shown = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        Lane { common: Common::new(), seen: shown.clone(), unnamed, cells_click }.label("Lane").ltr_axis().show(ui);
    });
    fixture.settle();
    (fixture, seen)
}

#[trial]
fn a_node_assistive_technology_passes_over_offers_no_action() {
    for unnamed in [false, true] {
        let (fixture, seen) = lane(unnamed, false);
        let own = fixture.node_of(seen.root.get().expect("the lane was shown")).expect("the lane's node").node;
        for (action, what) in [(Declared::Click, "Click"), (Declared::Custom, "its custom action")] {
            assert_eq!(fixture.tree().declares_key(own, action), !unnamed, "{what} of the lane's node (passed over: {unnamed})");
        }
        let cell = fixture.by_label("Cell 0").expect("the first cell").node;
        assert!(fixture.tree().declares_key(cell, Declared::Focus), "the cells keep their own actions (passed over: {unnamed})");
    }
}

#[trial]
fn the_parts_of_a_passed_over_node_lie_in_its_left_to_right_axis() {
    for unnamed in [false, true] {
        let (fixture, _) = lane(unnamed, false);
        let cell = fixture.by_label("Cell 1").expect("the second cell").node;
        assert!(fixture.tree().in_ltr_axis(cell), "the lane keeps its axis (passed over: {unnamed})");
    }
}

#[trial]
fn a_part_offers_the_click_its_component_takes_and_activates_on_it() {
    let (mut fixture, seen) = lane(false, true);
    let own = fixture.node_of(seen.root.get().expect("the lane was shown")).expect("the lane's node").node;
    assert!(!fixture.tree().declares_key(own, Declared::Click), "a click on the lane would name no cell");
    let cell = fixture.by_label("Cell 1").expect("the second cell");
    assert!(fixture.tree().declares_key(cell.node, Declared::Click), "the cell offers the click");
    fixture.access(AccessActionKind::Click, &cell).settle();
    assert_eq!(*seen.activated.borrow(), [Some(CELL.at(1))], "the click activates the cell it names, once");
}
