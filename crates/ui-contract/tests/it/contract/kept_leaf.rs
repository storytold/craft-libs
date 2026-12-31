//! A leaf whose axis keeps its left-to-right order (`Props::ltr_axis`) under a right-to-left interface: what it
//! measures, paints and shows keeps that order, and what is shown beside it or in a layer opened from it follows the
//! interface.

use crate::collection::kit::{Count, Dismissed, ROW_H};
use craft_behavior::overlay::{Align, Side};
use craft_behavior::{ItemSource, PartKey, Proposal, Selection, Sense, SpanLayout};
use craft_theme::Variant;
use craft_ui::contract::overlay::{Anchor, Place};
use craft_ui::contract::{
    BodyCx, Collection, CollectionProps, CollectionResponse, Common, Component, Container, ContainerProps, Cx, MeasureCx, Mount, Overlay, PaintUi,
    PartsCx, Props as _, Role, Show as _, ShowCollection as _, ShowContainer as _, SideLabel, item_node,
};
use craft_ui::layout::BodyLayout;
use craft_ui::primitives::{Glyph, IconSpec};
use craft_ui::runtime::env::{Direction, Env, Label};
use craft_ui::style::{StyleCx, UiTokens};
use craft_ui::testing::{Fixture, trial};
use craft_ui_test_kit::body::Slab;
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Color32, Id, Painter, Rect, Response, Ui, Vec2, vec2};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

const FACE: PartKey = PartKey::new("face");
/// The rect each child of a `Host` gets.
const CHILD: Vec2 = vec2(200.0, 30.0);
/// The width of a `Reader` measured left to right, and right to left.
const WIDTHS: (f32, f32) = (60.0, 40.0);

thread_local! {
    /// Whether the last `Arrow` was painted mirrored.
    static MIRRORED: Cell<bool> = const { Cell::new(false) };
}

/// A directional glyph that records how it is painted and draws nothing.
#[derive(craft_ui::contract::MemoProps)]
struct Arrow;

impl Glyph for Arrow {
    fn directional(&self) -> bool {
        true
    }

    fn paint(&self, _: &Painter, _: &UiTokens, _: Rect, _: Color32, mirrored: bool) {
        MIRRORED.set(mirrored);
    }
}

/// The directions one paint of a component saw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Painted {
    /// The direction of its flow.
    flow: Direction,
    /// What a style resolved by its paint reads.
    style: Direction,
    /// How a directional icon is drawn.
    icon: Direction,
}

impl Painted {
    fn all(direction: Direction) -> Self {
        Painted { flow: direction, style: direction, icon: direction }
    }

    fn read<C: Component>(ui: &mut PaintUi<'_>, cx: &Cx<'_, C>) -> Self {
        let style = ui.with_style(Variant::SECONDARY, |scx| scx.direction);
        ui.draw().icon(cx.rect, &IconSpec::glyph(&Arrow));
        Painted { flow: towards(cx.flow.is_rtl()), style, icon: towards(MIRRORED.get()) }
    }
}

/// What each component of a scene saw in the latest pass, by its name.
#[derive(Default)]
struct Log {
    /// The direction its measure read.
    measured: BTreeMap<&'static str, Direction>,
    /// The flow its parts were declared in.
    parts: BTreeMap<&'static str, Direction>,
    painted: BTreeMap<&'static str, Painted>,
    painted_over: BTreeMap<&'static str, Painted>,
    /// The directions the containers settled their props under, measured and shown.
    adapted: Vec<Direction>,
    rects: BTreeMap<&'static str, Rect>,
}

type Reads = Rc<RefCell<Log>>;

fn towards(rtl: bool) -> Direction {
    if rtl { Direction::Rtl } else { Direction::Ltr }
}

/// A leaf that records the direction it is measured and painted in, as wide as `WIDTHS` says for that direction.
#[derive(craft_ui::contract::Component)]
struct Reader {
    #[common]
    common: Common,
    name: &'static str,
    /// The name of a reader this one measures.
    inner: Option<&'static str>,
    reads: Reads,
}

impl Reader {
    fn new(name: &'static str, reads: &Reads) -> Self {
        Reader { common: Common::new(), name, inner: None, reads: reads.clone() }.label(name)
    }

    fn measuring(mut self, inner: &'static str) -> Self {
        self.inner = Some(inner);
        self
    }
}

