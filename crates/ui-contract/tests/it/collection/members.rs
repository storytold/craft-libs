use super::kit::{Count, Dismissed, ROW_H, RowOut};
use craft_behavior::{Axis, ItemSource, PartKey, Selection, Sense, SpanLayout};
use craft_ui::contract::{
    Bind, BindMut, Collection, CollectionProps, CollectionResponse, Common, Component, ContainerProps, Cx, MeasureCx, Name, PartsCx, Props as _,
    Role, SelectMode, Show as _, ShowCollection as _, Sizing, Styled as _,
};
use craft_ui::runtime::access::{Access, Numeric};
use craft_ui::style::StyleCx;
use craft_ui::testing::{Frames, Registered, Registry, Story, StoryData, StoryOutput, StoryRegistration, pointer, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Id, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const MEMBER_W: f32 = 120.0;
type NestedSizes = Rc<Cell<Option<[Vec2; 3]>>>;

#[derive(Component)]
struct Leaf {
    #[common]
    common: Common,
    axis: Axis,
    inert: bool,
    nested: Option<NestedSizes>,
    numeric: bool,
    paint: Option<Rc<Cell<(f32, bool)>>>,
}

impl Component for Leaf {
    const ROLE: Role = Role::LIST_ITEM;
    type Style = PlainStyle;
    type Output = RowOut;

    fn style(_: &StyleCx<'_>, _: LeafStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn inert(&self) -> bool {
        assert!(self.nested.is_none(), "direct collection members must not call inert");
        self.inert
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        if let Some(nested) = &self.nested {
            let mut child = Leaf { common: Common::new(), axis: self.axis, inert: true, nested: None, numeric: false, paint: None };
            let face = Leaf { common: Common::new(), axis: self.axis, inert: true, nested: None, numeric: false, paint: None };
            // A component measured straight in the member's scope is not the member, so it reads inert again.
            let mut probe = Leaf { common: Common::new(), axis: self.axis, inert: true, nested: None, numeric: false, paint: None }.id_salt("probe");
            let probed = probe.measure_in(cx.ui, craft_behavior::Proposal::Ideal);
            nested.set(Some([cx.face(face), cx.child("nested", &mut child, craft_behavior::Proposal::Ideal), probed]));
        }
        Vec2::new(MEMBER_W, ROW_H)
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if let Some(paint) = &self.paint {
            paint.set((cx.state().t.on, cx.state().flags.contains(craft_ui::style::Flags::LEAD)));
        }
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        access.orientation(self.axis);
        if self.numeric {
            access.numeric(Numeric::new(0.5, 0.0..=1.0));
        }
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
        .show_items(ui, &Count(1), &mut |_, _| {
            Leaf { common: Common::new(), axis, inert: false, nested: None, numeric: false, paint: None }.label("Member")
        })
        .response
        .id
}

/// The part of a [`Gauge`] that has a number.
const LEVEL: PartKey = PartKey::new("level");

/// A member with a part that offers `SetValue`, which it takes when it `serves`.
#[derive(Component)]
struct Gauge {
    #[common]
    common: Common,
    serves: bool,
}

impl Component for Gauge {
    const ROLE: Role = Role::LIST_ITEM;
    type Style = PlainStyle;
    type Output = RowOut;

    fn style(_: &StyleCx<'_>, _: GaugeStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(MEMBER_W, ROW_H)
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        cx.part(LEVEL, rect.split_left_right_at_fraction(0.5).1).sense(Sense::DRAG).pointer_only("the list has the keys");
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if self.serves {
            let _ = cx.take_part_value(LEVEL);
        }
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        let level = access.node(LEVEL, Role::SLIDER);
        level.name = Name::Text("Level".to_owned());
        level.numeric = Some(Numeric::new(0.5, 0.0..=1.0));
    }

    fn finish(self, cx: Cx<'_, Self>) -> RowOut {
        RowOut { response: cx.response.clone(), event: None }
    }
}

#[derive(Component)]
#[component(collection)]
struct Gauges {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    items: CollectionProps,
}

impl Component for Gauges {
    const ROLE: Role = Role::LIST;
    type Style = PlainStyle;
    type Output = CollectionResponse<usize, Dismissed>;

    fn style(_: &StyleCx<'_>, _: GaugesStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    /// The member covers the list, so a click never reaches the list's root.
    fn sense(&self) -> Sense {
        Sense::FOCUS
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> Self::Output {
        cx.collection_response()
    }
}

impl Collection for Gauges {
    const MEMBERS: bool = true;
    type Key = usize;
    type ItemLayout = SpanLayout;
    type Selection = Selection<usize>;
    type Item<'r> = Gauge;
    type ItemEvent = Dismissed;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    fn item_layout(&self, source: &dyn ItemSource<usize>, width: f32, _: &StyleCx<'_>) -> SpanLayout {
        SpanLayout::new(source, width, ROW_H)
    }
}

/// A collection of one [`Gauge`].
fn gauges(ui: &mut Ui, serves: bool) -> StoryOutput {
    Gauges { common: Common::new(), props: ContainerProps::new(), items: CollectionProps::new() }
        .label("Gauges")
        .show_items(ui, &Count(1), &mut |_, _| Gauge { common: Common::new(), serves }.label("Gauge"))
        .response
        .into()
}

#[trial]
fn the_suite_counts_a_value_request_that_a_member_takes() {
    const PACKAGE: &str = "craft-ui-gauge-probes";
    let failures = |show: fn(&mut Ui, &mut StoryData) -> StoryOutput| {
        let mut registry = Registry::of(&[]);
        registry.add_story(StoryRegistration::new(
            PACKAGE,
            "craft_ui_gauge_probes",
            std::any::type_name::<Gauges>,
            <Gauges as Registered>::registration,
            Story::new("gauges", show),
        ));
        let trials: Vec<_> =
            craft_ui::testing::suite::trials(PACKAGE, &registry).into_iter().filter(|trial| trial.name().ends_with("::activation")).collect();
        assert_eq!(trials.len(), 1, "the suite runs the activation cases on the collection");
        let arguments = libtest_mimic::Arguments { test_threads: Some(1), quiet: true, ..libtest_mimic::Arguments::default() };
        libtest_mimic::run(&arguments, trials).num_failed
    };
    assert_eq!(failures(|ui, _| gauges(ui, true)), 0, "a member that takes SetValue passes");
    assert_eq!(failures(|ui, _| gauges(ui, false)), 1, "a member that ignores SetValue fails");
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
                .show_items(ui, &Count(1), &mut |_, _| {
                    Leaf { common: Common::new(), axis: Axis::Y, inert, nested: None, numeric: false, paint: None }.label("Member")
                })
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
                Leaf { common: Common::new(), axis: Axis::Y, inert: false, nested: None, numeric: false, paint: None }.label("Member")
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

#[trial]
fn member_measurements_keep_nested_inert_faces_and_children_empty() {
    let mut frames = Frames::new();
    let nested = Rc::new(Cell::new(None));
    frames.idle(3, |ui| {
        Members { common: Common::new(), props: ContainerProps::new(), items: CollectionProps::new() }.id_salt("nested member").show_items(
            ui,
            &Count(1),
            &mut |_, _| Leaf { common: Common::new(), axis: Axis::Y, inert: true, nested: Some(nested.clone()), numeric: false, paint: None },
        );
    });
    assert_eq!(nested.get(), Some([Vec2::ZERO, Vec2::ZERO, Vec2::ZERO]));
}

#[derive(Component)]
#[component(collection)]
struct Items<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    items: CollectionProps,
    selection: Bind<'a, Selection<usize>>,
}

impl Component for Items<'_> {
    const ROLE: Role = Role::LIST;
    type Style = PlainStyle;
    type Output = CollectionResponse<usize, Dismissed>;

    fn style(_: &StyleCx<'_>, _: ItemsStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> Self::Output {
        cx.collection_response()
    }
}

impl Collection for Items<'_> {
    const MEMBERS: bool = false;
    type Key = usize;
    type ItemLayout = SpanLayout;
    type Selection = Selection<usize>;
    type Item<'r> = Leaf;
    type ItemEvent = Dismissed;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    fn selection(&mut self) -> Option<BindMut<'_, Selection<usize>>> {
        Some(self.selection.reborrow())
    }

    fn item_layout(&self, source: &dyn ItemSource<usize>, width: f32, _: &StyleCx<'_>) -> SpanLayout {
        SpanLayout::new(source, width, ROW_H)
    }
}

#[derive(Component)]
struct Mark {
    #[common]
    common: Common,
    inert: bool,
    item: bool,
}

impl Component for Mark {
    const ROLE: Role = Role::LIST_ITEM;
    const LABELLED_AFTER: bool = true;
    type Style = PlainStyle;
    type Output = RowOut;

    fn style(_: &StyleCx<'_>, _: MarkStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn inert(&self) -> bool {
        assert!(!self.item, "collection items must not call inert");
        self.inert
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::splat(ROW_H)
    }

    fn finish(self, cx: Cx<'_, Self>) -> RowOut {
        RowOut { response: cx.response.clone(), event: None }
    }
}

#[trial]
fn an_inert_labelled_leaf_takes_no_space_and_shows_no_label_unless_it_is_the_item() {
    let plain = |inert: bool| {
        let mut frames = Frames::new();
        let mut advance = Vec2::ZERO;
        frames.idle(3, |ui| {
            let start = ui.cursor().min;
            Mark { common: Common::new(), inert, item: false }.label("Mark label").id_salt("mark").show(ui);
            advance = ui.cursor().min - start;
        });
        let tree = frames.tree();
        (advance, tree.update().nodes.iter().any(|(_, node)| node.label() == Some("Mark label")))
    };
    let (advance, labelled) = plain(false);
    assert!(advance.y > 0.0 && labelled, "a live labelled leaf takes room and shows its label");
    assert_eq!(plain(true), (Vec2::ZERO, false), "an inert labelled leaf takes no room and shows no label");

    let mut frames = Frames::new();
    let mut advance = Vec2::ZERO;
    frames.idle(3, |ui| {
        let start = ui.cursor().min;
        let item = Mark { common: Common::new(), inert: true, item: true }.label("Item label");
        craft_ui::contract::show_item_in_flow(ui, item, craft_ui::runtime::access::SetPosition::new(0).of(1));
        advance = ui.cursor().min - start;
    });
    assert!(advance.y >= ROW_H, "the inert item takes its room");
    let tree = frames.tree();
    assert!(tree.update().nodes.iter().any(|(_, node)| node.label() == Some("Item label")), "the inert item keeps its label");
}

#[trial]
fn inert_collection_items_still_measure_report_and_take_row_presses() {
    let mut frames = Frames::new();
    let selection = RefCell::new(Selection::default());
    let rect = Cell::new(Rect::NOTHING);
    let mut scene = |ui: &mut Ui| {
        let mut selected = selection.borrow_mut();
        let out = Items {
            common: Common::new(),
            props: ContainerProps::new(),
            items: CollectionProps::new().select(SelectMode::Single),
            selection: Bind::bound(&mut *selected),
        }
        .id_salt("inert item")
        .show_items(ui, &Count(1), &mut |_, _| {
            Leaf { common: Common::new(), axis: Axis::Y, inert: true, nested: None, numeric: false, paint: None }.label("Visible item")
        });
        rect.set(out.response.rect);
    };
    frames.idle(3, &mut scene);
    assert!(rect.get().width() >= MEMBER_W);
    pointer::click(&mut frames, rect.get().min + Vec2::new(5.0, ROW_H / 2.0), &mut scene);
    assert_eq!(selection.borrow().items, vec![0]);
    let tree = frames.tree();
    assert!(tree.update().nodes.iter().any(|(_, node)| node.label() == Some("Visible item")));
}

#[trial]
fn numeric_members_preserve_read_only_without_overriding_collection_selection() {
    for read_only in [false, true] {
        let mut frames = Frames::new();
        let mut owner = Id::NULL;
        frames.frame(vec![], |ui| {
            owner = Members { common: Common::new(), props: ContainerProps::new(), items: CollectionProps::new() }
                .id_salt("numeric member")
                .show_items(ui, &Count(1), &mut |_, _| {
                    Leaf { common: Common::new(), axis: Axis::X, inert: false, nested: None, numeric: true, paint: None }
                        .read_only(read_only)
                        .selected(true)
                })
                .response
                .id;
        });
        let node_id = craft_ui::contract::item_node(owner, &0_usize).accesskit_id();
        let tree = frames.tree();
        let node = &tree.update().nodes.iter().find(|(id, _)| *id == node_id).expect("the numeric member reports its node").1;
        assert_eq!(node.numeric_value(), Some(0.5));
        assert_eq!(node.is_read_only(), read_only);
        assert_eq!(node.supports_action(egui::accesskit::Action::SetValue), !read_only);
        assert_ne!(node.is_selected(), Some(true));
    }
}

#[trial]
fn member_selection_does_not_replay_after_immediate_feedback() {
    use craft_behavior::MotionMode::{Full, Off, Reduced};
    use craft_ui::runtime::env::{
        ListItemMotion::{Control, Immediate},
        RootEnv,
    };
    use craft_ui::runtime::motion::{ControlMotion, Transition};

    const CURVE: Transition = Transition::new(200, [20, 0, 80, 100]);
    static PROFILE: ControlMotion = ControlMotion::new(CURVE, CURVE);
    let profile = Some(&PROFILE);
    for (mode, timing, enabled, active) in [
        (Full, Immediate, true, profile),
        (Reduced, Control, true, profile),
        (Off, Control, true, profile),
        (Full, Control, false, profile),
        (Full, Control, true, None),
    ] {
        let mut frames = Frames::new();
        frames.still_clock();
        let paint = Rc::new(Cell::new((f32::NAN, false)));
        let mut sample =
            |mode, timing, enabled, selected, active| {
                let mut root = RootEnv::default().motion(mode);
                root.control_motion = active;
                root.values.set(timing);
                frames.root(root);
                paint.set((f32::NAN, false));
                frames.idle(1, |ui| {
                    Members { common: Common::new(), props: ContainerProps::new(), items: CollectionProps::new() }
                        .id_salt("animated member")
                        .show_items(ui, &Count(1), &mut |_, _| {
                            Leaf { common: Common::new(), axis: Axis::X, inert: false, nested: None, numeric: false, paint: Some(paint.clone()) }
                                .enabled(enabled)
                                .selected(selected)
                        });
                });
                paint.get().0
            };
        let rest = sample(Full, Control, true, false, profile);
        assert_eq!(sample(Full, Control, true, true, profile), rest);
        let selected = sample(mode, timing, enabled, true, active);
        assert!(selected > rest);
        assert_eq!(sample(Full, Control, true, true, profile), selected, "{mode:?} {timing:?} enabled={enabled}");
    }
}

#[trial]
fn profile_member_lead_highlight_requires_keyboard_focus() {
    use craft_ui::runtime::env::{ListItemMotion, RootEnv};
    use craft_ui::runtime::motion::{ControlMotion, Transition};
    const CURVE: Transition = Transition::new(200, [20, 0, 80, 100]);
    static PROFILE: ControlMotion = ControlMotion::new(CURVE, CURVE);
    let mut root = RootEnv::default().motion(craft_behavior::MotionMode::Full);
    root.control_motion = Some(&PROFILE);
    root.values.set(ListItemMotion::Control);
    let mut frames = Frames::new();
    frames.root(root);
    let paint = Rc::new(Cell::new((f32::NAN, false)));
    let rect = Cell::new(Rect::NOTHING);
    let mut scene = |ui: &mut Ui| {
        let out = Members { common: Common::new(), props: ContainerProps::new(), items: CollectionProps::new().select(SelectMode::Single) }
            .label("Members")
            .show_items(ui, &Count(2), &mut |_, _| Leaf {
                common: Common::new(),
                axis: Axis::Y,
                inert: false,
                nested: None,
                numeric: false,
                paint: Some(paint.clone()),
            });
        rect.set(out.response.rect);
    };
    frames.idle(3, &mut scene);
    pointer::click(&mut frames, rect.get().min + Vec2::new(5.0, ROW_H * 1.5), &mut scene);
    assert!(!paint.get().1, "the clicked lead leaves the selection transition visible");
    frames.frame(vec![craft_ui::testing::input::key_press(egui::Key::End, egui::Modifiers::NONE)], &mut scene);
    frames.idle(1, &mut scene);
    assert!(paint.get().1, "keyboard navigation highlights the lead");
}
