use super::kit::{Count, Dismissed, ROW_H, RowOut};
use craft_behavior::{Axis, ItemSource, Selection, SpanLayout};
use craft_ui::contract::{
    Collection, CollectionProps, CollectionResponse, Common, Component, ContainerProps, Cx, MeasureCx, Props as _, Role, ShowCollection as _, Sizing,
};
use craft_ui::runtime::access::Access;
use craft_ui::style::StyleCx;
use craft_ui::testing::{Frames, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Id, Rect, Ui, Vec2};
use std::cell::RefCell;

const MEMBER_W: f32 = 120.0;

#[derive(Component)]
struct Leaf {
    #[common]
    common: Common,
    axis: Axis,
    inert: bool,
}

impl Component for Leaf {
    const ROLE: Role = Role::LIST_ITEM;
    type Style = PlainStyle;
    type Output = RowOut;

    fn style(_: &StyleCx<'_>, _: LeafStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn inert(&self) -> bool {
        self.inert
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(MEMBER_W, ROW_H)
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        access.orientation(self.axis);
    }

    fn finish(self, cx: Cx<'_, Self>) -> RowOut {
        RowOut { response: cx.response.clone(), event: None }
    }
}

#[derive(Component)]
#[component(collection)]
struct Members {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    items: CollectionProps,
}

impl Component for Members {
    const ROLE: Role = Role::LIST;
    type Style = PlainStyle;
    type Output = CollectionResponse<usize, Dismissed>;

    fn style(_: &StyleCx<'_>, _: MembersStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> Self::Output {
        cx.collection_response()
    }
}

impl Collection for Members {
    const MEMBERS: bool = true;
    type Key = usize;
    type ItemLayout = SpanLayout;
    type Selection = Selection<usize>;
    type Item<'r> = Leaf;
    type ItemEvent = Dismissed;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    fn item_layout(&self, source: &dyn ItemSource<usize>, width: f32, _: &StyleCx<'_>) -> SpanLayout {
        SpanLayout::new(source, width, ROW_H)
    }
}

fn show(ui: &mut Ui, axis: Axis) -> Id {
    Members { common: Common::new(), props: ContainerProps::new().sizing(Sizing::Fill), items: CollectionProps::new() }
        .label("Members")
        .id_salt("members")
        .show_items(ui, &Count(1), &mut |_, _| Leaf { common: Common::new(), axis, inert: false }.label("Member"))
        .response
        .id
}

#[trial]
fn members_measure_the_same_whether_or_not_they_report_inert() {
    let width = |inert: bool| {
        let mut frames = Frames::new();
        let mut rect = Rect::NOTHING;
        let mut scene = |ui: &mut Ui| {
            rect = Members { common: Common::new(), props: ContainerProps::new(), items: CollectionProps::new() }
                .label("Members")
                .id_salt("measured members")
                .show_items(ui, &Count(1), &mut |_, _| Leaf { common: Common::new(), axis: Axis::Y, inert }.label("Member"))
                .response
                .rect;
        };
        frames.idle(3, &mut scene);
        rect.width()
    };
    assert!(width(false) >= MEMBER_W);
    assert_eq!(width(true), width(false));
}

#[trial]
fn a_scrolled_members_collection_builds_only_the_rows_in_view() {
    let mut frames = Frames::new();
    let built = RefCell::new(Vec::new());
    let mut scene = |ui: &mut Ui| {
        ui.set_max_height(ROW_H * 4.0);
        Members { common: Common::new(), props: ContainerProps::new().sizing(Sizing::Fill), items: CollectionProps::new() }
            .label("Members")
            .id_salt("long members")
            .show_items(ui, &Count(1000), &mut |key, _| {
                built.borrow_mut().push(*key);
                Leaf { common: Common::new(), axis: Axis::Y, inert: false }.label("Member")
            });
    };
    frames.idle(3, &mut scene);
    assert!(!built.borrow().is_empty());
    assert!(built.borrow().iter().all(|&key| key < 100), "built rows far outside the view");
}

#[trial]
fn collection_members_preserve_their_accessibility_orientation() {
    for (axis, expected) in [(Axis::X, egui::accesskit::Orientation::Horizontal), (Axis::Y, egui::accesskit::Orientation::Vertical)] {
        let mut frames = Frames::new();
        let mut owner = Id::NULL;
        frames.frame(vec![], |ui| owner = show(ui, axis));
        let node_id = craft_ui::contract::item_node(owner, &0_usize).accesskit_id();
        let tree = frames.tree();
        let node = &tree.update().nodes.iter().find(|(id, _)| *id == node_id).expect("the member reports its node").1;
        assert_eq!(node.orientation(), Some(expected));
    }
}
