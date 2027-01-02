//! `runtime::access::bounds`: the rect automation clicks hides what the access tree hides.

use craft_ui::contract::{Common, Component, Container, ContainerProps, Cx, Mount, Overlay, Props as _, Role, Show as _, ShowContainer as _};
use craft_ui::runtime::access::bounds;
use craft_ui::style::StyleCx;
use craft_ui::testing::{Frames, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Rect, Response, Ui, Vec2};
use std::cell::Cell;

/// A button-like leaf with a fixed size.
#[derive(craft_ui::contract::Component)]
struct Apply {
    #[common]
    common: Common,
}

impl Component for Apply {
    const ROLE: Role = Role::BUTTON;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: ApplyStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::new(80.0, 24.0))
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

/// A shown button answers its last pass's rect; a button not shown this pass answers `None`; the same button behind
/// an open modal answers `None`, as the access tree hides it.
#[trial]
fn bounds_of_a_part_behind_a_modal_is_none() {
    let mut frames = Frames::new();
    let shown: Cell<Option<(egui::Id, Rect)>> = Cell::new(None);
    let button = |ui: &mut Ui| {
        let response = Apply { common: Common::new() }.label("Apply").id_salt("apply").show(ui);
        shown.set(Some((response.id, response.rect)));
    };

    for _ in 0..2 {
        frames.frame(vec![], button);
    }
    let Some((id, rect)) = shown.get() else { panic!("the button was shown") };
    assert!(rect.width() > 0.0 && rect.height() > 0.0, "the button has area: {rect:?}");
    assert_eq!(bounds(&frames.ctx, id), Some(rect), "a shown button answers its rect");

    frames.frame(vec![], |_| {});
    assert_eq!(bounds(&frames.ctx, id), None, "a button not shown this pass has no rect");

    // The modal registers at the end of a pass and egui takes its layer at the next pass's start, so a few frames
    // settle it before the check.
    for _ in 0..4 {
        frames.frame(vec![], |ui| {
            button(ui);
            let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
            Modal { common: Common::new(), props }.id_salt("modal").show(ui, |_, _| {});
        });
    }
    let Some((behind, _)) = shown.get() else { panic!("the button was shown") };
    assert_eq!(behind, id, "the button keeps its id under the modal");
    assert!(frames.ctx.read_response(id).is_some(), "the button was shown this pass");
    assert_eq!(bounds(&frames.ctx, id), None, "a button behind the open modal has no rect");
}

/// A modal that egui alone shows, with no framework modal layer, hides the button behind it as the access tree does,
/// while a button inside it keeps its rect.
#[trial]
fn bounds_behind_an_egui_modal_is_none() {
    let mut frames = Frames::new();
    let behind: Cell<Option<(egui::Id, Rect)>> = Cell::new(None);
    let inside: Cell<Option<(egui::Id, Rect)>> = Cell::new(None);

    // egui takes the modal's layer at the next pass's start, so a few frames settle it before the check.
    for _ in 0..4 {
        frames.frame(vec![], |ui| {
            let response = Apply { common: Common::new() }.label("Apply").id_salt("behind").show(ui);
            behind.set(Some((response.id, response.rect)));
            egui::Modal::new(egui::Id::unique("egui-modal")).show(ui.ctx(), |ui| {
                let response = Apply { common: Common::new() }.label("OK").id_salt("inside").show(ui);
                inside.set(Some((response.id, response.rect)));
            });
        });
    }
    let Some((behind, _)) = behind.get() else { panic!("the button behind was shown") };
    let Some((inside, rect)) = inside.get() else { panic!("the button inside was shown") };
    assert!(frames.ctx.memory(|memory| memory.top_modal_layer()).is_some(), "egui's modal is open");
    assert_eq!(bounds(&frames.ctx, behind), None, "a button behind egui's modal has no rect");
    assert_eq!(bounds(&frames.ctx, inside), Some(rect), "a button inside egui's modal keeps its rect");
}

/// A widget on a transformed body's sublayer is judged by the layer the body is a sublayer of, as the access tree
/// judges it: inside the modal it keeps its rect, and behind the modal it has none.
#[trial]
fn bounds_of_a_transformed_body_follows_its_layer() {
    use craft_behavior::{CanvasTransform, Sense};
    use craft_ui::testing::sensing::{ProbeRoot, show};
    let probe = |name: &'static str, at: egui::Pos2| {
        ProbeRoot::new(name, Rect::from_min_size(at, Vec2::new(60.0, 30.0)), Sense::HOVER)
            .arena()
            .transformed(CanvasTransform::new(1.0, Vec2::ZERO))
            .blocker(Vec2::new(60.0, 30.0))
    };
    let mut frames = Frames::new();
    // The modal registers at the end of a pass and egui takes its layer at the next pass's start, so a few frames
    // settle it before the check.
    for _ in 0..4 {
        frames.frame(vec![], |ui| {
            let at = ui.max_rect().min;
            show(ui, &[probe("bounds_body_behind", at)]);
            let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
            Modal { common: Common::new(), props }.id_salt("body_modal").show(ui, |ui, _| {
                // The button gives the modal's body room, so the transformed body over it has area.
                let at = Apply { common: Common::new() }.label("OK").id_salt("body_modal_ok").show(ui).rect.min;
                show(ui, &[probe("bounds_body_inside", at)]);
            });
        });
    }
    let behind = ProbeRoot::transform_widget("bounds_body_behind");
    let inside = ProbeRoot::transform_widget("bounds_body_inside");
    let layer = |id| frames.ctx.read_response(id).map(|response| response.layer_id);
    let (Some(behind_layer), Some(inside_layer)) = (layer(behind), layer(inside)) else { panic!("both bodies were shown this pass") };
    assert_ne!(Some(inside_layer), layer(ProbeRoot::id("bounds_body_inside")), "the body inside shows on a sublayer of its own");
    assert!(frames.ctx.memory(|memory| memory.is_above_modal_layer(inside_layer)), "egui orders the body inside above the modal");
    assert!(!frames.ctx.memory(|memory| memory.is_above_modal_layer(behind_layer)), "egui orders the body behind below the modal");
    assert_eq!(bounds(&frames.ctx, behind), None, "a widget of a body behind the modal has no rect");
    assert!(bounds(&frames.ctx, inside).is_some(), "a widget of a body inside the modal keeps its rect");
}
