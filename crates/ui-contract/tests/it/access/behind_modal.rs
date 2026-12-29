//! Controls behind a modal layer: hidden from assistive technology and reported disabled, from the pass the modal first
//! shows in, and operable again once it closes.

use craft_behavior::Sense;
use craft_ui::contract::{Common, Component, Container, ContainerProps, Cx, Mount, Overlay, Props as _, Role, Show as _, ShowContainer as _};
use craft_ui::style::StyleCx;
use craft_ui::testing::access::{AccessTree, Declared, NodeKey};
use craft_ui::testing::{Frames, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Id, Response, Ui, Vec2};
use std::cell::Cell;

/// A button: it takes clicks and the focus.
#[derive(craft_ui::contract::Component)]
struct AddLayer {
    #[common]
    common: Common,
}

impl Component for AddLayer {
    const ROLE: Role = Role::BUTTON;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: AddLayerStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::new(80.0, 24.0))
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// A modal layer with an empty body.
#[derive(craft_ui::contract::Component)]
#[component(container)]
struct Modal {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
}

impl Component for Modal {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: ModalStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::new(120.0, 60.0))
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for Modal {}

/// Whether the platform update of `tree` reports the node of `id` disabled, hidden nodes included: a node behind a modal
/// is hidden, and an application's accessibility test still reads its state (production TextureCraft's
/// an_accessibility_action_cannot_add_a_layer_behind_a_dialog_from_its_opening_pass).
fn disabled_in(tree: &AccessTree, id: Id) -> Option<bool> {
    let key = NodeKey::of(id).raw();
    tree.update().nodes.iter().find(|(node, _)| node.0 == key).map(|(_, node)| node.is_disabled())
}

/// A button behind a modal is reported disabled in the very pass the modal first shows in, not a frame later, and
/// enabled again once the modal closes. Before the modal it is an enabled control.
#[trial]
fn a_control_behind_a_modal_is_disabled_from_the_pass_the_modal_opens_in() {
    let mut frames = Frames::new();
    let modal = Cell::new(false);
    let button = Cell::new(Id::NULL);
    let mut show = |ui: &mut Ui| {
        button.set(AddLayer { common: Common::new() }.label("Add paint layer").id_salt("add").show(ui).id);
        if modal.get() {
            let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
            Modal { common: Common::new(), props }.id_salt("modal").show(ui, |_, _| {});
        }
    };
    frames.idle(3, &mut show);
    let before = frames.tree();
    assert!(before.declares(button.get(), Declared::Click), "the button is a control");
    assert_eq!(disabled_in(&before, button.get()), Some(false), "with no modal the button is enabled");

    modal.set(true);
    frames.frame(vec![], &mut show);
    assert_eq!(disabled_in(&frames.tree(), button.get()), Some(true), "in the pass the modal opens in the button behind it is disabled");
    frames.idle(3, &mut show);
    assert_eq!(disabled_in(&frames.tree(), button.get()), Some(true), "it stays disabled while the modal is open");

    modal.set(false);
    frames.frame(vec![], &mut show);
    assert_eq!(disabled_in(&frames.tree(), button.get()), Some(false), "in the pass the modal closes in the button is enabled again");
}

/// Controls on layers the overlay does not order, in the modal's tier or a lower one (a docking host's panel areas, as
/// TextureCraft's Layers toolbar), are behind the modal from the pass it opens in, as the window's own content is; a
/// control inside the modal stays enabled and shown.
#[trial]
fn controls_on_unordered_layers_of_the_modals_tier_are_disabled_and_the_modals_own_stay_enabled() {
    let mut frames = Frames::new();
    let modal = Cell::new(false);
    let panels: [Cell<Id>; 3] = [Cell::new(Id::NULL), Cell::new(Id::NULL), Cell::new(Id::NULL)];
    let inside = Cell::new(Id::NULL);
    let orders = [egui::Order::Background, egui::Order::Middle, egui::Order::Foreground];
    let mut show = |ui: &mut Ui| {
        for (at, (order, panel)) in orders.iter().zip(&panels).enumerate() {
            egui::Area::new(Id::unique(("panel", at))).order(*order).fixed_pos(egui::pos2(10.0, 10.0 + 40.0 * at as f32)).show(ui.ctx(), |ui| {
                panel.set(AddLayer { common: Common::new() }.label("Add paint layer").id_salt(("panel", at)).show(ui).id);
            });
        }
        if modal.get() {
            let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
            Modal { common: Common::new(), props }.id_salt("modal").show(ui, |ui, _| {
                inside.set(AddLayer { common: Common::new() }.label("OK").id_salt("ok").show(ui).id);
            });
        }
    };
    frames.idle(3, &mut show);
    let before = frames.tree();
    for panel in &panels {
        assert_eq!(disabled_in(&before, panel.get()), Some(false), "with no modal every panel's button is enabled");
    }

    modal.set(true);
    frames.frame(vec![], &mut show);
    let opening = frames.tree();
    assert_eq!(disabled_in(&opening, inside.get()), Some(false), "the modal's own button is enabled");
    assert!(opening.has(inside.get()), "and shown");
    // The modal's tier is the highest that holds a panel at or below it; a panel above that tier is above the modal.
    let modal_order = frames.ctx.read_response(inside.get()).map(|response| response.layer_id.order).expect("the modal's button showed");
    for (order, panel) in orders.iter().zip(&panels) {
        let below = *order <= modal_order;
        assert_eq!(disabled_in(&opening, panel.get()), Some(below), "a panel in {order:?} under a modal in {modal_order:?}");
    }
}

/// A panel: a container whose body holds what the caller shows.
#[derive(craft_ui::contract::Component)]
#[component(container)]
struct Panel {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
}

impl Component for Panel {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: PanelStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::new(160.0, 40.0))
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for Panel {}

/// A control whose node the runtime does not write itself (an egui widget an app shows in a panel's body, as
/// TextureCraft's Layers toolbar) sits under a container the marking hides behind a modal: it is disabled with it, in the
/// pass the modal opens in, and enabled again once the modal closes.
#[trial]
fn a_control_inside_a_container_hidden_behind_a_modal_is_disabled() {
    let mut frames = Frames::new();
    let modal = Cell::new(false);
    let button = Cell::new(Id::NULL);
    let mut show = |ui: &mut Ui| {
        Panel { common: Common::new(), props: ContainerProps::new() }.id_salt("layers").show(ui, |ui, _| {
            button.set(ui.button("Add paint layer").id);
        });
        if modal.get() {
            let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
            Modal { common: Common::new(), props }.id_salt("modal").show(ui, |_, _| {});
        }
    };
    frames.idle(3, &mut show);
    assert_eq!(disabled_in(&frames.tree(), button.get()), Some(false), "with no modal the panel's button is enabled");

    modal.set(true);
    frames.frame(vec![], &mut show);
    assert_eq!(disabled_in(&frames.tree(), button.get()), Some(true), "in the pass the modal opens in the button inside the panel is disabled");

    modal.set(false);
    frames.frame(vec![], &mut show);
    assert_eq!(disabled_in(&frames.tree(), button.get()), Some(false), "in the pass the modal closes in it is enabled again");
}
