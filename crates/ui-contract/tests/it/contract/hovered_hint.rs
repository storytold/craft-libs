//! The hovered hint: the text the tooltip mechanism resolves for what the pointer rests on, read by a hint well whether
//! or not tooltips show; and the hinted flag each access node carries apart from its merged description.

use crate::collection::kit::{Count, Dismissed, ROW_H, RowOut};
use craft_behavior::{PartKey, Sense, SpanLayout};
use craft_ui::contract::tooltip::{DELAY, hovered_hint};
use craft_ui::contract::{
    Collection, CollectionProps, CollectionResponse, Common, Component, ContainerProps, Cx, MeasureCx, MemoView, PaintUi, PartsCx, Props as _, Role,
    Show as _, ShowCollection as _, ShowContainer as _, SideLabel, TooltipSpec, item_node,
};
use craft_ui::runtime::commands::{CommandRef, CommandState, ResolvedCommand};
use craft_ui::runtime::env::RootEnv;
use craft_ui::runtime::windows::WindowHost;
use craft_ui::style::StyleCx;
use craft_ui::testing::access::NodeKey;
use craft_ui::testing::{Fixture, MemoRun, last_frame_memo_runs, pointer, trial};
use craft_ui_test_kit::contract::{Panel, PlainStyle};
use egui::{Id, Pos2, Rect, Vec2, ViewportId, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// The part of a spot that carries its own tooltip: the spot's left half.
const TIPPED: PartKey = PartKey::new("tipped");
const SPOT: Vec2 = vec2(160.0, 28.0);
const PART_TIP: &str = "Part tip";
const OWN_TIP: &str = "Own tip";
const MEMBER_TIP: &str = "Member tip";
const COMMAND_HINT: &str = "Explains the spot";

/// The command the hinted spot is bound to; no binding, so its tooltip carries no chord.
fn explained() -> CommandRef {
    CommandRef::new("hoveredHintTrial.explain")
}

/// A plain face of `SPOT`'s size, with a tooltip part on its left half when `tipped_part` holds.
#[derive(Component)]
struct Spot {
    #[common]
    common: Common,
    tipped_part: bool,
}

impl Spot {
    fn new(tipped_part: bool) -> Self {
        Spot { common: Common::new(), tipped_part }
    }
}

impl Component for Spot {
    const ROLE: Role = Role::BUTTON;
    type Style = PlainStyle;
    type Output = egui::Response;

    fn style(_: &StyleCx<'_>, _: SpotStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        SPOT
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS | Sense::DRAG
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        if self.tipped_part {
            let half = Rect::from_min_max(rect.min, Pos2::new(rect.center().x, rect.max.y));
            let _ = cx.part(TIPPED, half).tooltip(TooltipSpec::new(PART_TIP));
        }
    }

    fn access(&self, access: &mut craft_ui::contract::Access, _: &Cx<'_, Self>) {
        if self.tipped_part {
            access.node(TIPPED, Role::BUTTON).name = craft_ui::contract::Name::Text("Tipped".to_owned());
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

/// The caption of the [`Explained`] control.
const CAPTION: &str = "Amount";
/// Why the [`Explained`] control is disabled.
const REASON: &str = "Pick a layer first";

/// A control bound to the command `explained`, with a tooltip that says why it is disabled.
#[derive(Component)]
struct Explained {
    #[common]
    common: Common,
    /// It has an action of its own, so it stays enabled while its command is not.
    own_action: bool,
}

impl Explained {
    fn new(own_action: bool) -> Self {
        Explained { common: Common::new(), own_action }.command(explained()).tooltip(TooltipSpec::new(OWN_TIP).disabled_text(REASON))
    }
}

impl Component for Explained {
    const ROLE: Role = Role::BUTTON;
    type Style = PlainStyle;
    type Output = egui::Response;

    fn command_enabled(&self, command: &ResolvedCommand) -> bool {
        command.enabled || self.own_action
    }

    fn style(_: &StyleCx<'_>, _: ExplainedStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        SPOT
    }

    fn finish(self, cx: Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

/// A composite that shows the [`Explained`] control with its caption (`PaintUi::labelled`).
#[derive(Component)]
struct Captioned {
    #[common]
    common: Common,
    own_action: bool,
}

impl Component for Captioned {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = egui::Response;

    fn style(_: &StyleCx<'_>, _: CaptionedStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::HOVER
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        vec2(SPOT.x * 2.0, SPOT.y)
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        ui.labelled("explained", cx.rect, CAPTION.into(), SideLabel::new(), Explained::new(self.own_action));
    }

    fn finish(self, cx: Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

/// A member of [`Members`] with its own tooltip.
#[derive(Component)]
struct Member {
    #[common]
    common: Common,
}

impl Component for Member {
    const ROLE: Role = Role::LIST_ITEM;
    type Style = PlainStyle;
    type Output = RowOut;

    fn style(_: &StyleCx<'_>, _: MemberStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        vec2(SPOT.x, ROW_H)
    }

    fn finish(self, cx: Cx<'_, Self>) -> RowOut {
        RowOut { response: cx.response.clone(), event: None }
    }
}

/// A members collection whose members show their own tooltips through the collection's tooltip step.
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
    type Selection = craft_behavior::Selection<usize>;
    type Item<'r> = Member;
    type ItemEvent = Dismissed;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    fn item_layout(&self, source: &dyn craft_behavior::ItemSource<usize>, width: f32, _: &StyleCx<'_>) -> SpanLayout {
        SpanLayout::new(source, width, ROW_H)
    }
}

/// The ids the scene's components got in the latest pass.
#[derive(Clone, Copy)]
struct Shown {
    /// A spot with a tooltip part and a bound command with a hint, and no tooltip of its own.
    parted: Id,
    /// A spot with a tooltip of its own.
    tipped: Id,
    /// A spot with no tooltip, part tip or command.
    plain: Id,
    /// The members collection.
    members: Id,
}

/// What the scene read of the hovered hint in the latest pass: before any component showed, and after all did.
#[derive(Default)]
struct Read {
    before: Option<Arc<str>>,
    after: Option<Arc<str>>,
}

type Scene = (Fixture, Rc<Cell<Option<Shown>>>, Rc<RefCell<Read>>);

/// The settled scene, with `root` as its root environment. The scene reads the hovered hint before its components
/// show, as a hint well shown above them does, and again after them.
fn scene(root: RootEnv) -> Scene {
    let shown = Rc::new(Cell::new(None));
    let read = Rc::new(RefCell::new(Read::default()));
    let (out, seen) = (Rc::clone(&shown), Rc::clone(&read));
    let mut fixture = Fixture::new(move |ui| {
        let before = hovered_hint(ui.ctx());
        let parted = Spot::new(true).label("Parted").command(explained()).show(ui).id;
        let tipped = Spot::new(false).label("Tipped").tooltip(TooltipSpec::new(OWN_TIP)).show(ui).id;
        let plain = Spot::new(false).label("Plain").show(ui).id;
        let members = Members { common: Common::new(), props: ContainerProps::new(), items: CollectionProps::new() }
            .label("Members")
            .id_salt("hinted members")
            .show_items(ui, &Count(1), &mut |_, _| Member { common: Common::new() }.label("Member").tooltip(TooltipSpec::new(MEMBER_TIP)))
            .response
            .id;
        let after = hovered_hint(ui.ctx());
        out.set(Some(Shown { parted, tipped, plain, members }));
        *seen.borrow_mut() = Read { before, after };
    });
    fixture.room(vec2(400.0, 400.0));
    fixture.root(root);
    fixture.command_state(explained(), CommandState::new().hint(COMMAND_HINT));
    fixture.settle();
    (fixture, shown, read)
}

/// Rests the pointer at `at` (`None`: off the window) for a frame and one idle frame, then gives the hovered hint the
/// last pass read after its components, having checked that the read before them agrees.
fn hint_at(fixture: &mut Fixture, read: &RefCell<Read>, at: Option<Pos2>, what: &str) -> Option<Arc<str>> {
    let event = at.map_or_else(pointer::gone, pointer::moved);
    fixture.frame(vec![event]);
    fixture.frame(Vec::new());
    let read = read.borrow();
    assert_eq!(read.before, read.after, "{what}: a reader shown before the hovered component reads this frame's hint on the rerun");
    read.after.clone()
}

/// Whether the node of `id` reports hinted in `fixture`'s tree and in the window host's.
fn hinted(fixture: &Fixture, id: Id) -> (bool, bool) {
    let key = NodeKey::of(id);
    let host = WindowHost::of(fixture.ctx()).access_tree(ViewportId::ROOT).expect("the host keeps the settled tree");
    (fixture.tree().hinted(key), host.hinted(key))
}

/// The hovered hint is the tooltip text of what the pointer rests on: a part's tip, else a member's, else the
/// component's own tip or its command's hint; nothing off hover or over a component with none. It is the same with
/// tooltips turned off, as a hint well reads it whether or not popups show.
#[trial]
fn the_hovered_hint_is_the_tooltip_text_with_popups_off() {
    for tooltips in [true, false] {
        let (mut fixture, shown, read) = scene(RootEnv::new().tooltips(tooltips));
        let ids = shown.get().expect("the scene ran");
        let rect = |id: Id| fixture.node_of(id).expect("the spot reports its node").rect;
        let part = fixture.part_rect(ids.parted, TIPPED).expect("the tipped part is sensed").center();
        let parted = rect(ids.parted);
        // The right half of the parted spot is its root alone: no part there.
        let root_only = Pos2::new(parted.right() - SPOT.x / 8.0, parted.center().y);
        let tipped = rect(ids.tipped).center();
        let plain = rect(ids.plain).center();
        let member = fixture.target(NodeKey::of(item_node(ids.members, &0_usize))).expect("the member reports its node").center();
        let off = format!("tooltips {}", if tooltips { "on" } else { "off" });

        assert_eq!(hint_at(&mut fixture, &read, Some(part), &off).as_deref(), Some(PART_TIP), "{off}: over the tipped part, its tip");
        let command = hint_at(&mut fixture, &read, Some(root_only), &off);
        assert!(command.as_deref().is_some_and(|text| text.ends_with(COMMAND_HINT)), "{off}: beside the part, the spot's command hint: {command:?}");
        assert_ne!(command.as_deref(), Some(PART_TIP), "{off}: the part's tip stays on the part");
        assert_eq!(hint_at(&mut fixture, &read, Some(tipped), &off).as_deref(), Some(OWN_TIP), "{off}: over a spot with a tip, its tip");
        assert_eq!(hint_at(&mut fixture, &read, Some(member), &off).as_deref(), Some(MEMBER_TIP), "{off}: over a member, the member's tip");
        assert_eq!(hint_at(&mut fixture, &read, Some(plain), &off), None, "{off}: over a spot with no tip, no hint");
        assert_eq!(hint_at(&mut fixture, &read, Some(member), &off).as_deref(), Some(MEMBER_TIP), "{off}: back over the member");
        assert_eq!(hint_at(&mut fixture, &read, None, &off), None, "{off}: with the pointer gone, no hint is left from the last frame");
    }
}

/// A pointer moving on one hinted component reruns no pass once its hint is up: a reader shown before the component
/// reads the hint it wrote, so a hint well above the hovered control does not run every frame twice (K03).
#[trial]
fn a_pointer_moving_on_one_hinted_component_runs_one_pass_per_frame() {
    let (mut fixture, shown, read) = scene(RootEnv::new());
    let ids = shown.get().expect("the scene ran");
    let spot = fixture.node_of(ids.tipped).expect("the spot reports its node").rect;
    fixture.frame(vec![pointer::moved(spot.center())]);
    let arriving = fixture.passes();
    assert_eq!(read.borrow().after.as_deref(), Some(OWN_TIP), "the spot's tip is the hint");
    for step in 1..=4 {
        fixture.frame(vec![pointer::moved(spot.center() + vec2(step as f32 * 4.0, 0.0))]);
        assert!(fixture.passes() < arriving, "move {step} on the spot runs fewer passes than the arrival ({arriving})");
        let read = read.borrow();
        assert_eq!(read.before.as_deref(), Some(OWN_TIP), "move {step}: the reader before the spot reads its hint");
    }
}

/// A stationary hover can replay its view. Its hint still reaches a reader above the view,
/// until the pointer moves to another part or leaves the control.
#[trial]
fn a_replayed_view_keeps_the_hovered_hint_until_the_pointer_leaves() {
    let read = Rc::new(RefCell::new(Read::default()));
    let rect = Rc::new(Cell::new(None));
    let (seen, shown) = (Rc::clone(&read), Rc::clone(&rect));
    let mut fixture = Fixture::new(move |ui| {
        let before = hovered_hint(ui.ctx());
        let spot = MemoView::new("hinted", (), |_, ui| Spot::new(true).label("Spot").tooltip(TooltipSpec::new(OWN_TIP)).show(ui).rect).show(ui);
        shown.set(spot);
        *seen.borrow_mut() = Read { before, after: hovered_hint(ui.ctx()) };
    });
    fixture.room(vec2(400.0, 200.0));
    fixture.root(RootEnv::new().tooltips(false));
    fixture.settle();
    let spot = rect.get().expect("the spot is visible");
    for (offset, tip) in [(-0.25, PART_TIP), (0.25, OWN_TIP)] {
        let at = spot.center() + vec2(spot.width() * offset, 0.0);
        assert_eq!(hint_at(&mut fixture, &read, Some(at), tip).as_deref(), Some(tip));
        // Hover paints can keep the view active for its first few frames.
        // The hint must survive both those frames and the subsequent replay.
        let mut replayed = false;
        for _ in 0..30 {
            fixture.frame(Vec::new());
            let read = read.borrow();
            assert_eq!(read.before.as_deref(), Some(tip));
            assert_eq!(read.after, read.before);
            if last_frame_memo_runs(fixture.ctx()).iter().any(|(_, _, run)| *run == MemoRun::Replayed) {
                replayed = true;
                break;
            }
        }
        assert!(replayed, "the resting pointer must exercise a cached view");
    }
    assert_eq!(hint_at(&mut fixture, &read, None, "off the spot"), None);
}

/// A drag keeps the source's hint when the pointer leaves its bounds. An earlier reader must see the same hint
/// without an extra pass on every held frame, and the source must give it up on release.
#[trial]
fn a_drag_outside_its_source_keeps_the_hint_without_rerunning_every_frame() {
    let (mut fixture, shown, read) = scene(RootEnv::new());
    let ids = shown.get().expect("the scene ran");
    let source = fixture.node_of(ids.tipped).expect("the hinted spot").rect.center();
    let outside = fixture.node_of(ids.plain).expect("the plain spot").rect.center();
    fixture.frame(vec![pointer::moved(source)]);
    fixture.frame(Vec::new());
    let idle = fixture.passes();
    fixture.frame(vec![pointer::press(source)]);
    fixture.frame(vec![pointer::moved(outside)]);
    for _ in 0..4 {
        fixture.frame(Vec::new());
        assert_eq!(fixture.passes(), idle, "a stationary drag takes no extra pass");
        let read = read.borrow();
        assert_eq!(read.before.as_deref(), Some(OWN_TIP));
        assert_eq!(read.before, read.after);
    }
    fixture.frame(vec![pointer::release(outside)]);
    fixture.frame(Vec::new());
    assert_eq!(read.borrow().before, None, "the source no longer holds the hint");
}

/// A hint its component stops having while the pointer stays on it is gone in that frame, for a reader shown before it.
#[trial]
fn a_hint_the_hovered_component_drops_is_gone_for_an_earlier_reader() {
    let (mut fixture, shown, read) = scene(RootEnv::new());
    let ids = shown.get().expect("the scene ran");
    let parted = fixture.node_of(ids.parted).expect("the spot reports its node").rect;
    let root_only = Pos2::new(parted.right() - SPOT.x / 8.0, parted.center().y);
    assert!(hint_at(&mut fixture, &read, Some(root_only), "with the hint").is_some(), "the command hint is up");
    fixture.command_state(explained(), CommandState::new());
    assert_eq!(hint_at(&mut fixture, &read, Some(root_only), "hint dropped"), None, "the dropped hint is gone");
}

/// The caption of a control that its command disables shows the control's reason, in a container's body and in a
/// composite. The caption of one that is enabled shows none, also where the control stays enabled for an action of its
/// own while its command is disabled.
#[trial]
fn the_caption_of_a_control_its_command_disables_shows_the_reason() {
    for in_body in [true, false] {
        for (command_enabled, own_action, reason) in [(false, false, Some(REASON)), (true, false, None), (false, true, None)] {
            let mut fixture = Fixture::new(move |ui| {
                if in_body {
                    Panel::new().label("Panel").show(ui, |ui, cx| {
                        cx.labelled(ui, "explained", CAPTION.into(), SideLabel::new(), Explained::new(own_action));
                    });
                } else {
                    Captioned { common: Common::new(), own_action }.label("Captioned").show(ui);
                }
            });
            fixture.room(vec2(400.0, 200.0));
            fixture.command_state(explained(), CommandState::new().enabled(command_enabled));
            fixture.settle();
            let caption = fixture.texts().iter().find(|run| run.text.starts_with(CAPTION)).expect("the caption").rect.center();
            fixture.frame(vec![pointer::moved(caption)]);
            fixture.advance(DELAY).settle();
            let case = format!("in a body: {in_body}, command enabled: {command_enabled}, own action: {own_action}");
            assert_eq!(hovered_hint(fixture.ctx()).as_deref(), reason, "{case}");
            let shown = fixture.texts().iter().filter(|run| run.text == REASON).count();
            assert_eq!(shown, usize::from(reason.is_some()), "{case}: how often the reason shows");
        }
    }
}

/// A node with a tooltip or a bound command's hint reports hinted and a plain node does not, in the tree the fixture
/// hands out and in the one the window host keeps; turning the tip off clears the flag with the next settled tree.
#[trial]
fn an_access_node_with_a_tooltip_or_command_hint_reports_hinted() {
    let (mut fixture, shown, _) = scene(RootEnv::new());
    let ids = shown.get().expect("the scene ran");
    assert_eq!(hinted(&fixture, ids.tipped), (true, true), "a node with its own tooltip: [fixture, host] hinted");
    assert_eq!(hinted(&fixture, ids.parted), (true, true), "a node whose command has a hint: [fixture, host] hinted");
    assert_eq!(hinted(&fixture, ids.plain), (false, false), "a plain node: [fixture, host] hinted");
    // A part's node is hinted by the part's own tooltip (L-196), so an agent sees every part of a composite explained.
    let part = craft_ui::runtime::access::sub_node_id(ids.parted, TIPPED.into());
    assert_eq!(hinted(&fixture, part), (true, true), "a part's node with the part's tooltip: [fixture, host] hinted");

    // The set rides with its update: a hint the command no longer has leaves no flag behind.
    fixture.command_state(explained(), CommandState::new());
    fixture.settle();
    let ids = shown.get().expect("the scene ran");
    assert_eq!(hinted(&fixture, ids.parted), (false, false), "the command's hint gone: [fixture, host] hinted");
    assert_eq!(hinted(&fixture, ids.tipped), (true, true), "the tooltip stays: [fixture, host] hinted");
}
