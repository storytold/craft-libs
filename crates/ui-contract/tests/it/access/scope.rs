//! The label scope and the merge rule.

use craft_ui::contract::{Common, Component, Container, ContainerProps, Cx, FieldLabel, Props as _, Role, Show as _, ShowContainer as _};
use craft_ui::runtime::inspect;
use craft_ui::style::StyleCx;
use craft_ui::testing::access::{AccessTree, NodeKey, begin_label_scope};
use craft_ui::testing::memory::global;
use craft_ui::testing::{Frames, trial};
use craft_ui_test_kit::contract::{Panel, PlainStyle, Probe, Seen};
use egui::{Id, Rect, Response, UiBuilder};
use std::cell::{Cell, RefCell};

fn field_label() -> FieldLabel {
    FieldLabel::new(global("access.label", "name"), Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(40.0, 10.0)), "Name")
}

/// One frame of a container with a side label around `controls` probes.
fn field(frames: &mut Frames, controls: usize, keeps_name: bool) -> (Id, Vec<Id>, AccessTree) {
    let container = global("access.field", "scope");
    let mut ids = Vec::new();
    frames.frame(vec![], |ui| {
        ids.clear();
        Panel::new().id(container).show(ui, |ui, _| {
            // The container's body opens the scope; its report step closes it and patches the nodes registered in it.
            begin_label_scope(ui.ctx(), container, field_label());
            for at in 0..controls {
                let seen = RefCell::new(Seen::default());
                Probe::new(&seen).label(format!("Control {at}")).keeps_name(keeps_name).show(ui);
                ids.extend(seen.borrow().id);
            }
        });
    });
    (container, ids, frames.tree())
}

#[trial]
fn several_controls_make_the_container_labelled() {
    let mut frames = Frames::new();
    let (container, ids, tree) = field(&mut frames, 2, false);
    assert_eq!(tree.labelled_by(container), [NodeKey::of(field_label().id)]);
    assert!(ids.iter().all(|id| tree.labelled_by(*id).is_empty()), "the controls keep their own names");
}

#[derive(Component)]
#[component(container)]
struct MergedPanel {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
}

impl Component for MergedPanel {
    const ROLE: Role = Role::Merged;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: MergedPanelStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for MergedPanel {}

#[trial]
fn an_invisible_child_can_report_no_node_to_its_merge_scope() {
    for accesskit in [false, true] {
        let mut frames = Frames::new();
        if !accesskit {
            frames.ctx.disable_accesskit();
        }
        let seen = RefCell::new(Seen::default());
        let child = Cell::new(Id::NULL);
        for invisible in [false, true] {
            frames.frame(Vec::new(), |ui| {
                let (_, recorded) = inspect::record(ui, global("access.merge", "region"), |ui| {
                    MergedPanel { common: Common::new(), props: ContainerProps::new() }.label("Options").show(ui, |ui, _| {
                        let builder = UiBuilder::new();
                        let builder = if invisible { builder.invisible() } else { builder };
                        ui.scope_builder(builder, |ui| {
                            child.set(Probe::new(&seen).label("Control").show(ui).id);
                        });
                    });
                });
                let recorded = recorded.expect("the inspected region was recorded");
                let child_has_node = recorded.elements.iter().any(|element| element.id == child.get() && element.facts.is_some());
                assert_eq!(child_has_node, !invisible, "inspection reports only the visible child");
            });
            if accesskit {
                let tree = frames.tree();
                assert_eq!(tree.name_of(NodeKey::of(child.get())), (!invisible).then_some("Control, Options"));
            }
        }
    }
}