impl Component for Reader {
    const ROLE: Role = Role::LIST_ITEM;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: ReaderStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let direction = cx.env.direction();
        self.reads.borrow_mut().measured.insert(self.name, direction);
        if let Some(inner) = self.inner {
            cx.child(inner, &mut Reader::new(inner, &self.reads), Proposal::Ideal);
        }
        vec2(if direction.is_rtl() { WIDTHS.1 } else { WIDTHS.0 }, ROW_H)
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        self.reads.borrow_mut().parts.insert(self.name, towards(cx.flow.is_rtl()));
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let painted = Painted::read(ui, cx);
        let mut log = self.reads.borrow_mut();
        log.painted.insert(self.name, painted);
        log.rects.insert(self.name, cx.rect);
    }

    fn paint_over(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let painted = Painted::read(ui, cx);
        self.reads.borrow_mut().painted_over.insert(self.name, painted);
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// A row that records the direction of the env it settles its props under.
#[derive(craft_ui::contract::Component)]
#[component(container)]
struct Row {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    reads: Reads,
}

impl Component for Row {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: RowStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for Row {
    fn adapt(&mut self, env: &Env) {
        self.reads.borrow_mut().adapted.push(env.view().direction());
    }
}

/// A leaf that shows a `Reader` through each way `PaintUi` has: a child, a labeled child, a container's content, a
/// layer opened from that container, a face, and a child of `paint_over`.
#[derive(craft_ui::contract::Component)]
struct Host {
    #[common]
    common: Common,
    reads: Reads,
}

impl Host {
    /// The rect of the `at`th child.
    fn slot(rect: Rect, at: usize) -> Rect {
        Rect::from_min_size(rect.min + vec2(0.0, CHILD.y * at as f32), CHILD)
    }

    /// The container whose row holds a reader and opens a layer with another.
    fn row(&self) -> Row {
        Row { common: Common::new(), props: ContainerProps::new().layout(BodyLayout::row()), reads: self.reads.clone() }
    }

    fn in_row(ui: &mut Ui, reads: &Reads) {
        Reader::new("in row", reads).show(ui);
        let anchor = Rect::from_min_size(ui.max_rect().min, vec2(20.0, 20.0));
        let overlay = Overlay::popover().place(Place::anchored(Anchor::Rect(anchor), Side::Below, Align::Start));
        Slab::new(ContainerProps::new().mount(Mount::Layer(overlay))).id_salt("layer").show(ui, |ui, _| {
            Reader::new("in layer", reads).show(ui);
        });
    }
}

impl Component for Host {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: HostStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let reads = &self.reads;
        cx.child("child", &mut Reader::new("measured child", reads).measuring("measured by the child"), Proposal::Ideal);
        cx.labelled("labelled", &SideLabel::new(), &mut Reader::new("measured labelled", reads), Proposal::Ideal);
        cx.face(Reader::new("measured face", reads));
        let mut body = |ui: &mut Ui, _: &mut BodyCx<'_>| {
            Reader::new("measured in row", reads).show(ui);
        };
        cx.container("measured row", &mut self.row(), &mut body, Proposal::Ideal);
        vec2(CHILD.x, CHILD.y * 5.0)
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        cx.part(FACE, Self::slot(rect, 3));
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let painted = Painted::read(ui, cx);
        self.reads.borrow_mut().painted.insert("host", painted);
        ui.child("child", Self::slot(cx.rect, 0), Reader::new("child", &self.reads));
        ui.labelled("labelled", Self::slot(cx.rect, 1), Label::from("Name"), SideLabel::new(), Reader::new("labelled", &self.reads));
        ui.container("row", Self::slot(cx.rect, 2), self.row(), |ui, _| Self::in_row(ui, &self.reads));
        ui.face(FACE, Reader::new("face", &self.reads));
    }

    fn paint_over(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        ui.child("over", Self::slot(cx.rect, 4), Reader::new("over", &self.reads));
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// What a `Host` and a reader shown after it saw, settled in `direction`.
fn hosted(direction: Direction, kept: bool) -> Reads {
    let reads = Reads::default();
    let seen = reads.clone();
    let mut fixture = Fixture::new(move |ui| {
        let host = Host { common: Common::new(), reads: seen.clone() }.id_salt("host");
        let host = if kept { host.ltr_axis() } else { host };
        host.show(ui);
        Reader::new("after", &seen).show(ui);
    });
    fixture.room(vec2(400.0, 400.0)).direction(direction).settle();
    reads
}

/// The interface's direction and whether the leaf keeps its axis, with the direction the leaf's content has.
const CASES: [(Direction, bool, Direction); 4] = [
    (Direction::Ltr, false, Direction::Ltr),
    (Direction::Ltr, true, Direction::Ltr),
    (Direction::Rtl, false, Direction::Rtl),
    (Direction::Rtl, true, Direction::Ltr),
];

/// All a leaf measures and shows keeps the order of its axis, by whichever call it shows it. A layer opened from inside
/// and the component after the leaf flow as the interface does.
#[trial]
fn what_a_kept_leaf_shows_keeps_its_order() {
    for (direction, kept, inside) in CASES {
        let reads = hosted(direction, kept);
        let log = reads.borrow();
        let case = format!("{direction:?}, kept {kept}");
        for name in ["host", "child", "labelled", "in row", "face", "over"] {
            assert_eq!(log.painted.get(name), Some(&Painted::all(inside)), "{case}: {name} is painted in the axis order");
        }
        for name in ["measured child", "measured by the child", "measured labelled", "measured face", "measured in row"] {
            assert_eq!(log.measured.get(name), Some(&inside), "{case}: {name} reads the axis order");
        }
        assert!(!log.adapted.is_empty() && log.adapted.iter().all(|seen| *seen == inside), "{case}: the row settles its props: {:?}", log.adapted);
        for name in ["in layer", "after"] {
            assert_eq!(log.painted.get(name), Some(&Painted::all(direction)), "{case}: {name} follows the interface");
        }
    }
}

/// The label of a labeled child sits at the start of the leaf's own order: at the left when the axis is kept.
#[trial]
fn a_kept_leaf_places_the_label_of_its_child_at_the_left() {
    for (direction, kept, inside) in CASES {
        let reads = hosted(direction, kept);
        let log = reads.borrow();
        let (row, control) = (log.rects["child"], log.rects["labelled"]);
        let (before, after) = (control.left() - row.left(), row.right() - control.right());
        assert_eq!(before > after, inside == Direction::Ltr, "{direction:?}, kept {kept}: the label is beside {control:?} in {row:?}");
    }
}

/// A leaf that sizes itself to a `Reader` it measures and keeps the size (`MeasureCx::kept`).
#[derive(craft_ui::contract::Component)]
struct Keeper {
    #[common]
    common: Common,
    reads: Reads,
}

impl Component for Keeper {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: KeeperStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        cx.kept("keeper", || cx.child("child", &mut Reader::new("kept size", &self.reads), Proposal::Ideal))
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// A size kept across passes is measured again when the component starts keeping its axis.
#[trial]
fn a_kept_size_follows_the_order_of_the_axis() {
    let (kept, width) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(0.0)));
    let (keeps, shown) = (kept.clone(), width.clone());
    let reads = Reads::default();
    let mut fixture = Fixture::new(move |ui| {
        let keeper = Keeper { common: Common::new(), reads: reads.clone() }.id_salt("keeper");
        let keeper = if keeps.get() { keeper.ltr_axis() } else { keeper };
        shown.set(keeper.show(ui).rect.width());
    });
    fixture.direction(Direction::Rtl).settle();
    let mirrored = width.get();
    kept.set(true);
    fixture.settle();
    assert_eq!(width.get() - mirrored, WIDTHS.0 - WIDTHS.1, "the size is the one measured left to right");
}

#[trial]
fn reusing_more_kept_sizes_needs_no_more_context_service_lookups() {
    use craft_ui::runtime::egui::memory::service_lookups;
    use craft_ui::testing::Frames;
    use craft_ui_test_kit::contract::Panel;

    let lookups = |count: usize| {
        let mut frames = Frames::new();
        let reads = Reads::default();
        let mut show = |ui: &mut Ui| {
            Panel::new().id_salt("keepers").show(ui, |ui, _| {
                for index in 0..count {
                    Keeper { common: Common::new(), reads: reads.clone() }.id_salt(index).show(ui);
                }
            });
        };
        frames.idle(3, &mut show);
        assert!(reads.borrow().measured.contains_key("kept size"));
        reads.borrow_mut().measured.clear();

        let before = service_lookups();
        frames.frame(Vec::new(), &mut show);
        let lookups = service_lookups() - before;
        assert!(reads.borrow().measured.is_empty(), "a warm size must reuse the child's measurement");

        // After a long absence the first measure must discard old sizes even when no other leaf has read the cache.
        frames.idle(70, |_| {});
        frames.frame(Vec::new(), show);
        assert!(reads.borrow().measured.contains_key("kept size"), "an unused size must expire");
        lookups
    };

    assert_eq!(lookups(2), lookups(12));
}

/// A leaf that shows a `Reader` as the look of its one part; the face keeps an axis of its own when `kept`.
#[derive(craft_ui::contract::Component)]
struct Faced {
    #[common]
    common: Common,
    kept: bool,
    reads: Reads,
}

impl Faced {
    fn face(&self) -> Reader {
        let face = Reader::new("face", &self.reads).measuring("measured by the face");
        if self.kept { face.ltr_axis() } else { face }
    }
}

impl Component for Faced {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: FacedStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        cx.face(self.face());
        CHILD
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        cx.part(FACE, rect);
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, _: &Cx<'_, Self>) {
        ui.face(FACE, self.face());
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// A face that declares `ltr_axis` keeps its order in a host that mirrors, and the node of its part says so.
#[trial]
fn a_kept_face_keeps_its_order_in_a_host_that_mirrors() {
    for (kept, expected) in [(false, Direction::Rtl), (true, Direction::Ltr)] {
        let reads = Reads::default();
        let id = Rc::new(Cell::new(Id::NULL));
        let (seen, shown) = (reads.clone(), id.clone());
        let mut fixture = Fixture::new(move |ui| {
            shown.set(Faced { common: Common::new(), kept, reads: seen.clone() }.label("Faced").show(ui).id);
        });
        fixture.direction(Direction::Rtl).settle();
        let log = reads.borrow();
        assert_eq!(log.painted.get("face"), Some(&Painted::all(expected)), "kept {kept}: the face's order");
        assert_eq!(log.measured.get("measured by the face"), Some(&expected), "kept {kept}: the order the face measures in");
        let part = fixture.part(id.get(), FACE).expect("the face's part has a node");
        assert_eq!(fixture.tree().in_ltr_axis(part.node), kept, "kept {kept}: the direction the part's node reports");
    }
}

/// A collection whose rows are members of its run.
#[derive(craft_ui::contract::Component)]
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
    type Item<'r> = Reader;
    type ItemEvent = Dismissed;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    fn item_layout(&self, source: &dyn ItemSource<usize>, width: f32, _: &StyleCx<'_>) -> SpanLayout {
        SpanLayout::new(source, width, ROW_H)
    }
}

/// Of two members of one collection, the one that declares `ltr_axis` keeps its order, and its node says so.
#[trial]
fn a_kept_member_keeps_its_order_beside_one_that_mirrors() {
    let reads = Reads::default();
    let id = Rc::new(Cell::new(Id::NULL));
    let (seen, shown) = (reads.clone(), id.clone());
    let mut fixture = Fixture::new(move |ui| {
        let list = Members { common: Common::new(), props: ContainerProps::new(), items: CollectionProps::new() }.label("Members").id_salt("members");
        let list = list.show_items(ui, &Count(2), &mut |at, _| match at {
            0 => Reader::new("kept", &seen).ltr_axis(),
            _ => Reader::new("mirrored", &seen),
        });
        shown.set(list.response.id);
    });
    fixture.direction(Direction::Rtl).settle();
    let log = reads.borrow();
    for (key, name, expected) in [(0_usize, "kept", Direction::Ltr), (1, "mirrored", Direction::Rtl)] {
        assert_eq!(log.parts.get(name), Some(&expected), "{name}: the flow of the member's parts");
        assert_eq!(log.painted.get(name), Some(&Painted::all(expected)), "{name}: the member's order");
        assert_eq!(log.painted_over.get(name), Some(&Painted::all(expected)), "{name}: the order of what is over it");
        let node = item_node(id.get(), &key).accesskit_id();
        let direction = fixture.tree().update().nodes.iter().find(|(id, _)| *id == node).map(|(_, node)| node.text_direction());
        let said = (expected == Direction::Ltr).then_some(egui::accesskit::TextDirection::LeftToRight);
        assert_eq!(direction, Some(said), "{name}: the direction the member's node reports");
    }
}
