use super::kit::{Count, Dismissed, ROW_H, RowOut};
use craft_behavior::{Axis, ItemSource, Selection, Sense, SpanLayout};
use craft_ui::contract::{
    Collection, CollectionProps, CollectionResponse, Common, Component, ContainerProps, Cx, PaintUi, PartsCx, Props as _, Role, ShowCollection as _,
    Sizing,
};
use craft_ui::runtime::access::Access;
use craft_ui::style::StyleCx;
use craft_ui::testing::{Frames, pointer, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Id, Rect, Ui};
use std::cell::{Cell, RefCell};

#[derive(Default)]
struct Log {
    hooks: RefCell<Vec<&'static str>>,
    hovered: Cell<bool>,
}

#[derive(Component)]
struct Leaf {
    #[common]
    common: Common,
    inert: bool,
    axis: Axis,
    log: &'static Log,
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

    fn sense(&self) -> Sense {
        Sense::HOVER
    }

    fn parts(&mut self, _: Rect, _: &mut PartsCx<'_, Self>) {
        self.log.hooks.borrow_mut().push("parts");
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        self.log.hooks.borrow_mut().push("update");
        self.log.hovered.set(cx.response.hovered());
    }

    fn paint(&mut self, _: &mut PaintUi<'_>, _: &Cx<'_, Self>) {
        self.log.hooks.borrow_mut().push("paint");
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        self.log.hooks.borrow_mut().push("access");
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

fn show(ui: &mut Ui, inert: bool, axis: Axis, log: &'static Log, row: &Cell<Rect>) -> Id {
    Members { common: Common::new(), props: ContainerProps::new().sizing(Sizing::Fill), items: CollectionProps::new() }
        .label("Members")
        .id_salt("members")
        .show_items(ui, &Count(1), &mut |_, cx| {
            row.set(cx.rect);
            Leaf { common: Common::new(), inert, axis, log }.label("Member")
        })
        .response
        .id
}

#[trial]
fn explicitly_inert_members_skip_preparation_painting_accessibility_and_hover() {
    let mut frames = Frames::new();
    let log: &'static Log = Box::leak(Box::default());
    let row = Cell::new(Rect::NOTHING);
    let mut owner = Id::NULL;
    let inert = Cell::new(false);
    let mut scene = |ui: &mut Ui| owner = show(ui, inert.get(), Axis::X, log, &row);
    frames.idle(3, &mut scene);
    frames.frame(vec![pointer::moved(row.get().center())], &mut scene);
    assert!(log.hovered.get());
    inert.set(true);
    log.hooks.borrow_mut().clear();
    log.hovered.set(false);
    frames.frame(vec![pointer::moved(row.get().center())], &mut scene);
    assert!(log.hooks.borrow().is_empty());
    assert!(!log.hovered.get());
    assert!(!frames.tree().has(craft_ui::contract::item_node(owner, &0_usize)));
}

#[trial]
fn inert_members_cannot_be_selected_or_lead_and_cancel_an_active_rename() {
    use craft_behavior::{CancelReason, EditEvent};
    use craft_ui::contract::{CollectionEvent, SelectMode, item_node, request_rename};
    use craft_ui::runtime::access::focused_node;

    let mut frames = Frames::new();
    let log: &'static Log = Box::leak(Box::default());
    let inert = Cell::new(true);
    let owner = Cell::new(Id::NULL);
    let row = Cell::new(Rect::NOTHING);
    let events = RefCell::new(Vec::new());
    let leads = RefCell::new(Vec::new());
    let mut scene = |ui: &mut Ui| {
        let ctx = ui.ctx().clone();
        let output = Members {
            common: Common::new(),
            props: ContainerProps::new().sizing(Sizing::Fill),
            items: CollectionProps::new().select(SelectMode::Single).rename(true),
        }
        .id_salt("selectable members")
        .show_items(ui, &Count(1), &mut |_, cx| {
            row.set(cx.rect);
            if !craft_ui::testing::is_measuring(&ctx) {
                leads.borrow_mut().push(cx.row.lead);
            }
            Leaf { common: Common::new(), inert: inert.get(), axis: Axis::Y, log }.label("Selectable member")
        });
        owner.set(output.response.id);
        events.borrow_mut().extend(output.events);
    };
    frames.idle(3, &mut scene);
    pointer::click(&mut frames, row.get().center(), &mut scene);
    assert!(!events.borrow().iter().any(|event| matches!(event, CollectionEvent::Selection { .. })));
    assert!(!leads.borrow().iter().any(|lead| *lead));
    assert_ne!(focused_node(&frames.ctx), Some(item_node(owner.get(), &0_usize)));

    inert.set(false);
    frames.idle(3, &mut scene);
    pointer::click(&mut frames, row.get().center(), &mut scene);
    assert!(events.borrow().iter().any(|event| matches!(event, CollectionEvent::Selection { .. })));
    request_rename(&frames.ctx, owner.get(), &0_usize);
    frames.idle(3, &mut scene);
    assert!(events.borrow().iter().any(|event| matches!(event, CollectionEvent::Rename(EditEvent::Begin { .. }))));

    events.borrow_mut().clear();
    leads.borrow_mut().clear();
    inert.set(true);
    frames.idle(3, &mut scene);
    assert!(!leads.borrow().iter().any(|lead| *lead));
    assert_ne!(focused_node(&frames.ctx), Some(item_node(owner.get(), &0_usize)));
    assert_eq!(
        events
            .borrow()
            .iter()
            .filter(|event| matches!(event, CollectionEvent::Rename(EditEvent::Cancel { reason: CancelReason::Removed, .. })))
            .count(),
        1
    );
    inert.set(false);
    events.borrow_mut().clear();
    frames.idle(3, &mut scene);
    assert!(!events.borrow().iter().any(|event| matches!(event, CollectionEvent::Rename(_))));
}

#[trial]
fn collection_members_preserve_their_accessibility_orientation() {
    for (axis, expected) in [(Axis::X, egui::accesskit::Orientation::Horizontal), (Axis::Y, egui::accesskit::Orientation::Vertical)] {
        let mut frames = Frames::new();
        let log: &'static Log = Box::leak(Box::default());
        let row = Cell::new(Rect::NOTHING);
        let mut owner = Id::NULL;
        frames.frame(vec![], |ui| owner = show(ui, false, axis, log, &row));
        let node_id = craft_ui::contract::item_node(owner, &0_usize).accesskit_id();
        let tree = frames.tree();
        let node = &tree.update().nodes.iter().find(|(id, _)| *id == node_id).expect("the member reports its node").1;
        assert_eq!(node.orientation(), Some(expected));
    }
}
