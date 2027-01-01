//! Drag and drop (8.4): the session, drop targets, the operation, cancel and the ghost layer's preview.

use craft_behavior::{DropOperation, PartKey, PressCancel, PressPhase};
use craft_host::target::{Os, ShellInfo};
use craft_ui::contract::{
    Common, Component, Container, ContainerProps, Cx, DragPreview, DropMark, DropTarget, MeasureCx, MemoProps, MemoView, Mount, NameBeside, OsFiles,
    Overlay, PartsCx, Pointer as _, Props as _, Role, Show as _, ShowContainer as _, WindowDropTarget,
};
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::InstallSpec;
use craft_ui::runtime::drag;
use craft_ui::runtime::env::{Direction, Env, Label, RootEnv};
use craft_ui::style::{ComponentStyle, RuleWidth, StyleCx};
use craft_ui::testing::layout::in_region;
use craft_ui::testing::pointer::{gone, moved, press, release};
use craft_ui::testing::windows::FakeSystem;
use craft_ui::testing::{Frames, MemoRun, last_frame_memo_runs, trial};
use craft_ui_test_kit::windows::{FilesOver, Windows};
use craft_window::system::DesktopPointer;
use egui::{Pos2, Rect, Response, Shape, Ui, Vec2, ViewportBuilder, ViewportId, ViewportInfo};
use std::cell::{Cell, RefCell};
use std::sync::Arc;

const GRIP: PartKey = PartKey::new("grip");

const CHIP: Rect = Rect { min: Pos2::new(10.0, 10.0), max: Pos2::new(60.0, 40.0) };

const SLOT: Rect = Rect { min: Pos2::new(200.0, 10.0), max: Pos2::new(300.0, 60.0) };

const BADGE: &str = "3 files";

/// The name a named drag shows.
const NAME: &str = "Layers";

#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct PlainStyle {
    #[style(metrics)]
    metrics: craft_behavior::Metrics,
}

/// What the payload is: the number the source drags.
#[derive(Clone, Debug, PartialEq)]
struct Payload(u32);

/// What the components saw.
#[derive(Default)]
struct Seen {
    dropped: Vec<(u32, DropOperation)>,
    /// How each drag the chip started ended: the operation (`None` with no taker) and the release point.
    ended: Vec<(Option<DropOperation>, Pos2)>,
    /// What each drag the chip started reported as refused, when the refusal is a text.
    refused: Vec<Option<&'static str>>,
    /// Drops a window-wide target took.
    caught: usize,
    /// Why each press of the chip's grip that ended without a release ended.
    cancelled: Vec<PressCancel>,
}

/// Starts a drag from its grip and reads how the drop went.
#[derive(Component)]
struct Chip<'a> {
    #[common]
    common: Common,
    seen: &'a RefCell<Seen>,
    preview: DragPreview,
}

impl Component for Chip<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: ChipStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        CHIP.size()
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        cx.part(GRIP, rect).sense(craft_behavior::Sense::DRAG).pointer_only("the grip is dragged with the pointer");
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if matches!(cx.part(GRIP).press.phase, PressPhase::DragStart { .. }) {
            cx.start_drag(Payload(7), self.preview.clone());
        }
        if let PressPhase::Cancel { reason, .. } = cx.part(GRIP).press.phase {
            self.seen.borrow_mut().cancelled.push(reason);
        }
        if let Some(end) = cx.drag_ended::<Payload>() {
            let mut seen = self.seen.borrow_mut();
            seen.ended.push((end.op, end.at));
            seen.refused.push(end.refused_by::<&'static str>().copied());
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// Takes every drop and marks it with its mark.
struct Accepts(DropMark);

impl DropTarget<Payload> for Accepts {
    type Drop = (u32, DropOperation);

    fn accept(&self, payload: &Payload, _: Pos2, op: DropOperation) -> Option<Self::Drop> {
        Some((payload.0, op))
    }

    fn mark(&self, _: &Self::Drop) -> DropMark {
        self.0
    }
}

/// Takes drops of the payload, and marks them with `mark`.
#[derive(Component)]
struct Slot<'a> {
    #[common]
    common: Common,
    seen: &'a RefCell<Seen>,
    mark: DropMark,
}

impl Component for Slot<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: SlotStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        SLOT.size()
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if let Some(drop) = cx.drop_target(&Accepts(self.mark)) {
            self.seen.borrow_mut().dropped.push(drop);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

// The slot itself paints nothing. Look for a band across it, away from the pointer.
fn slot_outline(shapes: &[Shape]) -> bool {
    shapes.iter().any(|shape| {
        matches!(shape, Shape::Rect(r) if SLOT.contains(r.rect.center()) && r.rect.width() > SLOT.width() / 2.0 && !r.rect.contains(SLOT.center()))
    })
}

/// A source that draws its own target still needs to read the mark and deliver the drop.
#[trial]
fn a_custom_drop_mark_replaces_only_the_matching_payloads_outline() {
    for (custom, expect_outline) in [(drag::CustomDropMark::for_payload::<Payload>(), false), (drag::CustomDropMark::for_payload::<u32>(), true)] {
        let mut root = RootEnv::default();
        root.values.set(custom);
        let mut frames = Frames::new();
        frames.root(root);
        let seen = RefCell::new(Seen::default());
        let mark = DropMark::Into(SLOT);
        let mut show = |ui: &mut Ui| {
            Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
            Slot { common: Common::new(), seen: &seen, mark }.id_salt("slot").show_at(ui, SLOT);
        };
        drag_chip_to(&mut frames, SLOT.center(), &mut show);
        let shapes = frames.frame_shapes(&mut show);
        assert_eq!(drag::mark(&frames.ctx), Some(mark));
        assert_eq!(slot_outline(&shapes), expect_outline);
        frames.frame(vec![release(SLOT.center())], &mut show);
        frames.idle(2, &mut show);
        assert_eq!(seen.borrow().dropped, [(7, DropOperation::Move)]);
    }
}

#[trial]
fn custom_drop_outlines_keep_named_and_badge_previews() {
    for preview in [DragPreview::Named(Label::Static(NAME)), DragPreview::Badge(Label::Static(BADGE))] {
        let mut root = RootEnv::default();
        root.values.set(drag::CustomDropMark::for_payload::<Payload>());
        let mut frames = Frames::new();
        frames.root(root);
        let seen = RefCell::new(Seen::default());
        let mut show = |ui: &mut Ui| {
            Chip { common: Common::new(), seen: &seen, preview: preview.clone() }.id_salt("chip").show_at(ui, CHIP);
            Slot { common: Common::new(), seen: &seen, mark: DropMark::region(SLOT) }.id_salt("slot").show_at(ui, SLOT);
        };
        drag_chip_to(&mut frames, SLOT.center(), &mut show);
        let shapes = frames.frame_shapes(&mut show);
        assert!(!texts(&shapes).is_empty());
        assert!(shapes.iter().any(|shape| matches!(shape, Shape::Rect(r) if r.rect == SLOT && r.fill.a() > 0)), "the region keeps its fill");
        assert!(!slot_outline(&shapes), "the source replaces the outline");
        assert!(matches!(drag::mark(&frames.ctx), Some(DropMark::Region { .. })));
    }
}

/// A drag whose preview names its payload shows nothing away from every target, and its name once, inside the region a
/// target marks.
#[trial]
fn a_named_drag_shows_its_name_inside_a_region_mark_and_nothing_without_a_mark() {
    let seen = RefCell::new(Seen::default());
    let mut show = |ui: &mut Ui| {
        Chip { common: Common::new(), seen: &seen, preview: DragPreview::Named(Label::Static(NAME)) }.id_salt("chip").show_at(ui, CHIP);
        Slot { common: Common::new(), seen: &seen, mark: DropMark::region(SLOT) }.id_salt("slot").show_at(ui, SLOT);
    };
    let mut frames = Frames::new();
    let (from, open) = (CHIP.center(), Pos2::new(120.0, 200.0));
    frames.frame(vec![moved(from)], &mut show);
    frames.frame(vec![press(from)], &mut show);
    for step in 1..=4 {
        frames.frame(vec![moved(from + (open - from) * (step as f32 / 4.0))], &mut show);
    }
    assert!(drag::mark(&frames.ctx).is_none(), "no target takes the drag in open room");
    let away = texts(&frames.frame_shapes(&mut show));
    assert!(away.is_empty(), "nothing shows beside the pointer without a mark: {away:?}");
    frames.frame(vec![moved(SLOT.center())], &mut show);
    frames.idle(1, &mut show);
    assert!(matches!(drag::mark(&frames.ctx), Some(DropMark::Region { .. })), "the slot marks the region a drop takes");
    let shapes = frames.frame_shapes(&mut show);
    let over = texts(&shapes);
    assert!(over.len() == 1 && SLOT.contains_rect(over[0]), "the name shows once, inside the region: {over:?}");
    let (_, chip) = name_chip(&shapes).expect("the name lies on a chip");
    assert!(inside_outline(SLOT).contains_rect(chip), "the chip {chip:?} stays inside the outline of the region {SLOT:?}");
    frames.frame(vec![release(SLOT.center())], &mut show);
}

/// The name a drag shows and the chip under it: the smallest opaque fill painted before the name that holds it.
fn name_chip(shapes: &[Shape]) -> Option<(Rect, Rect)> {
    let at = shapes.iter().rposition(|shape| matches!(shape, Shape::Text(text) if text.galley.text().starts_with(char::is_alphabetic)))?;
    let name = shapes[at].visual_bounding_rect();
    let fills = shapes[..at].iter().filter_map(|shape| match shape {
        Shape::Rect(rect) if rect.fill.is_opaque() && rect.rect.contains_rect(name) => Some(rect.rect),
        _ => None,
    });
    fills.min_by(|a, b| a.area().total_cmp(&b.area())).map(|chip| (name, chip))
}

/// A target that keeps a drag's name off `clear`.
#[derive(Component)]
struct Strip {
    #[common]
    common: Common,
    mark: DropMark,
    beside: Option<NameBeside>,
}

impl Component for Strip {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: StripStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        cx.drop_target(&Keeps { mark: self.mark, beside: self.beside.clone() });
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// Takes every drop, marked with `mark` and the name beside `beside`.
struct Keeps {
    mark: DropMark,
    beside: Option<NameBeside>,
}

impl DropTarget<Payload> for Keeps {
    type Drop = ();

    fn accept(&self, _: &Payload, _: Pos2, _: DropOperation) -> Option<()> {
        Some(())
    }

    fn mark(&self, (): &()) -> DropMark {
        self.mark
    }

    fn name_beside(&self, (): &()) -> Option<NameBeside> {
        self.beside.clone()
    }
}

/// The room a named drag's targets lie in.
const ROOMY: Vec2 = Vec2::new(800.0, 600.0);

/// What a drag named "Layers and channels", held over the middle of a target at `at`, paints in a window `window` large.
fn named_over(window: Vec2, at: Rect, mark: DropMark, beside: Option<NameBeside>) -> Vec<Shape> {
    named_over_in_direction(window, at, mark, beside, Direction::Ltr)
}

/// What `named_over` paints with the source and target in `direction`.
fn named_over_in_direction(window: Vec2, at: Rect, mark: DropMark, beside: Option<NameBeside>, direction: Direction) -> Vec<Shape> {
    let seen = RefCell::new(Seen::default());
    let preview = DragPreview::Named(Label::Static("Layers and channels"));
    let mut show = |ui: &mut Ui| {
        Chip { common: Common::new(), seen: &seen, preview: preview.clone() }.id_salt("chip").show_at(ui, CHIP);
        Strip { common: Common::new(), mark, beside: beside.clone() }.id_salt("strip").show_at(ui, at);
    };
    let mut frames = Frames::new();
    frames.window(window);
    frames.root(RootEnv::default().direction(direction));
    let (from, to) = (CHIP.center(), at.center());
    frames.frame(vec![moved(from)], &mut show);
    frames.frame(vec![press(from)], &mut show);
    for step in 1..=4 {
        frames.frame(vec![moved(from + (to - from) * (step as f32 / 4.0))], &mut show);
    }
    frames.idle(1, &mut show);
    assert_eq!(drag::mark(&frames.ctx), Some(mark), "the target takes the drag");
    frames.frame_shapes(&mut show)
}

/// The drop mark's band width and halo in points, from the tokens and scale a frame resolves.
fn mark_reach() -> (f32, f32) {
    let mut frames = Frames::new();
    frames.frame(vec![], &mut |_: &mut Ui| {});
    let tokens = Env::of_root(&frames.ctx).tokens.clone();
    let ppp = frames.ctx.pixels_per_point();
    (RuleWidth::Points(tokens.stroke.thick).points(ppp), RuleWidth::Points(tokens.stroke.thin).points(ppp))
}

/// The part of `region` inside its mark's painted outline: the band and the halo on both sides of it.
fn inside_outline(region: Rect) -> Rect {
    let (band, halo) = mark_reach();
    region.shrink(band + 2.0 * halo)
}

/// A target that keeps the name off an area shows it on a chip beside that area, level with the pointer, on the side
/// with more room, for a region mark and for a line, with the target's icon before it. A line reaching past the clear
/// area moves the chip off the line too.
#[trial]
fn a_named_drag_shows_its_name_beside_what_its_target_keeps_clear() {
    let (band, halo) = mark_reach();
    let reach = band / 2.0 + halo;
    for left in [300.0, 700.0] {
        let strip = Rect::from_min_size(Pos2::new(left, 100.0), Vec2::new(60.0, 300.0));
        let line = DropMark::line(strip.left_center(), strip.right_center());
        for mark in [DropMark::region(strip), line] {
            let plain = named_over(ROOMY, strip, mark, Some(NameBeside::new(strip)));
            let (name, chip) = name_chip(&plain).expect("the name lies on a chip");
            assert!(!chip.intersects(strip), "{mark:?}: the chip {chip:?} stays off {strip:?}");
            assert!(chip.y_range().contains(strip.center().y), "{mark:?}: the chip {chip:?} is level with the pointer");
            assert_eq!(chip.center().x < strip.center().x, left > ROOMY.x / 2.0, "{mark:?}: the chip {chip:?} is on the roomier side");

            let beside = NameBeside::new(strip).icon(IconSpec::initial("5"));
            let shapes = named_over(ROOMY, strip, mark, Some(beside));
            let (_, wider) = name_chip(&shapes).expect("the name lies on a chip");
            let icon = texts(&shapes).into_iter().find(|text| text.width() < name.width()).expect("the icon's letter shows");
            assert!(wider.contains_rect(icon) && wider.width() > chip.width(), "the icon {icon:?} lies on the chip {wider:?}");
        }
        let from = Pos2::new(0.0, strip.center().y);
        let to = Pos2::new(ROOMY.x, strip.center().y);
        for mark in [DropMark::line(from, to), DropMark::region_at(strip, from, to)] {
            let shapes = named_over(ROOMY, strip, mark, Some(NameBeside::new(strip)));
            let (_, chip) = name_chip(&shapes).expect("the name shows beside the clear area and off the line");
            assert!(!chip.intersects(strip), "{mark:?}: the chip {chip:?} stays off {strip:?}");
            let painted = Rect::from_two_pos(from, to).expand(reach);
            assert!(!chip.intersects(painted), "{mark:?}: the chip {chip:?} stays off the line's band and halo {painted:?}");
        }
    }
}

/// A thick line through the clear area keeps the name's chip off its painted band and halo, beyond the inline gap.
#[trial]
fn a_named_drag_keeps_its_chip_off_a_thick_lines_band_and_halo() {
    let sizes = craft_theme::AppSizes::parse(br#"{"all":{"stroke.thick":8.0,"stroke.heavy":8.0}}"#).expect("valid thick strokes");
    let mut root = RootEnv::default();
    root.sizes = Arc::new(sizes);
    let mut frames = Frames::new();
    frames.window(ROOMY);
    frames.root(root);

    let strip = Rect::from_min_size(Pos2::new(300.0, 100.0), Vec2::new(60.0, 300.0));
    let from = Pos2::new(0.0, strip.center().y);
    let to = Pos2::new(ROOMY.x, strip.center().y);
    let mark = DropMark::line(from, to);
    let seen = RefCell::new(Seen::default());
    let mut widths = None;
    let mut show = |ui: &mut Ui| {
        let preview = DragPreview::Named(Label::Static("Layers and channels"));
        Chip { common: Common::new(), seen: &seen, preview }.id_salt("chip").show_at(ui, CHIP);
        let env = Env::of(ui);
        let ppp = ui.ctx().pixels_per_point();
        let band = RuleWidth::Points(env.tokens.stroke.thick).points(ppp);
        let halo = RuleWidth::Points(env.tokens.stroke.thin).points(ppp);
        widths = Some((band, halo, env.tokens.space.gap.inline));
        Strip { common: Common::new(), mark, beside: Some(NameBeside::new(strip)) }.id_salt("strip").show_at(ui, strip);
    };
    drag_chip_to(&mut frames, strip.center(), &mut show);
    frames.idle(1, &mut show);
    assert_eq!(drag::mark(&frames.ctx), Some(mark), "the strip takes the named drag");
    let shapes = frames.frame_shapes(&mut show);
    let (band, halo, gap) = widths.expect("the target's environment was read");
    let reach = band / 2.0 + halo;
    assert!(reach > gap, "the painted reach {reach} exceeds the spacing left when the band is ignored: {gap}");
    let (_, chip) = name_chip(&shapes).expect("the name shows beside the clear area and off the line");
    assert!(!chip.intersects(strip), "the chip {chip:?} stays off the clear area {strip:?}");
    let painted = Rect::from_two_pos(from, to).expand(reach);
    assert!(!chip.intersects(painted), "the chip {chip:?} stays off the line's thick band and halo {painted:?}");
}

/// A line as tall as the window blocking the roomier side leaves the name on the other side of the clear area,
/// or past the line when the clear area touches the window's left edge.
#[trial]
fn a_named_drag_shows_its_name_on_the_other_side_when_a_tall_line_blocks_the_roomier_side() {
    let strip = Rect::from_min_size(Pos2::new(ROOMY.x / 3.0, ROOMY.y / 6.0), ROOMY / 10.0);
    let shapes = named_over(ROOMY, strip, DropMark::region(strip), Some(NameBeside::new(strip)));
    let (_, roomy) = name_chip(&shapes).expect("the name shows on the roomier side");
    let from = Pos2::new(roomy.center().x, 0.0);
    let to = Pos2::new(from.x, ROOMY.y);
    let shapes = named_over(ROOMY, strip, DropMark::line(from, to), Some(NameBeside::new(strip)));
    let (_, chip) = name_chip(&shapes).expect("the name shows on the other side of the clear area");
    assert!(roomy.left() > strip.right() && chip.right() < strip.left(), "the chip {chip:?} switches sides from {roomy:?}");
    assert!(!chip.intersects(Rect::from_two_pos(from, to)), "the chip {chip:?} stays off the tall line");

    let strip = strip.translate(Vec2::new(-strip.left(), 0.0));
    let from = Pos2::new(strip.right() + roomy.width() / 2.0, 0.0);
    let to = Pos2::new(from.x, ROOMY.y);
    let shapes = named_over(ROOMY, strip, DropMark::line(from, to), Some(NameBeside::new(strip)));
    let (_, chip) = name_chip(&shapes).expect("the name shows past the line");
    assert!(chip.left() > from.x, "the chip {chip:?} lies past the tall line");
    assert!(!chip.intersects(strip), "the chip {chip:?} stays off the clear area {strip:?}");
    assert!(!chip.intersects(Rect::from_two_pos(from, to)), "the chip {chip:?} stays off the tall line");
}

/// A tall line with no room past it leaves the name cut to the gap beside a clear area touching the window's left edge.
#[trial]
fn a_named_drag_shows_its_name_cut_between_the_clear_area_and_a_tall_line() {
    let strip = Rect::from_min_size(Pos2::new(0.0, ROOMY.y / 6.0), ROOMY / 10.0);
    let shapes = named_over(ROOMY, strip, DropMark::region(strip), Some(NameBeside::new(strip)));
    let (_, whole) = name_chip(&shapes).expect("the whole name shows beside the clear area");
    let window = Vec2::new(strip.right() + whole.width() * 0.75, ROOMY.y);
    let from = Pos2::new(window.x, 0.0);
    let to = Pos2::new(from.x, window.y);
    let shapes = named_over(window, strip, DropMark::line(from, to), Some(NameBeside::new(strip)));
    let (name, chip) = name_chip(&shapes).expect("the cut name shows in the gap");
    assert!(chip.left() > strip.right() && chip.right() < from.x, "the chip {chip:?} lies between the strip {strip:?} and the line");
    assert!(!chip.intersects(strip), "the chip {chip:?} stays off the clear area {strip:?}");
    assert!(!chip.intersects(Rect::from_two_pos(from, to)), "the chip {chip:?} stays off the tall line");
    assert!(chip.width() < whole.width() && chip.contains_rect(name), "the name {name:?} fits on the cut chip {chip:?}");
}

/// A region with no room for the whole name shows the chip beside it; with no room in the window either, the name is cut
/// to the region; a window without room for either shows no name.
#[trial]
fn a_name_wider_than_its_region_shows_beside_it_or_cut_inside_it() {
    let narrow = Rect::from_min_size(Pos2::new(300.0, 100.0), Vec2::new(30.0, 200.0));
    let (_, chip) = name_chip(&named_over(ROOMY, narrow, DropMark::region(narrow), None)).expect("the name shows beside the region");
    assert!(!chip.intersects(narrow), "the chip {chip:?} stays off the narrow region {narrow:?}");

    let from = narrow.center();
    let to = from + Vec2::new(chip.width(), 0.0);
    let mark = DropMark::region_at(narrow, from, to);
    let (_, beside) = name_chip(&named_over(ROOMY, narrow, mark, None)).expect("the name shows beside the region and line");
    assert!(!beside.intersects(Rect::from_two_pos(from, to)), "the chip {beside:?} stays off the line from {from:?} to {to:?}");

    // As wide as the chip inside the region's padding needs, less a little.
    let cut = Rect::from_min_size(Pos2::new(0.0, 100.0), Vec2::new(chip.width(), 200.0));
    let shapes = named_over(Vec2::new(cut.width(), 400.0), cut, DropMark::region(cut), None);
    let (name, inside) = name_chip(&shapes).expect("the name shows cut inside the region");
    let clear = inside_outline(cut);
    assert!(clear.contains_rect(inside) && inside.contains_rect(name), "the name {name:?} and its chip {inside:?} stay in {clear:?}");

    let strip = Rect::from_min_size(Pos2::new(0.0, 100.0), Vec2::new(60.0, 200.0));
    let shapes = named_over(Vec2::new(strip.width(), 400.0), strip, DropMark::region(strip), Some(NameBeside::new(strip)));
    assert!(texts(&shapes).is_empty(), "no name covers an area kept clear: {:?}", texts(&shapes));

    // Room for the ellipsis alone beside the area names nothing, so nothing shows there.
    let sliver = Vec2::new(strip.width() + 2.0 * name.height(), 400.0);
    let shapes = named_over(sliver, strip, DropMark::region(strip), Some(NameBeside::new(strip)));
    assert!(texts(&shapes).is_empty(), "a name cut past reading shows: {:?}", texts(&shapes));
}

/// A short region as wide as the window fits the chip clear of the mark's painted outline (its band and the halo on
/// both sides of it) without adding the chip's padding again; a region a point shorter shows no name.
#[trial]
fn a_name_fits_in_a_short_region_with_room_for_its_chip_and_outline() {
    let (band, halo) = mark_reach();
    // The outline's centerline lies half a band and a halo inside the region, and its band and halo reach as far again.
    let reach = band + 2.0 * halo;
    let (_, whole) = name_chip(&named_over(ROOMY, SLOT, DropMark::region(SLOT), None)).expect("the whole name shows");
    let region = Rect::from_min_size(Pos2::ZERO, Vec2::new(ROOMY.x, whole.height() + 2.0 * reach));
    let shapes = named_over(ROOMY, SLOT, DropMark::region(region), None);
    let (name, chip) = name_chip(&shapes).expect("the name shows inside the short region");
    let clear = inside_outline(region);
    assert!(clear.contains_rect(chip) && chip.contains_rect(name), "the name {name:?} and chip {chip:?} stay off the outline, in {clear:?}");

    let shorter = Rect::from_min_size(Pos2::ZERO, region.size() - Vec2::new(0.0, 1.0));
    let shapes = named_over(ROOMY, SLOT, DropMark::region(shorter), None);
    assert!(texts(&shapes).is_empty(), "no name covers the outline of a region too short for it: {:?}", texts(&shapes));
}

/// A region too short for a chip shows its name cut beside it when neither side fits the whole name.
#[trial]
fn a_name_in_a_region_too_short_for_its_chip_shows_cut_beside_it() {
    let (_, whole) = name_chip(&named_over(ROOMY, SLOT, DropMark::region(SLOT), None)).expect("the whole name shows");
    let short = Rect::from_min_size(Pos2::new(0.0, CHIP.bottom() + whole.height()), Vec2::new(whole.width(), whole.height() / 2.0));
    let window = Vec2::new(short.right() + whole.width() * 0.75, ROOMY.y);
    let shapes = named_over(window, short, DropMark::region(short), None);
    let (name, chip) = name_chip(&shapes).expect("the name shows cut beside the short region");
    assert!(!chip.intersects(short), "the chip {chip:?} stays off the short region {short:?}");
    assert!(chip.width() < whole.width() && chip.contains_rect(name), "the name {name:?} fits on the cut chip {chip:?}");
    assert!(Rect::from_min_size(Pos2::ZERO, window).contains_rect(chip), "the chip {chip:?} stays in the window");
}

/// An area kept clear that reaches past the window's edge leaves the chip inside the window.
#[trial]
fn a_name_beside_an_area_past_the_windows_edge_stays_in_the_window() {
    let strip = Rect::from_min_size(Pos2::new(300.0, 100.0), Vec2::new(60.0, 200.0));
    let window = Rect::from_min_size(Pos2::ZERO, ROOMY);
    for past in [strip.translate(Vec2::new(-700.0, 0.0)), strip.translate(Vec2::new(900.0, 0.0))] {
        let shapes = named_over(ROOMY, strip, DropMark::region(strip), Some(NameBeside::new(past)));
        let (_, chip) = name_chip(&shapes).expect("the name lies on a chip");
        assert!(window.contains_rect(chip), "the chip {chip:?} beside {past:?} leaves the window");
    }
}

/// The name in a region that shows where in it the payload goes in lies under that line, clear of what stands beside it.
#[trial]
fn a_name_in_a_region_lies_under_the_line_the_payload_goes_in_at() {
    let region = Rect::from_min_size(Pos2::new(300.0, 100.0), Vec2::new(300.0, 300.0));
    let to = Pos2::new(region.left() + 20.0, region.top() + 40.0);
    let mark = DropMark::region_at(region, Pos2::new(to.x, region.top()), to);
    let (_, chip) = name_chip(&named_over(ROOMY, region, mark, None)).expect("the name lies on a chip");
    let clear = inside_outline(region);
    assert!(clear.contains_rect(chip) && chip.top() >= to.y, "the chip {chip:?} lies under the line's end {to:?} in {clear:?}");

    // A line down the whole region leaves no room under it: the chip goes past the line inside the region.
    let foot = Pos2::new(to.x, region.bottom());
    let mark = DropMark::region_at(region, Pos2::new(to.x, region.top()), foot);
    let (_, chip) = name_chip(&named_over(ROOMY, region, mark, None)).expect("the name lies on a chip");
    assert!(clear.contains_rect(chip) && chip.left() > foot.x, "the chip {chip:?} lies past the line at {foot:?} in {clear:?}");
}

/// A line down a region as wide as the window leaves the name inside on the roomier side of the line.
#[trial]
fn a_name_in_a_window_wide_region_lies_past_the_line() {
    let (_, whole) = name_chip(&named_over(ROOMY, SLOT, DropMark::region(SLOT), None)).expect("the name lies on a chip");
    let region = Rect::from_min_size(Pos2::new(0.0, CHIP.bottom() + whole.height()), Vec2::new(ROOMY.x, ROOMY.y / 2.0));
    for direction in [Direction::Ltr, Direction::Rtl] {
        let x = if direction.is_rtl() { region.right() - whole.width() / 2.0 } else { region.left() + whole.width() / 2.0 };
        let mark = DropMark::region_at(region, Pos2::new(x, region.top()), Pos2::new(x, region.bottom()));
        let shapes = named_over_in_direction(ROOMY, region, mark, None, direction);
        let (name, chip) = name_chip(&shapes).expect("the name lies on a chip past the line");
        let clear = inside_outline(region);
        assert!(clear.contains_rect(chip) && chip.contains_rect(name), "{direction:?}: the name {name:?} and chip {chip:?} stay in {clear:?}");
        let past = if direction.is_rtl() { chip.right() < x } else { chip.left() > x };
        assert!(past, "{direction:?}: the chip {chip:?} lies past the line at {x}");

        // Near the reading end, only the room before the line fits the cut name.
        let region = Rect::from_min_size(region.min, Vec2::new(whole.width(), region.height()));
        let x = if direction.is_rtl() { region.left() + whole.width() / 5.0 } else { region.right() - whole.width() / 5.0 };
        let mark = DropMark::region_at(region, Pos2::new(x, region.top()), Pos2::new(x, region.bottom()));
        let shapes = named_over_in_direction(Vec2::new(region.width(), ROOMY.y), region, mark, None, direction);
        let (name, chip) = name_chip(&shapes).expect("the cut name lies on a chip before the line");
        let clear = inside_outline(region);
        assert!(clear.contains_rect(chip) && chip.contains_rect(name), "{direction:?}: the name {name:?} and chip {chip:?} stay in {clear:?}");
        let before = if direction.is_rtl() { chip.left() > x } else { chip.right() < x };
        assert!(before && chip.width() < whole.width(), "{direction:?}: the cut chip {chip:?} lies before the line at {x}");
    }
}

/// The name in a region that begins above and past the window shows in the part of it the window shows.
#[trial]
fn a_name_in_a_region_past_the_windows_edge_stays_in_the_window() {
    let at = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(200.0, 200.0));
    let region = Rect::from_min_max(Pos2::new(-200.0, -200.0), at.max);
    let (_, chip) = name_chip(&named_over(ROOMY, at, DropMark::region(region), None)).expect("the name lies on a chip");
    let shown = region.intersect(Rect::from_min_size(Pos2::ZERO, ROOMY));
    assert!(shown.contains_rect(chip), "the chip {chip:?} lies in the part of the region the window shows {shown:?}");
}

/// A drop lands where the button went up: the pointer moving on out of the target after the release, in the same
/// frame, does not take the drop away from it.
#[trial]
fn a_drop_lands_where_the_button_went_up_though_the_pointer_moves_on_in_its_frame() {
    let seen = RefCell::new(Seen::default());
    let mut show = |ui: &mut Ui| {
        Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
        Slot { common: Common::new(), seen: &seen, mark: DropMark::region(SLOT) }.id_salt("slot").show_at(ui, SLOT);
    };
    let mut frames = Frames::new();
    let (from, to) = (CHIP.center(), SLOT.center());
    frames.frame(vec![moved(from)], &mut show);
    frames.frame(vec![press(from)], &mut show);
    for step in 1..=4 {
        frames.frame(vec![moved(from + (to - from) * (step as f32 / 4.0))], &mut show);
    }
    frames.idle(1, &mut show);
    let away = Pos2::new(120.0, 200.0);
    assert!(!SLOT.contains(away));
    frames.frame(vec![release(to), moved(away)], &mut show);
    frames.idle(2, &mut show);
    let dropped: Vec<u32> = seen.borrow().dropped.iter().map(|(payload, _)| *payload).collect();
    assert_eq!(dropped, [7], "the slot under the release takes the drop");
}

/// A drop in the drag's own window uses the drag button's release position and modifiers when another button goes up
/// later in the same pass.
#[trial]
fn a_drop_in_its_own_window_uses_the_drag_buttons_release() {
    let away = Pos2::new(120.0, 200.0);
    assert!(!SLOT.contains(away));
    for other_at in [SLOT.center(), away] {
        let seen = RefCell::new(Seen::default());
        let mut show = |ui: &mut Ui| {
            Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
            Slot { common: Common::new(), seen: &seen, mark: DropMark::region(SLOT) }.id_salt("slot").show_at(ui, SLOT);
        };
        let mut frames = Frames::new();
        let (from, to) = (CHIP.center(), SLOT.center());
        frames.frame(vec![moved(from)], &mut show);
        frames.frame(vec![press(from)], &mut show);
        for step in 1..=4 {
            frames.frame(vec![moved(from + (to - from) * (step as f32 / 4.0))], &mut show);
        }
        frames.idle(1, &mut show);
        let other = egui::PointerButton::Extra1;
        frames.frame(vec![egui::Event::PointerButton { pos: to, button: other, pressed: true, modifiers: egui::Modifiers::NONE }], &mut show);
        frames.frame(
            vec![release(to), egui::Event::PointerButton { pos: other_at, button: other, pressed: false, modifiers: egui::Modifiers::ALT }],
            &mut show,
        );
        frames.idle(2, &mut show);
        assert_eq!(seen.borrow().dropped, vec![(7, DropOperation::Move)], "the drag button went up over the slot without modifiers");
    }
}

/// q150: a plain egui widget outside the contract starts a framework drag with `drag::start`, and a contract drop
/// target under the release takes its payload.
#[trial]
fn a_plain_egui_widget_starts_a_drag_that_a_contract_target_takes() {
    let seen = RefCell::new(Seen::default());
    let mut show = |ui: &mut Ui| {
        let tile = ui.interact(CHIP, ui.scope_id().with("tile"), egui::Sense::drag());
        if tile.drag_started() {
            let env = craft_ui::runtime::env::Env::of(ui);
            drag::start(ui.ctx(), tile.id, &env.view(), Arc::new(Payload(7)), Vec::new(), DragPreview::None);
        }
        Slot { common: Common::new(), seen: &seen, mark: DropMark::region(SLOT) }.id_salt("slot").show_at(ui, SLOT);
    };
    let mut frames = Frames::new();
    drag_chip_to(&mut frames, SLOT.center(), &mut show);
    frames.idle(1, &mut show);
    frames.frame(vec![release(SLOT.center())], &mut show);
    frames.idle(2, &mut show);
    assert_eq!(seen.borrow().dropped, [(7, DropOperation::Move)], "the slot takes the widget's payload once");
}

/// Takes drops of the payload while `open` is set, as the drop numbered `tag`.
struct Gate<'a> {
    open: &'a Cell<bool>,
    tag: u32,
}

impl DropTarget<Payload> for Gate<'_> {
    type Drop = u32;

    fn accept(&self, _: &Payload, _: Pos2, _: DropOperation) -> Option<Self::Drop> {
        self.open.get().then_some(self.tag)
    }

    fn mark(&self, _: &Self::Drop) -> DropMark {
        DropMark::region(SLOT)
    }
}

/// Two drop targets over the same rect, the first taking drops while `first` is set and the second while `second` is.
#[derive(Component)]
struct Pair<'a> {
    #[common]
    common: Common,
    first: &'a Cell<bool>,
    second: &'a Cell<bool>,
    dropped: &'a RefCell<Vec<u32>>,
}

impl Component for Pair<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: PairStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        SLOT.size()
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        for (open, tag) in [(self.first, 1), (self.second, 2)] {
            if let Some(tag) = cx.drop_target(&Gate { open, tag }) {
                self.dropped.borrow_mut().push(tag);
            }
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// The drop goes only to the target that won at the release: when that target stops accepting before the delivery pass,
/// a later target of the same component that starts accepting does not take the drop in its place.
#[trial]
fn a_drop_won_by_a_target_that_stops_accepting_does_not_go_to_a_later_target_of_the_same_component() {
    let seen = RefCell::new(Seen::default());
    let (first, second) = (Cell::new(true), Cell::new(false));
    let dropped = RefCell::new(Vec::new());
    let mut show = |ui: &mut Ui| {
        Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
        Pair { common: Common::new(), first: &first, second: &second, dropped: &dropped }.id_salt("pair").show_at(ui, SLOT);
    };
    let mut frames = Frames::new();
    drag_chip_to(&mut frames, SLOT.center(), &mut show);
    frames.idle(1, &mut show);
    frames.frame(vec![release(SLOT.center())], &mut show);
    first.set(false);
    second.set(true);
    frames.idle(2, &mut show);
    assert!(dropped.borrow().is_empty(), "the second target never won, so it takes no drop: {:?}", dropped.borrow());
}

/// Refuses every drop, naming why.
struct Refuses;

impl DropTarget<Payload> for Refuses {
    type Drop = ();

    fn accept(&self, _: &Payload, _: Pos2, _: DropOperation) -> Option<Self::Drop> {
        None
    }

    fn mark(&self, _: &Self::Drop) -> DropMark {
        DropMark::region(SLOT)
    }

    fn refusal(&self, _: &Payload, _: Pos2) -> Option<Arc<dyn std::any::Any + Send + Sync>> {
        Some(Arc::new("full"))
    }
}

/// A slot that refuses every drop.
#[derive(Component)]
struct Full {
    #[common]
    common: Common,
}

impl Component for Full {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: FullStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        SLOT.size()
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let _ = cx.drop_target(&Refuses);
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// The source reads the refusal of the target under a release no target took, but not that of a target a modal shown
/// later in the release pass holds.
#[trial]
fn a_refusal_under_a_modal_shown_in_the_release_pass_is_not_reported() {
    let seen = RefCell::new(Seen::default());
    let modal = Cell::new(false);
    let mut show = |ui: &mut Ui| {
        Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
        Full { common: Common::new() }.id_salt("full").show_at(ui, SLOT);
        if modal.get() {
            let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
            Modal { common: Common::new(), props }.id_salt("alert").show(ui, |_, _| {});
        }
    };
    let mut frames = Frames::new();
    drag_chip_to(&mut frames, SLOT.center(), &mut show);
    frames.idle(1, &mut show);
    frames.frame(vec![release(SLOT.center())], &mut show);
    frames.idle(2, &mut show);
    assert_eq!(seen.borrow().refused, [Some("full")], "the slot under the release names its refusal");

    drag_chip_to(&mut frames, SLOT.center(), &mut show);
    frames.idle(1, &mut show);
    modal.set(true);
    frames.frame(vec![release(SLOT.center())], &mut show);
    frames.idle(2, &mut show);
    assert_eq!(seen.borrow().refused, [Some("full"), None], "a modal shown in the release pass holds the slot, so it names nothing");
}

/// A floating layer over a slot hides the slot from the drag: a release over the layer's refusing target is refused
/// there and never falls through to the slot behind it, which takes the drop once the layer is gone (LoopCraft #104: an
/// effect dropped on a floating piano roll covering a mixer strip leaves the strip alone).
#[trial]
fn a_refusing_target_on_a_floating_layer_hides_the_slot_behind_it() {
    use craft_ui::contract::overlay::{FloatPlace, Place};
    let seen = RefCell::new(Seen::default());
    let floating = Cell::new(true);
    let mut show = |ui: &mut Ui| {
        Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
        Slot { common: Common::new(), seen: &seen, mark: DropMark::region(SLOT) }.id_salt("slot").show_at(ui, SLOT);
        if floating.get() {
            let props = ContainerProps::new().mount(Mount::Layer(Overlay::floating().place(Place::Float(FloatPlace::at(SLOT.min)))));
            Modal { common: Common::new(), props }.id_salt("roll").show(ui, |ui, _| {
                Full { common: Common::new() }.id_salt("full").show(ui);
            });
        }
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    drag_chip_to(&mut frames, SLOT.center(), &mut show);
    frames.idle(1, &mut show);
    frames.frame(vec![release(SLOT.center())], &mut show);
    frames.idle(2, &mut show);
    assert!(seen.borrow().dropped.is_empty(), "the slot under the floating layer takes nothing: {:?}", seen.borrow().dropped);
    assert_eq!(seen.borrow().refused, [Some("full")], "the layer's target in front names its refusal");

    floating.set(false);
    frames.idle(2, &mut show);
    drag_chip_to(&mut frames, SLOT.center(), &mut show);
    frames.idle(1, &mut show);
    frames.frame(vec![release(SLOT.center())], &mut show);
    frames.idle(2, &mut show);
    assert_eq!(seen.borrow().dropped.len(), 1, "with the layer gone the slot takes the drop");
}

/// A target that names a refusal keeps the drop from the window-wide target, and an accepting target at the same place takes
/// it from both, whichever of them shows last.
#[trial]
fn a_named_refusal_comes_between_the_targets_of_components_and_the_window() {
    let run = |full: bool, slot: Option<bool>| {
        let seen = RefCell::new(Seen::default());
        let mut show = |ui: &mut Ui| {
            Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
            Catch { common: Common::new(), seen: &seen }.id_salt("catch").show_at(ui, SLOT);
            let slot_here = |ui: &mut Ui| {
                Slot { common: Common::new(), seen: &seen, mark: DropMark::region(SLOT) }.id_salt("slot").show_at(ui, SLOT);
            };
            if slot == Some(false) {
                slot_here(ui);
            }
            if full {
                Full { common: Common::new() }.id_salt("full").show_at(ui, SLOT);
            }
            if slot == Some(true) {
                slot_here(ui);
            }
        };
        let mut frames = Frames::new();
        drag_chip_to(&mut frames, SLOT.center(), &mut show);
        frames.idle(1, &mut show);
        frames.frame(vec![release(SLOT.center())], &mut show);
        frames.idle(2, &mut show);
        let seen = seen.borrow();
        (seen.dropped.len(), seen.caught, seen.refused.clone())
    };
    assert_eq!(run(false, None), (0, 1, vec![None]), "the window takes what no component does");
    assert_eq!(run(true, None), (0, 0, vec![Some("full")]), "a refusal that names a value keeps it from the window");
    for slot_last in [false, true] {
        assert_eq!(run(true, Some(slot_last)), (1, 0, vec![None]), "an accepting target takes it, shown last: {slot_last}");
    }
}

/// Takes drops in two halves of [`SLOT`], each a place of its own, and stays on the one it had while `keeps`.
struct Halves<'a> {
    keeps: bool,
    held: &'a RefCell<Vec<Option<egui::Id>>>,
    ctx: &'a egui::Context,
}

impl Halves<'_> {
    fn half(right: bool) -> egui::Id {
        egui::Id::unique(("half", right))
    }
}

impl DropTarget<Payload> for Halves<'_> {
    type Drop = egui::Id;

    fn accept(&self, _: &Payload, at: Pos2, _: DropOperation) -> Option<Self::Drop> {
        let held = drag::held_place(self.ctx);
        self.held.borrow_mut().push(held);
        held.filter(|_| self.keeps).or_else(|| SLOT.contains(at).then(|| Self::half(at.x > SLOT.center().x)))
    }

    fn mark(&self, _: &Self::Drop) -> DropMark {
        DropMark::region(SLOT)
    }

    fn place(&self, drop: &Self::Drop) -> Option<egui::Id> {
        Some(*drop)
    }
}

/// Reads what [`Halves`] was dropped on.
#[derive(Component)]
struct Halved<'a> {
    #[common]
    common: Common,
    keeps: bool,
    held: &'a RefCell<Vec<Option<egui::Id>>>,
    dropped: &'a Cell<Option<egui::Id>>,
}

impl Component for Halved<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: HalvedStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        SLOT.size()
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let ctx = cx.core.ctx.clone();
        if let Some(half) = cx.drop_target(&Halves { keeps: self.keeps, held: self.held, ctx: &ctx }) {
            self.dropped.set(Some(half));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// A target of several places reads back the one it named while it would take the drop, and the next drag starts without it.
#[trial]
fn a_target_reads_the_place_it_named_until_the_drag_ends() {
    for keeps in [false, true] {
        let (seen, held, dropped) = (RefCell::new(Seen::default()), RefCell::new(Vec::new()), Cell::new(None));
        let mut show = |ui: &mut Ui| {
            Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
            Halved { common: Common::new(), keeps, held: &held, dropped: &dropped }.id_salt("halves").show_at(ui, SLOT);
        };
        let mut frames = Frames::new();
        let (left, right) = (SLOT.center() - Vec2::new(8.0, 0.0), SLOT.center() + Vec2::new(8.0, 0.0));
        for _ in 0..2 {
            drag_chip_to(&mut frames, left, &mut show);
            frames.idle(1, &mut show);
            assert_eq!(held.borrow().first(), Some(&None), "keeps {keeps}: a drag starts with no place");
            assert_eq!(held.borrow().last(), Some(&Some(Halves::half(false))), "keeps {keeps}: then has the one it named");
            frames.frame(vec![moved(right)], &mut show);
            frames.frame(vec![release(right)], &mut show);
            frames.idle(2, &mut show);
            assert_eq!(dropped.take(), Some(Halves::half(!keeps)), "keeps {keeps}");
            held.borrow_mut().clear();
        }
    }
}

/// The picture an item drag of the ghost trial shows: a texture id no other shape uses.
const PICTURE: egui::TextureId = egui::TextureId::User(7);

/// The textured shapes among `shapes` other than the font atlas and `picture`, each as its texture and tint: the
/// ghost's verdict mark.
fn verdict_marks(shapes: &[Shape], picture: egui::TextureId) -> Vec<(egui::TextureId, egui::Color32)> {
    shapes
        .iter()
        .filter(|shape| shape.texture_id() != egui::TextureId::default() && shape.texture_id() != picture)
        .map(|shape| {
            let tint = match shape {
                Shape::Mesh(mesh) => mesh.vertices.first().map_or(egui::Color32::TRANSPARENT, |vertex| vertex.color),
                Shape::Rect(rect) => rect.fill,
                _ => egui::Color32::TRANSPARENT,
            };
            (shape.texture_id(), tint)
        })
        .collect()
}

/// The cursor and the shapes of a frame with the pointer moved to `to`, once the drag has settled there.
fn settled_at(frames: &mut Frames, to: Pos2, show: &mut impl FnMut(&mut Ui)) -> (egui::CursorIcon, Vec<Shape>) {
    frames.frame(vec![moved(to)], &mut *show);
    frames.idle(1, &mut *show);
    let cursor = frames.cursor_icon();
    (cursor, frames.frame_shapes(&mut *show))
}

/// How many of `shapes` paint `picture`.
fn painted(shapes: &[Shape], picture: egui::TextureId) -> usize {
    shapes.iter().filter(|shape| shape.texture_id() == picture).count()
}

/// An item drag shows its picture by the pointer, or its name in a chip when it has none; its corner mark gives the
/// verdict of the target under the pointer and changes with it, agreeing with the cursor: over a slot that takes the
/// drop one mark, off it the other, and back over the slot the first again. Nothing shows after the release.
#[trial]
fn an_item_ghost_shows_its_picture_and_the_verdict_of_the_target_under_the_pointer() {
    let seen = RefCell::new(Seen::default());
    let picture = Cell::new(Some(PICTURE));
    let mut show = |ui: &mut Ui| {
        let preview = DragPreview::item(picture.get(), Label::Static(NAME));
        Chip { common: Common::new(), seen: &seen, preview }.id_salt("chip").show_at(ui, CHIP);
        Slot { common: Common::new(), seen: &seen, mark: DropMark::region(SLOT) }.id_salt("slot").show_at(ui, SLOT);
    };
    let mut frames = Frames::new();
    let open = Pos2::new(120.0, 200.0);
    assert!(!SLOT.contains(open));
    drag_chip_to(&mut frames, open, &mut show);
    let (refused, off) = settled_at(&mut frames, open, &mut show);
    assert_eq!(refused, egui::CursorIcon::NotAllowed, "in open room no target takes the drop");
    assert!(painted(&off, PICTURE) > 0, "the ghost shows the item's picture");
    let refusing = verdict_marks(&off, PICTURE);
    assert!(!refusing.is_empty(), "the ghost shows a verdict mark where nothing takes the drop");

    let (taken, over) = settled_at(&mut frames, SLOT.center(), &mut show);
    assert_ne!(taken, egui::CursorIcon::NotAllowed, "the slot takes the drop");
    assert!(painted(&over, PICTURE) > 0, "the picture follows the pointer over the slot");
    let taking = verdict_marks(&over, PICTURE);
    assert!(!taking.is_empty() && taking != refusing, "over a taking slot the mark changes: {taking:?} vs {refusing:?}");

    let (cursor, back) = settled_at(&mut frames, open, &mut show);
    assert_eq!(cursor, egui::CursorIcon::NotAllowed);
    assert_eq!(verdict_marks(&back, PICTURE), refusing, "off the slot the mark agrees with the refusing cursor again");
    let (cursor, again) = settled_at(&mut frames, SLOT.center(), &mut show);
    assert_ne!(cursor, egui::CursorIcon::NotAllowed);
    assert_eq!(verdict_marks(&again, PICTURE), taking, "over the slot the mark agrees with the taking cursor again");

    frames.frame(vec![release(SLOT.center())], &mut show);
    frames.idle(2, &mut show);
    let after = frames.frame_shapes(&mut show);
    assert_eq!(painted(&after, PICTURE), 0, "the ghost is gone after the release");
    assert!(verdict_marks(&after, PICTURE).is_empty(), "and its mark with it");

    // Without a picture the item shows its name in a chip.
    picture.set(None);
    drag_chip_to(&mut frames, open, &mut show);
    frames.idle(1, &mut show);
    let chip = frames.frame_shapes(&mut show);
    assert_eq!(painted(&chip, PICTURE), 0, "an item without a picture paints none");
    assert!(!texts(&chip).is_empty(), "it shows its name instead");
    frames.frame(vec![release(open)], &mut show);
}

/// The typed payload of a drag from one window reads back in another window's pass with the session pointer, which
/// follows the pointer the source window sees, while egui's own pointer in the other window stays where it was.
#[trial]
fn a_typed_drag_reads_back_in_another_window_with_the_session_pointer() {
    let seen = RefCell::new(Seen::default());
    let read = RefCell::new(None::<(u32, Pos2, Option<Pos2>)>);
    let windows = Windows::new();
    let other = ViewportId::from_hash_of("other");
    let at = |min: Pos2, size: Vec2| ViewportInfo { inner_rect: Some(Rect::from_min_size(min, size)), ..ViewportInfo::default() };
    windows.root_info(at(Pos2::ZERO, Vec2::new(800.0, 600.0)));
    windows.child_info(at(Pos2::new(100.0, 100.0), Vec2::new(400.0, 300.0)));
    let frame = |events: Vec<egui::Event>| {
        windows.frame(events, vec![], |ui| {
            Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
            ui.ctx().show_viewport_immediate(other, ViewportBuilder::default(), |other_ui, _| {
                let ctx = other_ui.ctx();
                let egui_pointer = ctx.input(|input| input.pointer.latest_pos());
                *read.borrow_mut() = drag::dragging::<Payload>(ctx).map(|(payload, at)| (payload.0, at, egui_pointer));
            });
        });
    };
    // The other window sits at (100, 100) on the desktop: both points the drag reads at lie inside it, where the
    // session pointer maps into it (`drag::cross_window_pointer`).
    let (over, further) = (Pos2::new(350.0, 135.0), Pos2::new(410.0, 175.0));
    let from = CHIP.center();
    for _ in 0..2 {
        frame(vec![]);
    }
    frame(vec![moved(from)]);
    frame(vec![press(from)]);
    for to in [from + Vec2::new(30.0, 0.0), from + Vec2::new(100.0, 0.0), over] {
        frame(vec![moved(to)]);
    }
    frame(vec![]);
    let (payload, first, egui_first) = read.borrow().expect("the other window reads the running drag");
    assert_eq!(payload, 7, "the payload is the one the chip dragged");
    frame(vec![moved(further)]);
    frame(vec![]);
    let (_, second, egui_second) = read.borrow().expect("the drag still runs");
    assert!((second - first).length() > 1.0, "the session pointer follows the source window's pointer: {first:?} -> {second:?}");
    assert_eq!(egui_second, egui_first, "egui's pointer in the other window saw no move");
    frame(vec![release(further)]);
    for _ in 0..2 {
        frame(vec![]);
    }
    assert!(read.borrow().is_none(), "no drag runs after the release");
}

/// The source reads the refusal of the target under the drag button's release when another button goes up later in the
/// same pass.
#[trial]
fn a_refusal_is_reported_when_another_button_goes_up_after_the_drag_button() {
    let seen = RefCell::new(Seen::default());
    let mut show = |ui: &mut Ui| {
        Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
        Full { common: Common::new() }.id_salt("full").show_at(ui, SLOT);
    };
    let mut frames = Frames::new();
    let to = SLOT.center();
    drag_chip_to(&mut frames, to, &mut show);
    frames.idle(1, &mut show);
    let other = egui::PointerButton::Extra1;
    frames.frame(vec![egui::Event::PointerButton { pos: to, button: other, pressed: true, modifiers: egui::Modifiers::NONE }], &mut show);
    frames
        .frame(vec![release(to), egui::Event::PointerButton { pos: to, button: other, pressed: false, modifiers: egui::Modifiers::NONE }], &mut show);
    frames.idle(2, &mut show);
    assert_eq!(seen.borrow().refused, [Some("full")], "the slot under the drag button's release names its refusal");
}

#[trial]
fn a_refusal_is_not_reported_when_the_drag_button_goes_down_again_before_another_button_goes_up() {
    let seen = RefCell::new(Seen::default());
    let mut show = |ui: &mut Ui| {
        Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
        Full { common: Common::new() }.id_salt("full").show_at(ui, SLOT);
    };
    let mut frames = Frames::new();
    let to = SLOT.center();
    drag_chip_to(&mut frames, to, &mut show);
    frames.idle(1, &mut show);
    let other = egui::PointerButton::Extra1;
    frames.frame(vec![egui::Event::PointerButton { pos: to, button: other, pressed: true, modifiers: egui::Modifiers::NONE }], &mut show);
    frames.frame(
        vec![release(to), press(to), egui::Event::PointerButton { pos: to, button: other, pressed: false, modifiers: egui::Modifiers::NONE }],
        &mut show,
    );
    let open = Pos2::new(120.0, 200.0);
    frames.frame(vec![moved(open)], &mut show);
    frames.frame(vec![release(open)], &mut show);
    frames.idle(2, &mut show);
    assert_eq!(seen.borrow().refused, [None]);
}

/// The drag button going up over a slot and down again outside it, with another button going up in the same pass,
/// leaves the drag running at the pointer: the slot does not stay marked and the drop takes the pass's own modifiers.
#[trial]
fn a_drag_pressed_again_outside_a_slot_does_not_keep_the_slot_marked() {
    let seen = RefCell::new(Seen::default());
    let mut show = |ui: &mut Ui| {
        Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
        Slot { common: Common::new(), seen: &seen, mark: DropMark::region(SLOT) }.id_salt("slot").show_at(ui, SLOT);
    };
    let mut frames = Frames::new();
    let to = SLOT.center();
    let away = Pos2::new(120.0, 200.0);
    assert!(!SLOT.contains(away));
    drag_chip_to(&mut frames, to, &mut show);
    frames.idle(1, &mut show);
    assert!(drag::mark(&frames.ctx).is_some(), "the slot marks the drag over it");
    let other = egui::PointerButton::Extra1;
    frames.frame(vec![egui::Event::PointerButton { pos: to, button: other, pressed: true, modifiers: egui::Modifiers::NONE }], &mut show);
    frames.frame(
        vec![
            egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::ALT },
            moved(away),
            press(away),
            egui::Event::PointerButton { pos: away, button: other, pressed: false, modifiers: egui::Modifiers::ALT },
        ],
        &mut show,
    );
    assert!(drag::mark(&frames.ctx).is_none(), "the slot is not marked while the drag button is down outside it");
    assert!(!drag::drop_modifiers(&frames.ctx).alt, "the drop takes the pass's modifiers, not a release's");
    frames.idle(1, &mut show);
    assert!(drag::mark(&frames.ctx).is_none(), "the slot stays unmarked in the next pass");
    assert!(seen.borrow().dropped.is_empty(), "nothing drops while the drag button is down");
}

/// The bounds of the text shapes among `shapes`.
fn texts(shapes: &[Shape]) -> Vec<Rect> {
    shapes.iter().filter(|shape| matches!(shape, Shape::Text(_))).map(Shape::visual_bounding_rect).collect()
}

/// A drag that starts in one window and ends over a target in another: the session maps the pointer to desktop
/// space, the other window's target takes the drop one frame after the release, and the source learns the
/// operation in the frame after that.
#[trial]
fn a_drag_crosses_windows_and_the_target_in_the_other_window_takes_the_drop() {
    cross_window_drop(RootEnv::default());
}

#[trial]
fn a_custom_drop_mark_keeps_the_outline_in_another_window() {
    let mut root = RootEnv::default();
    root.values.set(drag::CustomDropMark::for_payload::<Payload>());
    cross_window_drop(root);
}

fn cross_window_drop(root: RootEnv) {
    let seen = RefCell::new(Seen::default());
    let windows = Windows::new();
    windows.root_env(root);
    let other = ViewportId::from_hash_of("other");
    let at = |min: Pos2, size: Vec2| ViewportInfo { inner_rect: Some(Rect::from_min_size(min, size)), ..ViewportInfo::default() };
    windows.root_info(at(Pos2::ZERO, Vec2::new(800.0, 600.0)));
    windows.child_info(at(Pos2::new(100.0, 100.0), Vec2::new(400.0, 300.0)));
    let frame = |events: Vec<egui::Event>| {
        windows.frame(events, vec![], |ui| {
            Chip { common: Common::new(), seen: &seen, preview: DragPreview::Badge(Label::Static(BADGE)) }.id_salt("chip").show_at(ui, CHIP);
            ui.ctx().show_viewport_immediate(other, ViewportBuilder::default(), |other_ui, _| {
                Slot { common: Common::new(), seen: &seen, mark: DropMark::Into(SLOT) }.id_salt("slot").show_at(other_ui, SLOT);
            });
        })
    };
    // The slot's centre in the other window is (250, 35); that window sits at (100, 100) on the desktop, so the
    // source window's pointer is at (350, 135).
    let over = Pos2::new(350.0, 135.0);
    let from = CHIP.center();
    for _ in 0..2 {
        frame(vec![]);
    }
    frame(vec![moved(from)]);
    frame(vec![press(from)]);
    for to in [from + Vec2::new(30.0, 0.0), from + Vec2::new(100.0, 0.0), over] {
        frame(vec![moved(to)]);
    }
    let out = frame(vec![]);
    assert!(out.shapes.iter().any(|(id, shapes)| *id == other && slot_outline(shapes)), "the source cannot paint in the target window");
    assert!(seen.borrow().dropped.is_empty(), "nothing drops while the button is down");
    frame(vec![release(over)]);
    for _ in 0..3 {
        frame(vec![]);
    }
    let seen = seen.borrow();
    assert_eq!(seen.dropped, vec![(7, DropOperation::Move)], "the other window's target took the drop once");
    let ops: Vec<_> = seen.ended.iter().map(|(op, _)| *op).collect();
    assert_eq!(ops, vec![Some(DropOperation::Move)], "the source saw the operation once");
}

thread_local! {
    /// What the slot in a `SlotView` saw.
    static IN_VIEW: RefCell<Seen> = RefCell::default();
}

/// A memoized view that shows one slot, laid out in the view.
#[derive(MemoProps)]
struct SlotView {}

fn slot_view(_: &mut SlotView, ui: &mut Ui) {
    IN_VIEW.with(|seen| Slot { common: Common::new(), seen, mark: DropMark::Into(SLOT) }.id_salt("slot").show(ui));
}

/// A drag from another window reaches a target inside a memoized view that had settled: the other window gets no
/// pointer input of its own while the source window holds the pointer, so the view runs for the desktop pointer over
/// it, marks the drag and takes the drop.
#[trial]
fn a_drag_from_another_window_reaches_a_target_in_a_settled_memoized_view() {
    IN_VIEW.with(|seen| *seen.borrow_mut() = Seen::default());
    let seen = RefCell::new(Seen::default());
    let windows = Windows::new();
    let other = ViewportId::from_hash_of("other");
    let at = |min: Pos2, size: Vec2| ViewportInfo { inner_rect: Some(Rect::from_min_size(min, size)), ..ViewportInfo::default() };
    windows.root_info(at(Pos2::ZERO, Vec2::new(800.0, 600.0)));
    windows.child_info(at(Pos2::new(100.0, 100.0), Vec2::new(400.0, 300.0)));
    let frame = |events: Vec<egui::Event>| {
        windows.frame(events, vec![], |ui| {
            Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
            ui.ctx().show_viewport_immediate(other, ViewportBuilder::default(), |other_ui, _| {
                in_region(other_ui, SLOT, |ui| {
                    let _ = MemoView::new("slot view", SlotView {}, slot_view).show(ui);
                });
            });
        });
    };
    // The slot's centre in the other window is (250, 35); that window sits at (100, 100) on the desktop.
    let over = Pos2::new(350.0, 135.0);
    let from = CHIP.center();
    // The view settles before the drag: it replays from here on until something reaches it.
    for _ in 0..5 {
        frame(vec![]);
    }
    frame(vec![moved(from)]);
    frame(vec![press(from)]);
    for to in [from + Vec2::new(30.0, 0.0), from + Vec2::new(100.0, 0.0), over] {
        frame(vec![moved(to)]);
    }
    frame(vec![]);
    assert!(drag::mark(&windows.ctx).is_some(), "the slot in the view marks the drag over it");
    // Still in the other window, below the slot (250, 200 there).
    let off = Pos2::new(350.0, 300.0);
    frame(vec![moved(off)]);
    let runs: Vec<MemoRun> =
        last_frame_memo_runs(&windows.ctx).into_iter().filter(|(name, _, _)| name.contains("SlotView")).map(|(_, _, run)| run).collect();
    assert!(runs.contains(&MemoRun::Ran), "the view runs again once the pointer leaves it, so what it shows for the drag goes: {runs:?}");
    frame(vec![]);
    assert!(drag::mark(&windows.ctx).is_none(), "the mark goes once the pointer leaves the slot");
    frame(vec![moved(over)]);
    frame(vec![]);
    assert!(drag::mark(&windows.ctx).is_some(), "the slot marks the drag again when the pointer comes back");
    frame(vec![release(over)]);
    for _ in 0..3 {
        frame(vec![]);
    }
    IN_VIEW.with(|in_view| assert_eq!(in_view.borrow().dropped, vec![(7, DropOperation::Move)], "the slot in the view took the drop once"));
    let ops: Vec<_> = seen.borrow().ended.iter().map(|(op, _)| *op).collect();
    assert_eq!(ops, vec![Some(DropOperation::Move)], "the source saw the operation once");
}

/// A drag that starts in the frame after another window's target took the last drop runs: the taken session ends in
/// the frame it was taken.
#[trial]
fn a_drag_starts_in_the_frame_after_another_windows_target_took_the_last_drop() {
    let seen = RefCell::new(Seen::default());
    let windows = Windows::new();
    let other = ViewportId::from_hash_of("other");
    let at = |min: Pos2, size: Vec2| ViewportInfo { inner_rect: Some(Rect::from_min_size(min, size)), ..ViewportInfo::default() };
    windows.root_info(at(Pos2::ZERO, Vec2::new(800.0, 600.0)));
    windows.child_info(at(Pos2::new(100.0, 100.0), Vec2::new(400.0, 300.0)));
    let frame = |events: Vec<egui::Event>| {
        windows.frame(events, vec![], |ui| {
            Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
            ui.ctx().show_viewport_immediate(other, ViewportBuilder::default(), |other_ui, _| {
                Slot { common: Common::new(), seen: &seen, mark: DropMark::Into(SLOT) }.id_salt("slot").show_at(other_ui, SLOT);
            });
        });
    };
    let over = Pos2::new(350.0, 135.0);
    let from = CHIP.center();
    for _ in 0..2 {
        frame(vec![]);
    }
    frame(vec![moved(from)]);
    frame(vec![press(from)]);
    let drag = |frame: &dyn Fn(Vec<egui::Event>)| {
        for to in [from + Vec2::new(30.0, 0.0), from + Vec2::new(100.0, 0.0), over] {
            frame(vec![moved(to)]);
        }
        frame(vec![]);
        frame(vec![release(over)]);
    };
    drag(&frame);
    // The other window takes the drop in this frame; the next drag starts in the frame after it.
    frame(vec![moved(from), press(from)]);
    drag(&frame);
    for _ in 0..3 {
        frame(vec![]);
    }
    let seen = seen.borrow();
    assert_eq!(seen.dropped, vec![(7, DropOperation::Move), (7, DropOperation::Move)], "both drags dropped on the other window's target");
    let ops: Vec<_> = seen.ended.iter().map(|(op, _)| *op).collect();
    assert_eq!(ops, vec![Some(DropOperation::Move), Some(DropOperation::Move)], "the source saw each drag's operation once");
}

/// A drag from a child window starts in the frame after the root window's target took the last drop, with the child
/// shown before the root's target.
#[trial]
fn a_drag_starts_after_the_root_took_the_last_drop_with_the_source_child_shown_first() {
    let seen = RefCell::new(Seen::default());
    let windows = Windows::new();
    let other = ViewportId::from_hash_of("other");
    let at = |min: Pos2, size: Vec2| ViewportInfo { inner_rect: Some(Rect::from_min_size(min, size)), ..ViewportInfo::default() };
    windows.root_info(at(Pos2::ZERO, Vec2::new(800.0, 600.0)));
    windows.child_info(at(Pos2::new(100.0, 100.0), Vec2::new(400.0, 300.0)));
    let frame = |events: Vec<egui::Event>| {
        windows.frame(vec![], events, |ui| {
            ui.ctx().show_viewport_immediate(other, ViewportBuilder::default(), |other_ui, _| {
                Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(other_ui, CHIP);
            });
            Slot { common: Common::new(), seen: &seen, mark: DropMark::Into(SLOT) }.id_salt("slot").show_at(ui, SLOT);
        });
    };
    let over = SLOT.center() - Vec2::new(100.0, 100.0);
    let from = CHIP.center();
    for _ in 0..2 {
        frame(vec![]);
    }
    frame(vec![moved(from)]);
    frame(vec![press(from)]);
    let drag = |frame: &dyn Fn(Vec<egui::Event>)| {
        for to in [from + Vec2::new(30.0, 0.0), from + Vec2::new(100.0, 0.0), over] {
            frame(vec![moved(to)]);
        }
        frame(vec![]);
        frame(vec![release(over)]);
    };
    drag(&frame);
    // The root takes the drop after the child's end hook; the next drag starts in the frame after it.
    frame(vec![moved(from), press(from)]);
    drag(&frame);
    for _ in 0..3 {
        frame(vec![]);
    }
    let seen = seen.borrow();
    assert_eq!(seen.dropped, vec![(7, DropOperation::Move), (7, DropOperation::Move)], "both drags dropped on the root window's target");
    let ops: Vec<_> = seen.ended.iter().map(|(op, _)| *op).collect();
    assert_eq!(ops, vec![Some(DropOperation::Move), Some(DropOperation::Move)], "the source saw each drag's operation once");
}

/// A release over a target in another window holds the session for that window's pass; when the target is gone by
/// then and the pointer has moved on, the source still reads the end at the point the button went up.
#[trial]
fn a_drag_held_for_another_windows_target_that_does_not_take_it_ends_at_the_release_point() {
    let seen = RefCell::new(Seen::default());
    let slot_shown = Cell::new(true);
    let windows = Windows::new();
    let other = ViewportId::from_hash_of("other");
    let at = |min: Pos2, size: Vec2| ViewportInfo { inner_rect: Some(Rect::from_min_size(min, size)), ..ViewportInfo::default() };
    windows.root_info(at(Pos2::ZERO, Vec2::new(800.0, 600.0)));
    windows.child_info(at(Pos2::new(100.0, 100.0), Vec2::new(400.0, 300.0)));
    let frame = |events: Vec<egui::Event>| {
        windows.frame(events, vec![], |ui| {
            Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
            ui.ctx().show_viewport_immediate(other, ViewportBuilder::default(), |other_ui, _| {
                if slot_shown.get() {
                    Slot { common: Common::new(), seen: &seen, mark: DropMark::Into(SLOT) }.id_salt("slot").show_at(other_ui, SLOT);
                }
            });
        });
    };
    let over = Pos2::new(350.0, 135.0);
    let from = CHIP.center();
    for _ in 0..2 {
        frame(vec![]);
    }
    frame(vec![moved(from)]);
    frame(vec![press(from)]);
    for to in [from + Vec2::new(30.0, 0.0), from + Vec2::new(100.0, 0.0), over] {
        frame(vec![moved(to)]);
    }
    frame(vec![]);
    frame(vec![release(over)]);
    slot_shown.set(false);
    let away = Pos2::new(600.0, 500.0);
    frame(vec![moved(away)]);
    for _ in 0..3 {
        frame(vec![moved(away + Vec2::new(10.0, 10.0))]);
    }
    let seen = seen.borrow();
    assert!(seen.dropped.is_empty(), "the target was gone before it could take the drop");
    assert_eq!(seen.ended.len(), 1, "the source saw the end once: {:?}", seen.ended);
    let (op, at) = seen.ended[0];
    assert_eq!(op, None, "no taker means no operation");
    assert!((at - over).length() < 0.5, "the end is where the button went up, not where the pointer moved on: {at:?}");
}

/// The chip in the root window and the slot in a child window at (100, 100), and a pointer dragged from the chip to
/// `over` with the button still down.
fn cross_window_drag(windows: &Windows, seen: &RefCell<Seen>, over: Pos2) -> impl Fn(Vec<egui::Event>) {
    let other = ViewportId::from_hash_of("other");
    let at = |min: Pos2, size: Vec2| ViewportInfo { inner_rect: Some(Rect::from_min_size(min, size)), ..ViewportInfo::default() };
    windows.root_info(at(Pos2::ZERO, Vec2::new(800.0, 600.0)));
    windows.child_info(at(Pos2::new(100.0, 100.0), Vec2::new(400.0, 300.0)));
    let frame = move |events: Vec<egui::Event>| {
        windows.frame(events, vec![], |ui| {
            Chip { common: Common::new(), seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
            ui.ctx().show_viewport_immediate(other, ViewportBuilder::default(), |other_ui, _| {
                Slot { common: Common::new(), seen, mark: DropMark::Into(SLOT) }.id_salt("slot").show_at(other_ui, SLOT);
            });
        });
    };
    let from = CHIP.center();
    for _ in 0..2 {
        frame(vec![]);
    }
    frame(vec![moved(from)]);
    frame(vec![press(from)]);
    for to in [from + Vec2::new(30.0, 0.0), from + Vec2::new(100.0, 0.0), over] {
        frame(vec![moved(to)]);
    }
    frame(vec![]);
    frame
}

/// A drop on another window's target does what the keys held at the release pick: a key pressed before that window's
/// pass delivers the drop does not change the operation.
#[trial]
fn a_drop_in_another_window_takes_the_keys_held_at_the_release() {
    let seen = RefCell::new(Seen::default());
    let windows = Windows::new();
    let over = Pos2::new(350.0, 135.0);
    let frame = cross_window_drag(&windows, &seen, over);
    frame(vec![release(over)]);
    windows.child_modifiers(egui::Modifiers::ALT);
    for _ in 0..3 {
        frame(vec![]);
    }
    let seen = seen.borrow();
    assert_eq!(seen.dropped, vec![(7, DropOperation::Move)], "the drop moves, as no key was held at the release");
}

/// A drop in another window uses the drag button's release position and modifiers when another button also goes up.
#[trial]
fn a_drop_in_another_window_uses_the_drag_buttons_release() {
    let over = Pos2::new(350.0, 135.0);
    for other_at in [over, Pos2::new(450.0, 135.0)] {
        let seen = RefCell::new(Seen::default());
        let windows = Windows::new();
        let frame = cross_window_drag(&windows, &seen, over);
        let other = egui::PointerButton::Extra1;
        frame(vec![egui::Event::PointerButton { pos: over, button: other, pressed: true, modifiers: egui::Modifiers::NONE }]);
        frame(vec![release(over), egui::Event::PointerButton { pos: other_at, button: other, pressed: false, modifiers: egui::Modifiers::ALT }]);
        for _ in 0..3 {
            frame(vec![]);
        }
        let seen = seen.borrow();
        assert_eq!(seen.dropped, vec![(7, DropOperation::Move)], "the drag button went up over the target without modifiers");
        assert_eq!(seen.ended.len(), 1, "the source saw the end once: {:?}", seen.ended);
        let (_, at) = seen.ended[0];
        assert!((at - over).length() < 0.5, "the drop is where the drag button went up: {at:?}");
    }
}

/// A synthesized release uses the system pointer, and a native release uses its event's position.
#[trial]
fn a_drop_in_another_window_locates_native_and_synthesized_releases() {
    let over = Pos2::new(350.0, 135.0);
    let away = Pos2::new(450.0, 135.0);
    for native in [false, true] {
        let seen = RefCell::new(Seen::default());
        let system = Arc::new(FakeSystem::new());
        system.set_buttons_held(Some(craft_ui::testing::windows::HeldButtons::PRIMARY));
        system.set_pointer(Some([over.x, over.y]));
        let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
        let frame = cross_window_drag(&windows, &seen, over);
        frame(vec![moved(away)]);
        let desktop = if native { over + Vec2::new(20.0, 0.0) } else { over };
        system.set_pointer(Some([desktop.x, desktop.y]));
        system.set_buttons_held(Some(craft_ui::testing::windows::HeldButtons::NONE));
        frame(if native { vec![release(over)] } else { vec![] });
        system.set_pointer(Some([away.x, away.y]));
        for _ in 0..3 {
            frame(vec![]);
        }
        let seen = seen.borrow();
        assert_eq!(seen.dropped, vec![(7, DropOperation::Move)], "the release over the target drops once (native: {native})");
        assert_eq!(seen.ended.len(), 1, "the source saw the end once: {:?}", seen.ended);
        let (_, at) = seen.ended[0];
        assert!((at - over).length() < 0.5, "the drop is where the button went up (native: {native}): {at:?}");
    }
}

/// A chip in a child window at (100, 100) of the desktop, dragged from its place in the window by `held` with the button
/// still down: the frame's events are the child's. `root` shows what the root window holds before the child, `inside` what
/// the child holds, and `after` what the root holds after the child.
fn drag_from_child<'a>(
    windows: &'a Windows,
    chip: &'a RefCell<Seen>,
    held: Pos2,
    [root, inside, after]: [&'a dyn Fn(&mut Ui); 3],
) -> impl Fn(Vec<egui::Event>) + 'a {
    let at = |min: Pos2, size: Vec2| ViewportInfo { inner_rect: Some(Rect::from_min_size(min, size)), ..ViewportInfo::default() };
    windows.root_info(at(Pos2::ZERO, Vec2::new(800.0, 600.0)));
    windows.child_info(at(Pos2::new(100.0, 100.0), Vec2::new(400.0, 300.0)));
    let frame = move |events: Vec<egui::Event>| {
        windows.frame(vec![], events, |ui| {
            root(ui);
            ui.ctx().show_viewport_immediate(ViewportId::from_hash_of("other"), ViewportBuilder::default(), |other_ui, _| {
                Chip { common: Common::new(), seen: chip, preview: DragPreview::None }.id_salt("chip").show_at(other_ui, CHIP);
                inside(other_ui);
            });
            after(ui);
        });
    };
    let from = CHIP.center();
    frame(vec![]);
    frame(vec![]);
    frame(vec![moved(from)]);
    frame(vec![press(from)]);
    frame(vec![moved(from + Vec2::new(30.0, 0.0))]);
    frame(vec![moved(held)]);
    frame(vec![]);
    frame
}

/// A release the window system never reported ends a drag with the keys held then: with Alt down the drop copies, in the
/// drag's own window and in another one, also once Alt goes up before the drop is delivered.
#[trial]
fn a_drop_after_a_lost_release_takes_the_held_keys() {
    use craft_ui::testing::windows::HeldButtons;
    for same_window in [true, false] {
        let seen = RefCell::new(Seen::default());
        let system = Arc::new(FakeSystem::new());
        system.set_buttons_held(Some(HeldButtons::PRIMARY));
        let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
        let slot = |ui: &mut Ui| {
            Slot { common: Common::new(), seen: &seen, mark: DropMark::Into(SLOT) }.id_salt("slot").show_at(ui, SLOT);
        };
        let nothing = |_: &mut Ui| {};
        // The child window's corner is at (100, 100).
        let corner = Vec2::splat(100.0);
        let (over, desktop) = if same_window { (SLOT.center(), SLOT.center() + corner) } else { (SLOT.center() - corner, SLOT.center()) };
        system.set_pointer(Some([desktop.x, desktop.y]));
        let shown: [&dyn Fn(&mut Ui); 3] = if same_window { [&nothing, &slot, &nothing] } else { [&slot, &nothing, &nothing] };
        let frame = drag_from_child(&windows, &seen, over, shown);
        windows.child_modifiers(egui::Modifiers::ALT);
        frame(vec![]);
        system.set_buttons_held(Some(HeldButtons::NONE));
        frame(vec![]);
        windows.child_modifiers(egui::Modifiers::NONE);
        for _ in 0..4 {
            frame(vec![]);
        }
        assert_eq!(seen.borrow().dropped, vec![(7, DropOperation::Copy)], "Alt was down at the release (same window: {same_window})");
    }
}

/// A pointer that crosses from one target of another window to a smaller one on it and lets go there in one frame drops on
/// the smaller one, whether that window shows its targets before or after the source's window. The other window last found
/// its target at the place before, where only the larger one lies.
#[trial]
fn a_drop_in_another_window_lands_on_the_target_the_pointer_just_reached() {
    let small = Rect::from_min_size(SLOT.min, Vec2::new(30.0, 50.0));
    for source_first in [false, true] {
        let (chip, large_seen, small_seen) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()), RefCell::new(Seen::default()));
        let windows = Windows::new();
        let slots = |ui: &mut Ui| {
            Slot { common: Common::new(), seen: &large_seen, mark: DropMark::Into(SLOT) }.id_salt("large").show_at(ui, SLOT);
            Slot { common: Common::new(), seen: &small_seen, mark: DropMark::Into(small) }.id_salt("small").show_at(ui, small);
        };
        let nothing = |_: &mut Ui| {};
        let corner = Vec2::splat(100.0);
        let shown: [&dyn Fn(&mut Ui); 3] = if source_first { [&nothing, &nothing, &slots] } else { [&slots, &nothing, &nothing] };
        let frame = drag_from_child(&windows, &chip, SLOT.max - Vec2::splat(10.0) - corner, shown);
        let over = small.center() - corner;
        frame(vec![moved(over), release(over)]);
        for _ in 0..5 {
            frame(vec![]);
        }
        assert!(large_seen.borrow().dropped.is_empty(), "the larger target is not the one under the release (source first: {source_first})");
        assert_eq!(small_seen.borrow().dropped, vec![(7, DropOperation::Move)], "the smaller one takes it (source first: {source_first})");
        let ops: Vec<_> = chip.borrow().ended.iter().map(|(op, _)| *op).collect();
        assert_eq!(ops, vec![Some(DropOperation::Move)], "the source saw the drop once (source first: {source_first})");
    }
}

/// A target of another window that is shown after the source's window takes a drop let go as the pointer leaves a target
/// shown before it: the source waits until the other window has found the target under the release.
#[trial]
fn a_drop_in_another_window_waits_for_a_target_shown_after_the_source() {
    let left = Rect::from_min_size(Pos2::new(200.0, 10.0), Vec2::new(60.0, 50.0));
    let right = Rect::from_min_size(Pos2::new(280.0, 10.0), Vec2::new(60.0, 50.0));
    let (chip, left_seen, right_seen) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()), RefCell::new(Seen::default()));
    let windows = Windows::new();
    let before = |ui: &mut Ui| {
        Slot { common: Common::new(), seen: &left_seen, mark: DropMark::Into(left) }.id_salt("left").show_at(ui, left);
    };
    let after = |ui: &mut Ui| {
        Slot { common: Common::new(), seen: &right_seen, mark: DropMark::Into(right) }.id_salt("right").show_at(ui, right);
    };
    let nothing = |_: &mut Ui| {};
    let corner = Vec2::splat(100.0);
    let frame = drag_from_child(&windows, &chip, left.center() - corner, [&before, &nothing, &after]);
    let over = right.center() - corner;
    frame(vec![moved(over), release(over)]);
    for _ in 0..5 {
        frame(vec![]);
    }
    assert!(left_seen.borrow().dropped.is_empty(), "the target the pointer left takes nothing");
    assert_eq!(right_seen.borrow().dropped, vec![(7, DropOperation::Move)], "the target under the release takes the drop");
    let ops: Vec<_> = chip.borrow().ended.iter().map(|(op, _)| *op).collect();
    assert_eq!(ops, vec![Some(DropOperation::Move)], "the source saw the drop once");
}

/// A target in a settled memoized view takes the drop let go on it as the pointer comes from a larger target below it,
/// though the pointer has moved off the view by the time its window finds it.
#[trial]
fn a_drop_reaches_a_memoized_target_that_the_pointer_just_reached() {
    IN_VIEW.with(|seen| *seen.borrow_mut() = Seen::default());
    let (chip, large_seen) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
    let large = Rect::from_min_size(SLOT.min, Vec2::new(300.0, 100.0));
    let windows = Windows::new();
    let slots = |ui: &mut Ui| {
        Slot { common: Common::new(), seen: &large_seen, mark: DropMark::Into(large) }.id_salt("large").show_at(ui, large);
        in_region(ui, SLOT, |ui| {
            let _ = MemoView::new("slot view", SlotView {}, slot_view).show(ui);
        });
    };
    let nothing = |_: &mut Ui| {};
    let corner = Vec2::splat(100.0);
    let frame = drag_from_child(&windows, &chip, large.max - Vec2::splat(10.0) - corner, [&slots, &nothing, &nothing]);
    let over = SLOT.center() - corner;
    frame(vec![moved(over), release(over)]);
    for _ in 0..5 {
        frame(vec![moved(CHIP.center())]);
    }
    assert!(large_seen.borrow().dropped.is_empty(), "the larger target is not the one under the release");
    IN_VIEW.with(|seen| assert_eq!(seen.borrow().dropped, vec![(7, DropOperation::Move)], "the slot in the view takes the drop"));
}

/// A drag that starts while the last drop still waits for its target in another window runs once that drop is taken: both
/// drops land, and an Escape before the first one lands cancels the new drag only.
#[trial]
fn a_drag_starts_while_the_last_drop_waits_for_its_target() {
    for escape in [false, true] {
        let seen = RefCell::new(Seen::default());
        let windows = Windows::new();
        let over = Pos2::new(350.0, 135.0);
        let frame = cross_window_drag(&windows, &seen, over);
        let from = CHIP.center();
        let near = over + Vec2::new(4.0, 0.0);
        // The pointer still moves as the button goes up, so the other window looks for the target once more.
        frame(vec![moved(near), release(near)]);
        frame(vec![moved(from), press(from)]);
        frame(vec![moved(from + Vec2::new(30.0, 0.0))]);
        if escape {
            frame(vec![craft_ui::testing::input::key_press(egui::Key::Escape, egui::Modifiers::NONE)]);
        }
        frame(vec![moved(over)]);
        frame(vec![]);
        frame(vec![release(over)]);
        for _ in 0..5 {
            frame(vec![]);
        }
        let drops = if escape { 1 } else { 2 };
        let seen = seen.borrow();
        assert_eq!(seen.dropped, vec![(7, DropOperation::Move); drops], "the drops that were not cancelled land (escape: {escape})");
        assert_eq!(seen.ended.len(), drops, "the source reads each of their ends once (escape: {escape}): {:?}", seen.ended);
        assert_eq!(seen.cancelled.len(), 2 - drops, "Escape ends the new drag's press (escape: {escape})");
    }
}

/// A drag that starts and ends while the last drop still waits for its target drops where its button went up, with the keys
/// held then, though the pointer moves on and the keys change before it runs.
#[trial]
fn a_short_drag_while_the_last_drop_waits_keeps_its_release() {
    let (seen, near_seen) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
    let windows = Windows::new();
    let near = Rect::from_min_size(Pos2::new(70.0, 10.0), Vec2::new(60.0, 30.0));
    let at = |min: Pos2, size: Vec2| ViewportInfo { inner_rect: Some(Rect::from_min_size(min, size)), ..ViewportInfo::default() };
    windows.root_info(at(Pos2::ZERO, Vec2::new(800.0, 600.0)));
    windows.child_info(at(Pos2::new(100.0, 100.0), Vec2::new(400.0, 300.0)));
    let frame = |events: Vec<egui::Event>| {
        windows.frame(events, vec![], |ui| {
            Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
            Slot { common: Common::new(), seen: &near_seen, mark: DropMark::Into(near) }.id_salt("near").show_at(ui, near);
            ui.ctx().show_viewport_immediate(ViewportId::from_hash_of("other"), ViewportBuilder::default(), |other_ui, _| {
                Slot { common: Common::new(), seen: &seen, mark: DropMark::Into(SLOT) }.id_salt("slot").show_at(other_ui, SLOT);
            });
        });
    };
    let (from, over) = (CHIP.center(), Pos2::new(350.0, 135.0));
    frame(vec![]);
    frame(vec![]);
    frame(vec![moved(from)]);
    frame(vec![press(from)]);
    for to in [from + Vec2::new(30.0, 0.0), over] {
        frame(vec![moved(to)]);
    }
    frame(vec![]);
    let beside = over + Vec2::new(4.0, 0.0);
    // The pointer still moves as the button goes up, so the other window looks for the target once more.
    frame(vec![moved(beside), release(beside)]);
    frame(vec![moved(from), press(from)]);
    let to = near.center();
    let up = egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::ALT };
    frame(vec![moved(to), up]);
    for _ in 0..5 {
        frame(vec![moved(Pos2::new(600.0, 500.0))]);
    }
    assert_eq!(seen.borrow().dropped, vec![(7, DropOperation::Move)], "the first drop lands in the other window");
    assert_eq!(near_seen.borrow().dropped, vec![(7, DropOperation::Copy)], "the second one lands where it was let go, with Alt");
    let ends: Vec<_> = seen.borrow().ended.iter().map(|(op, _)| *op).collect();
    assert_eq!(ends, vec![Some(DropOperation::Move), Some(DropOperation::Copy)], "the source reads both ends");
}

/// A slot of the root window beside its chip.
const NEAR: Rect = Rect { min: Pos2::new(70.0, 10.0), max: Pos2::new(130.0, 40.0) };

/// The facts of a window whose content lies at `rect` on the desktop.
fn window_at(rect: Rect, focused: bool) -> ViewportInfo {
    ViewportInfo { inner_rect: Some(rect), focused: Some(focused), ..ViewportInfo::default() }
}

/// The root window at the desktop's corner with the chip and the slot `NEAR`, and a child window at `child`, in front of
/// it, with a slot. The chip was dropped on the child's slot, and as that drop still waited it was dragged again and let
/// go at `to`.
fn let_go_while_a_drop_waits<'a>(
    windows: &'a Windows,
    seen: &'a RefCell<Seen>,
    near_seen: &'a RefCell<Seen>,
    child: Rect,
    to: Pos2,
) -> impl Fn(Vec<egui::Event>) + 'a {
    windows.root_info(window_at(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0)), false));
    windows.child_info(window_at(child, true));
    let frame = move |events: Vec<egui::Event>| {
        windows.frame(events, vec![], |ui| {
            Chip { common: Common::new(), seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
            Slot { common: Common::new(), seen: near_seen, mark: DropMark::Into(NEAR) }.id_salt("near").show_at(ui, NEAR);
            ui.ctx().show_viewport_immediate(ViewportId::from_hash_of("other"), ViewportBuilder::default(), |other_ui, _| {
                Slot { common: Common::new(), seen, mark: DropMark::Into(SLOT) }.id_salt("slot").show_at(other_ui, SLOT);
            });
        });
    };
    let (from, over) = (CHIP.center(), child.min + SLOT.center().to_vec2());
    let beside = over + Vec2::new(4.0, 0.0);
    for events in [vec![], vec![], vec![moved(from)], vec![press(from)], vec![moved(from + Vec2::new(30.0, 0.0))], vec![moved(over)], vec![]] {
        frame(events);
    }
    // The pointer still moves as the button goes up, so the other window looks for the target once more.
    frame(vec![moved(beside), release(beside)]);
    frame(vec![moved(from), press(from)]);
    frame(vec![moved(to), release(to)]);
    frame
}

/// A drag for the front window that was let go while the last drop still waited is judged by the window that lay in front
/// at its release: its own window's slot takes the drop though the window moves, another one comes to the front there or
/// takes the focus, or Escape goes down before the drag runs, and a slot that lay behind another window takes nothing
/// though that window leaves.
#[trial]
fn a_drop_for_the_front_window_that_waited_keeps_the_window_it_was_released_over() {
    let size = Vec2::new(400.0, 300.0);
    let beside = Rect::from_min_size(Pos2::new(100.0, 100.0), size);
    let over_near = Rect::from_min_size(Pos2::new(60.0, 0.0), size);
    let away = Rect::from_min_size(Pos2::new(900.0, 0.0), size);
    let home = Pos2::ZERO;
    let escape = craft_ui::testing::input::key_press(egui::Key::Escape, egui::Modifiers::NONE);
    let cases = [
        ("nothing changes", beside, home, beside, vec![], true),
        ("the source window moves under the other one", beside, Pos2::new(60.0, 100.0), beside, vec![], true),
        ("the other window comes in front", beside, home, over_near, vec![], true),
        ("the source window loses the focus", beside, home, over_near, vec![egui::Event::WindowFocused(false)], true),
        ("Escape goes down", beside, home, beside, vec![escape], true),
        ("the window in front leaves", over_near, home, away, vec![], false),
    ];
    for (case, child, root_then, child_then, events, lands) in cases {
        let (seen, near_seen) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
        let windows = Windows::new();
        let to = NEAR.center();
        let frame = let_go_while_a_drop_waits(&windows, &seen, &near_seen, child, to);
        drag::front_window_only(&windows.ctx);
        let idle = || craft_ui::runtime::windows::WindowHost::of(&windows.ctx).injected_idle();
        assert!(!idle(), "input that let the second drag go is not done before its drop ({case})");
        // The second drag has not run yet.
        windows.root_info(window_at(Rect::from_min_size(root_then, Vec2::new(800.0, 600.0)), false));
        windows.child_info(window_at(child_then, true));
        frame(events);
        for _ in 0..6 {
            frame(vec![]);
        }
        assert!(idle(), "the input is done after the drop ({case})");
        assert_eq!(seen.borrow().dropped, vec![(7, DropOperation::Move)], "the first drop lands in the other window ({case})");
        let expected = if lands { vec![(7, DropOperation::Move)] } else { Vec::new() };
        assert_eq!(near_seen.borrow().dropped, expected, "the drops of the source window's slot ({case})");
        let seen = seen.borrow();
        let ops: Vec<_> = seen.ended.iter().map(|(op, _)| *op).collect();
        assert_eq!(ops, vec![Some(DropOperation::Move), lands.then_some(DropOperation::Move)], "the source reads both ends ({case})");
        assert!((seen.ended[1].1 - to).length() < 0.5, "the second end lies where the button went up ({case}): {:?}", seen.ended[1].1);
    }
}

/// A drag that was let go while the last drop still waited drops in the window its button went up over, though the pointer
/// moves on to the other window's slot, or away from it, and the source window moves before the drag runs.
#[trial]
fn a_drop_that_waited_lands_in_the_window_the_button_went_up_over() {
    let child = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(400.0, 300.0));
    let slot = child.min + SLOT.center().to_vec2();
    for (to, then, in_child, near) in [(slot, Pos2::new(600.0, 500.0), 2, 0), (NEAR.center(), slot, 1, 1)] {
        let (seen, near_seen) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
        let system = Arc::new(FakeSystem::new());
        system.set_pointer(Some([slot.x, slot.y]));
        let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
        let frame = let_go_while_a_drop_waits(&windows, &seen, &near_seen, child, to);
        system.set_pointer(Some([then.x, then.y]));
        let corner = Vec2::new(60.0, 0.0);
        windows.root_info(window_at(Rect::from_min_size(corner.to_pos2(), Vec2::new(800.0, 600.0)), false));
        for _ in 0..7 {
            frame(vec![moved(then - corner)]);
        }
        assert_eq!(seen.borrow().dropped, vec![(7, DropOperation::Move); in_child], "the drops of the other window's slot, let go at {to:?}");
        assert_eq!(near_seen.borrow().dropped, vec![(7, DropOperation::Move); near], "the drops of the source window's slot, let go at {to:?}");
        assert_eq!(seen.borrow().ended.len(), 2, "the source reads both ends, let go at {to:?}");
    }
}

/// A drag that was let go while the last drop still waited lands on a target of another window that is shown after the
/// source's window: the source waits until that window has looked for the target.
#[trial]
fn a_drop_that_waited_lands_on_a_target_shown_after_the_source() {
    let (chip, slot_seen) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
    let windows = Windows::new();
    let slot = |ui: &mut Ui| {
        Slot { common: Common::new(), seen: &slot_seen, mark: DropMark::Into(SLOT) }.id_salt("slot").show_at(ui, SLOT);
    };
    let nothing = |_: &mut Ui| {};
    // The child window's corner is at (100, 100).
    let over = SLOT.center() - Vec2::splat(100.0);
    let frame = drag_from_child(&windows, &chip, over, [&nothing, &nothing, &slot]);
    let (from, beside) = (CHIP.center(), over + Vec2::new(4.0, 0.0));
    // The pointer still moves as the button goes up, so the root window looks for the target once more.
    frame(vec![moved(beside), release(beside)]);
    frame(vec![moved(from), press(from)]);
    frame(vec![moved(beside), release(beside)]);
    for _ in 0..7 {
        frame(vec![]);
    }
    assert_eq!(slot_seen.borrow().dropped, vec![(7, DropOperation::Move); 2], "both drops land");
    let ops: Vec<_> = chip.borrow().ended.iter().map(|(op, _)| *op).collect();
    assert_eq!(ops, vec![Some(DropOperation::Move); 2], "the source reads both ends");
}

/// A drag that was let go over the main window's slot while the last drop still waited lands there though its own window
/// closes before the drag runs, or as it does: no pass of that window is left to resolve the release. The main window asks
/// for the frames the drop needs, and reads both ends where the button went up.
#[trial]
fn a_drop_that_waited_lands_though_its_window_closes() {
    let (chip, slot_seen) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
    let ends = RefCell::new(Vec::new());
    for shown_for in 0..3 {
        ends.borrow_mut().clear();
        *chip.borrow_mut() = Seen::default();
        *slot_seen.borrow_mut() = Seen::default();
        let windows = Windows::new();
        windows.root_info(window_at(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0)), false));
        windows.child_info(window_at(Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(400.0, 300.0)), true));
        let open = Cell::new(true);
        let frame = |events: Vec<egui::Event>| {
            windows.frame(vec![], events, |ui| {
                if open.get() {
                    ui.ctx().show_viewport_immediate(ViewportId::from_hash_of("other"), ViewportBuilder::default(), |other_ui, _| {
                        Chip { common: Common::new(), seen: &chip, preview: DragPreview::None }.id_salt("chip").show_at(other_ui, CHIP);
                    });
                }
                Slot { common: Common::new(), seen: &slot_seen, mark: DropMark::Into(SLOT) }.id_salt("slot").show_at(ui, SLOT);
                ends.borrow_mut().extend(drag::ended_with::<Payload>(ui.ctx(), ui.layer_id()).map(|end| (end.op, end.at)));
            })
        };
        let (from, over) = (CHIP.center(), SLOT.center() - Vec2::splat(100.0));
        let beside = over + Vec2::new(4.0, 0.0);
        for events in [vec![], vec![], vec![moved(from)], vec![press(from)], vec![moved(from + Vec2::new(30.0, 0.0))], vec![moved(over)], vec![]] {
            frame(events);
        }
        // The pointer still moves as the button goes up, so the root window looks for the target once more.
        frame(vec![moved(beside), release(beside)]);
        frame(vec![moved(from), press(from)]);
        frame(vec![moved(beside), release(beside)]);
        for _ in 0..shown_for {
            frame(vec![]);
        }
        open.set(false);
        for _ in 0..7 {
            frame(vec![]);
        }
        assert_eq!(slot_seen.borrow().dropped, vec![(7, DropOperation::Move); 2], "both drops land (shown for {shown_for} more frames)");
        assert!(drag::active::<Payload>(&windows.ctx).is_none(), "no drag is left (shown for {shown_for} more frames)");
        let ends = ends.borrow();
        let ops: Vec<_> = ends.iter().map(|(op, _)| *op).collect();
        assert_eq!(ops, vec![Some(DropOperation::Move); 2], "the main window reads both ends (shown for {shown_for} more frames)");
        // The release on the desktop, where the main window's corner lies at the origin.
        let released = beside + Vec2::splat(100.0);
        let off = ends.iter().map(|(_, at)| (*at - released).length()).fold(0.0, f32::max);
        assert!(off < 0.5, "each end lies where the button went up (shown for {shown_for} more frames): {ends:?}");
    }
}

/// A drop on a window-wide target of the main window, released beside that window's content, ends where the button went
/// up, also when the drag's own window closed before the drop was taken.
#[trial]
fn a_window_wide_drop_beside_the_content_ends_where_the_button_went_up() {
    for closes in [false, true] {
        let (chip, caught) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
        let ends = RefCell::new(Vec::new());
        let windows = Windows::new();
        windows.root_info(window_at(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0)), false));
        let child = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(400.0, 300.0));
        windows.child_info(window_at(child, true));
        let open = Cell::new(true);
        let frame = |events: Vec<egui::Event>| {
            windows.frame(vec![], events, |ui| {
                if open.get() {
                    ui.ctx().show_viewport_immediate(ViewportId::from_hash_of("other"), ViewportBuilder::default(), |other_ui, _| {
                        Chip { common: Common::new(), seen: &chip, preview: DragPreview::None }.id_salt("chip").show_at(other_ui, CHIP);
                    });
                }
                Catch { common: Common::new(), seen: &caught }.id_salt("catch").show_at(ui, SLOT);
                ends.borrow_mut().extend(drag::ended_with::<Payload>(ui.ctx(), ui.layer_id()).map(|end| (end.op, end.at)));
            })
        };
        // On the desktop, right of both windows, and the same point in the child window.
        let released = Pos2::new(850.0, 240.0);
        let (from, to) = (CHIP.center(), released - child.min.to_vec2());
        for events in [vec![], vec![], vec![moved(from)], vec![press(from)], vec![moved(from + Vec2::new(30.0, 0.0))], vec![moved(to)], vec![]] {
            frame(events);
        }
        frame(vec![release(to)]);
        // The second drag is let go while the first drop waits, so its end outlives the window.
        frame(vec![moved(from), press(from)]);
        frame(vec![moved(to), release(to)]);
        open.set(!closes);
        for _ in 0..7 {
            frame(vec![]);
        }
        assert_eq!(caught.borrow().caught, 2, "the main window takes both drops (closes: {closes})");
        let ends = ends.borrow();
        let ops: Vec<_> = ends.iter().map(|(op, _)| op.is_some()).collect();
        assert_eq!(ops, vec![true; 2], "the main window reads both ends (closes: {closes})");
        let off = ends.iter().map(|(_, at)| (*at - released).length()).fold(0.0, f32::max);
        assert!(off < 0.5, "each end lies where the button went up (closes: {closes}): {ends:?}");
    }
}

/// A third drag that starts while the second one, let go already, still waits for the first drop waits behind it, and both
/// land in turn. The first drop waits longest for a target that left. Escape cancels only the third drag.
#[trial]
fn a_drag_starts_while_another_one_waits_for_the_last_drop() {
    for escapes in [false, true] {
        let (seen, near_seen) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
        let windows = Windows::new();
        windows.root_info(window_at(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0)), false));
        windows.child_info(window_at(Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(400.0, 300.0)), true));
        let slot_shows = Cell::new(true);
        // Code outside a component starts the drag of `payload`.
        let frame = |events: Vec<egui::Event>, payload: Option<u32>| {
            windows.frame(events, vec![], |ui| {
                if let Some(payload) = payload {
                    let env = Env::of(ui);
                    let source = egui::Id::unique(("outside", payload));
                    drag::start(ui.ctx(), source, &env.view(), Arc::new(Payload(payload)), Vec::new(), DragPreview::None);
                }
                Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
                Slot { common: Common::new(), seen: &near_seen, mark: DropMark::Into(NEAR) }.id_salt("near").show_at(ui, NEAR);
                ui.ctx().show_viewport_immediate(ViewportId::from_hash_of("other"), ViewportBuilder::default(), |other_ui, _| {
                    if slot_shows.get() {
                        Slot { common: Common::new(), seen: &seen, mark: DropMark::Into(SLOT) }.id_salt("slot").show_at(other_ui, SLOT);
                    }
                });
            });
        };
        let (from, over) = (CHIP.center(), Pos2::new(100.0, 100.0) + SLOT.center().to_vec2());
        let (outside, to) = (Pos2::new(20.0, 200.0), NEAR.center());
        for events in [vec![], vec![], vec![moved(from)], vec![press(from)], vec![moved(from + Vec2::new(30.0, 0.0))], vec![moved(over)], vec![]] {
            frame(events, None);
        }
        frame(vec![release(over)], None);
        slot_shows.set(false);
        frame(vec![moved(outside), press(outside)], Some(8));
        frame(vec![moved(to), release(to)], None);
        frame(vec![moved(outside), press(outside)], Some(9));
        let running = drag::active::<Payload>(&windows.ctx).map(|payload| payload.0);
        assert_ne!(running, Some(8), "the second drag still waited (escapes: {escapes})");
        assert_eq!(drag::started(&windows.ctx), 3, "the third drag starts (escapes: {escapes})");
        frame(vec![moved(to)], None);
        let escape = craft_ui::testing::input::key_press(egui::Key::Escape, egui::Modifiers::NONE);
        frame(if escapes { vec![escape] } else { vec![release(to)] }, None);
        for _ in 0..9 {
            frame(vec![], None);
        }
        assert_eq!(seen.borrow().dropped.len(), 0, "the first drop has no target left (escapes: {escapes})");
        let mut next = vec![(8, DropOperation::Move), (9, DropOperation::Move)];
        next.truncate(if escapes { 1 } else { 2 });
        assert_eq!(near_seen.borrow().dropped, next, "the next ones land in the source window, in order (escapes: {escapes})");
        assert!(drag::active::<Payload>(&windows.ctx).is_none(), "no drag is left (escapes: {escapes})");
    }
}

/// A third drag that starts while the second one, let go before it ran, is on its way to its target waits in turn: all
/// three drops land.
#[trial]
fn a_drag_starts_while_a_drop_that_waited_is_on_its_way() {
    let (seen, near_seen) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
    let windows = Windows::new();
    let child = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(400.0, 300.0));
    let (from, to) = (Pos2::new(20.0, 200.0), NEAR.center());
    let frame = let_go_while_a_drop_waits(&windows, &seen, &near_seen, child, to);
    // Code outside a component starts the third drag in the first frame of the second one, before that one is resolved.
    windows.frame(vec![moved(from), press(from)], vec![], |ui| {
        let env = Env::of(ui);
        drag::start(ui.ctx(), egui::Id::unique("third"), &env.view(), Arc::new(Payload(8)), Vec::new(), DragPreview::None);
        Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
        Slot { common: Common::new(), seen: &near_seen, mark: DropMark::Into(NEAR) }.id_salt("near").show_at(ui, NEAR);
    });
    frame(vec![moved(to)]);
    frame(vec![release(to)]);
    for _ in 0..7 {
        frame(vec![]);
    }
    assert_eq!(seen.borrow().dropped, vec![(7, DropOperation::Move)], "the first drop lands in the other window");
    let next = vec![(7, DropOperation::Move), (8, DropOperation::Move)];
    assert_eq!(near_seen.borrow().dropped, next, "the next two land in the source window, in order");
    assert_eq!(seen.borrow().ended.len(), 2, "the chip reads the ends of its two drags once: {:?}", seen.borrow().ended);
}

/// A drop released over another window's target lands though the source window loses the focus before the delivery.
#[trial]
fn a_drop_lands_in_another_window_that_takes_the_focus_before_the_delivery() {
    let seen = RefCell::new(Seen::default());
    let windows = Windows::new();
    let over = Pos2::new(350.0, 135.0);
    let frame = cross_window_drag(&windows, &seen, over);
    frame(vec![release(over)]);
    frame(vec![egui::Event::WindowFocused(false)]);
    for _ in 0..4 {
        frame(vec![]);
    }
    assert_eq!(seen.borrow().dropped, vec![(7, DropOperation::Move)], "the target under the release takes the drop");
    assert_eq!(seen.borrow().ended.len(), 1, "the source reads the end once: {:?}", seen.borrow().ended);
}

/// A drop on another window's target lands though that window moves between the pass that finds the target and the one
/// that delivers, with the target still under the release.
#[trial]
fn a_drop_lands_in_another_window_that_moves_before_the_delivery() {
    let seen = RefCell::new(Seen::default());
    let windows = Windows::new();
    let over = Pos2::new(350.0, 135.0);
    let frame = cross_window_drag(&windows, &seen, over);
    let near = over + Vec2::new(4.0, 0.0);
    frame(vec![moved(near), release(near)]);
    for step in 1..6u8 {
        let min = Pos2::new(100.0 + f32::from(step), 100.0);
        windows.child_info(ViewportInfo { inner_rect: Some(Rect::from_min_size(min, Vec2::new(400.0, 300.0))), ..ViewportInfo::default() });
        frame(vec![]);
    }
    assert_eq!(seen.borrow().dropped, vec![(7, DropOperation::Move)], "the target under the release takes the drop");
}

/// A drag that starts and ends in another window before the source of the last drag runs again hides neither end, whether
/// it ends in the frame after the last one or in the same frame: each source reads its own end once.
#[trial]
fn a_short_drag_in_another_window_keeps_the_end_of_the_last_one() {
    for same_frame in [false, true] {
        let (first, second) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
        let windows = Windows::new();
        let at = |min: Pos2, size: Vec2| ViewportInfo { inner_rect: Some(Rect::from_min_size(min, size)), ..ViewportInfo::default() };
        windows.root_info(at(Pos2::ZERO, Vec2::new(800.0, 600.0)));
        windows.child_info(at(Pos2::new(1000.0, 100.0), Vec2::new(400.0, 300.0)));
        // The child window runs before the root window's chip. Its chip drags second where the first end is to be read in
        // the frame the second drag ends in, and first where both drags end in one frame.
        let (inside, outside) = if same_frame { (&first, &second) } else { (&second, &first) };
        let frame = |of_first: Vec<egui::Event>, of_second: Vec<egui::Event>| {
            let (root, child) = if same_frame { (of_second, of_first) } else { (of_first, of_second) };
            windows.frame(root, child, |ui| {
                ui.ctx().show_viewport_immediate(ViewportId::from_hash_of("other"), ViewportBuilder::default(), |other_ui, _| {
                    Chip { common: Common::new(), seen: inside, preview: DragPreview::None }.id_salt("inside").show_at(other_ui, CHIP);
                });
                Chip { common: Common::new(), seen: outside, preview: DragPreview::None }.id_salt("outside").show_at(ui, CHIP);
            });
        };
        let (from, over) = (CHIP.center(), SLOT.center());
        frame(vec![], vec![]);
        frame(vec![], vec![]);
        frame(vec![moved(from)], vec![]);
        frame(vec![press(from)], vec![]);
        frame(vec![moved(from + Vec2::new(30.0, 0.0))], vec![]);
        frame(vec![moved(over)], vec![]);
        frame(vec![], vec![moved(from)]);
        let to = from + Vec2::new(30.0, 0.0);
        if same_frame {
            frame(vec![], vec![press(from)]);
            frame(vec![release(over)], vec![moved(to), release(to)]);
        } else {
            frame(vec![release(over)], vec![press(from)]);
            frame(vec![], vec![moved(to), release(to)]);
        }
        for _ in 0..4 {
            frame(vec![], vec![]);
        }
        let ends = |seen: &RefCell<Seen>| seen.borrow().ended.clone();
        assert_eq!(ends(&first), vec![(None, over)], "the first source reads its own end once (same frame: {same_frame})");
        assert_eq!(ends(&second), vec![(None, to)], "the second source reads its own end once (same frame: {same_frame})");
    }
}

/// A drop on another window's target lands where the button went up, though the pointer moves on out of the target in
/// the release's frame and the source window moves before the drop is delivered.
#[trial]
fn a_drop_in_another_window_lands_where_the_button_went_up() {
    let seen = RefCell::new(Seen::default());
    let windows = Windows::new();
    let over = Pos2::new(350.0, 135.0);
    let frame = cross_window_drag(&windows, &seen, over);
    // The slot spans (300, 110) to (400, 160) on the desktop; this point lies in the other window, right of it.
    let away = Pos2::new(450.0, 135.0);
    frame(vec![release(over), moved(away)]);
    windows
        .root_info(ViewportInfo { inner_rect: Some(Rect::from_min_size(Pos2::new(40.0, 0.0), Vec2::new(800.0, 600.0))), ..ViewportInfo::default() });
    for _ in 0..3 {
        frame(vec![moved(away)]);
    }
    let seen = seen.borrow();
    assert_eq!(seen.dropped, vec![(7, DropOperation::Move)], "the other window's target took the drop once");
    assert_eq!(seen.ended.len(), 1, "the source saw the end once: {:?}", seen.ended);
    let (_, at) = seen.ended[0];
    // The source reads the place in its own window, which now lies 40 points further right on the desktop.
    let went_up = over - Vec2::new(40.0, 0.0);
    assert!((at - went_up).length() < 0.5, "the drop is where the button went up, not where the pointer moved on: {at:?}");
}

/// A drag's end read from the window the drop landed in lies in that window's space, and in the source's from the
/// source window.
#[trial]
fn a_drag_end_read_in_another_window_lies_in_that_windows_space() {
    let seen = RefCell::new(Seen::default());
    let windows = Windows::new();
    let other = ViewportId::from_hash_of("other");
    let at = |min: Pos2, size: Vec2| ViewportInfo { inner_rect: Some(Rect::from_min_size(min, size)), ..ViewportInfo::default() };
    windows.root_info(at(Pos2::ZERO, Vec2::new(800.0, 600.0)));
    windows.child_info(at(Pos2::new(100.0, 100.0), Vec2::new(400.0, 300.0)));
    let read_root = Cell::new(None);
    let read_other = Cell::new(None);
    let frame = |events: Vec<egui::Event>| {
        windows.frame(events, vec![], |ui| {
            Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
            if let Some(craft_ui::contract::DragEnd { at, .. }) = drag::ended_with::<Payload>(ui.ctx(), ui.layer_id()) {
                read_root.set(Some(at));
            }
            ui.ctx().show_viewport_immediate(other, ViewportBuilder::default(), |other_ui, _| {
                Slot { common: Common::new(), seen: &seen, mark: DropMark::Into(SLOT) }.id_salt("slot").show_at(other_ui, SLOT);
                if let Some(craft_ui::contract::DragEnd { at, .. }) = drag::ended_with::<Payload>(other_ui.ctx(), other_ui.layer_id()) {
                    read_other.set(Some(at));
                }
            });
        });
    };
    // The slot's centre in the other window is (250, 35), (350, 135) in the source window.
    let over = Pos2::new(350.0, 135.0);
    let from = CHIP.center();
    for _ in 0..2 {
        frame(vec![]);
    }
    frame(vec![moved(from)]);
    frame(vec![press(from)]);
    for to in [from + Vec2::new(30.0, 0.0), from + Vec2::new(100.0, 0.0), over] {
        frame(vec![moved(to)]);
    }
    frame(vec![]);
    frame(vec![release(over)]);
    for _ in 0..3 {
        frame(vec![]);
    }
    assert_eq!(seen.borrow().dropped, vec![(7, DropOperation::Move)], "the other window's target took the drop");
    let (Some(in_root), Some(in_other)) = (read_root.get(), read_other.get()) else {
        panic!("both windows read the end: {:?} {:?}", read_root.get(), read_other.get());
    };
    assert!((in_root - over).length() < 0.5, "the source window reads the end in its own space: {in_root:?}");
    assert!(SLOT.contains(in_other), "the other window reads the end inside its slot: {in_other:?}");
}

/// A whole-window target in another window takes a release anywhere, also where its window has no pointer, and the source
/// reads where the button went up.
#[trial]
fn a_drop_taken_without_a_pointer_in_another_window_ends_where_it_was_let_go() {
    let seen = RefCell::new(Seen::default());
    let windows = Windows::new();
    let other = ViewportId::from_hash_of("other");
    let at = |min: Pos2, size: Vec2| ViewportInfo { inner_rect: Some(Rect::from_min_size(min, size)), ..ViewportInfo::default() };
    windows.root_info(at(Pos2::new(50.0, 40.0), Vec2::new(800.0, 600.0)));
    windows.child_info(at(Pos2::new(100.0, 100.0), Vec2::new(200.0, 200.0)));
    let frame = |events: Vec<egui::Event>| {
        windows.frame(events, vec![], |ui| {
            Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
            ui.ctx().show_viewport_immediate(other, ViewportBuilder::default(), |other_ui, _| {
                Catch { common: Common::new(), seen: &seen }.id_salt("catch").show_at(other_ui, SLOT);
            });
        });
    };
    let over = Pos2::new(600.0, 500.0);
    let from = CHIP.center();
    for events in [vec![], vec![], vec![moved(from)], vec![press(from)], vec![moved(from + Vec2::new(30.0, 0.0))], vec![moved(over)], vec![]] {
        frame(events);
    }
    frame(vec![release(over)]);
    for _ in 0..3 {
        frame(vec![]);
    }
    let seen = seen.borrow();
    assert_eq!(seen.caught, 1, "the other window's target takes the drop");
    let [(Some(_), end)] = seen.ended[..] else { panic!("the source reads one drop: {:?}", seen.ended) };
    assert!((end - over).length() < 0.5, "the source reads where the button went up: {end:?}");
}

/// A drag's end read from another window lies where the release was, even when the source window moved after it.
#[trial]
fn a_drag_end_read_in_another_window_stays_where_it_was_released_when_the_source_moves() {
    let seen = RefCell::new(Seen::default());
    let windows = Windows::new();
    let other = ViewportId::from_hash_of("other");
    let at = |min: Pos2, size: Vec2| ViewportInfo { inner_rect: Some(Rect::from_min_size(min, size)), ..ViewportInfo::default() };
    windows.root_info(at(Pos2::ZERO, Vec2::new(800.0, 600.0)));
    windows.child_info(at(Pos2::new(100.0, 100.0), Vec2::new(400.0, 300.0)));
    let read_other = Cell::new(None);
    let frame = |events: Vec<egui::Event>| {
        windows.frame(events, vec![], |ui| {
            Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
            ui.ctx().show_viewport_immediate(other, ViewportBuilder::default(), |other_ui, _| {
                Slot { common: Common::new(), seen: &seen, mark: DropMark::Into(SLOT) }.id_salt("slot").show_at(other_ui, SLOT);
                if let Some(craft_ui::contract::DragEnd { at, .. }) = drag::ended_with::<Payload>(other_ui.ctx(), other_ui.layer_id()) {
                    read_other.set(Some(at));
                }
            });
        });
    };
    // The slot's centre in the other window is (250, 35), (350, 135) in the source window.
    let over = Pos2::new(350.0, 135.0);
    let from = CHIP.center();
    for _ in 0..2 {
        frame(vec![]);
    }
    frame(vec![moved(from)]);
    frame(vec![press(from)]);
    for to in [from + Vec2::new(30.0, 0.0), from + Vec2::new(100.0, 0.0), over] {
        frame(vec![moved(to)]);
    }
    frame(vec![]);
    frame(vec![release(over)]);
    // The other window's target takes the drop in the frame after the release; the source window moves before the
    // other window reads the end in the frame after that.
    frame(vec![]);
    windows.root_info(at(Pos2::new(60.0, 0.0), Vec2::new(800.0, 600.0)));
    for _ in 0..3 {
        frame(vec![]);
    }
    assert_eq!(seen.borrow().dropped, vec![(7, DropOperation::Move)], "the other window's target took the drop");
    assert!(read_other.get().is_some_and(|at| SLOT.contains(at)), "the other window reads the end inside its slot: {:?}", read_other.get());
}

/// A drag's end read from another window lies where the release was when the source window moves between the release
/// and the end: a drop the source window's target takes in the next frame, and a release over another window's target
/// that is gone before it could take the drop.
#[trial]
fn a_drag_end_read_in_another_window_stays_where_it_was_released_when_the_source_moves_before_the_end() {
    for local in [true, false] {
        let seen = RefCell::new(Seen::default());
        let windows = Windows::new();
        let other = ViewportId::from_hash_of("other");
        let at = |min: Pos2, size: Vec2| ViewportInfo { inner_rect: Some(Rect::from_min_size(min, size)), ..ViewportInfo::default() };
        windows.root_info(at(Pos2::ZERO, Vec2::new(800.0, 600.0)));
        windows.child_info(at(Pos2::new(100.0, 100.0), Vec2::new(400.0, 300.0)));
        let slot_shown = Cell::new(true);
        let read_other = Cell::new(None);
        let frame = |events: Vec<egui::Event>| {
            windows.frame(events, vec![], |ui| {
                Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
                if local {
                    Slot { common: Common::new(), seen: &seen, mark: DropMark::Into(SLOT) }.id_salt("slot").show_at(ui, SLOT);
                }
                ui.ctx().show_viewport_immediate(other, ViewportBuilder::default(), |other_ui, _| {
                    if !local && slot_shown.get() {
                        Slot { common: Common::new(), seen: &seen, mark: DropMark::Into(SLOT) }.id_salt("slot").show_at(other_ui, SLOT);
                    }
                    if let Some(craft_ui::contract::DragEnd { at, .. }) = drag::ended_with::<Payload>(other_ui.ctx(), other_ui.layer_id()) {
                        read_other.set(Some(at));
                    }
                });
            });
        };
        // Over the slot in the source window, or over the slot in the other window, (250, 35) in that window's space.
        let over = if local { SLOT.center() } else { Pos2::new(350.0, 135.0) };
        let from = CHIP.center();
        for _ in 0..2 {
            frame(vec![]);
        }
        frame(vec![moved(from)]);
        frame(vec![press(from)]);
        for to in [from + Vec2::new(30.0, 0.0), from + Vec2::new(100.0, 0.0), over] {
            frame(vec![moved(to)]);
        }
        frame(vec![]);
        frame(vec![release(over)]);
        // The source window moves before the drop is delivered, and the other window's slot is gone.
        windows.root_info(at(Pos2::new(60.0, 0.0), Vec2::new(800.0, 600.0)));
        slot_shown.set(false);
        for _ in 0..4 {
            frame(vec![]);
        }
        let dropped = if local { vec![(7, DropOperation::Move)] } else { Vec::new() };
        assert_eq!(seen.borrow().dropped, dropped, "only the source window's slot takes the drop (local: {local})");
        // The release on the desktop, in the other window's space.
        let expected = over - Vec2::new(100.0, 100.0);
        assert!(
            read_other.get().is_some_and(|at| (at - expected).length() < 0.5),
            "the other window reads the end where the button went up (local: {local}): {:?}",
            read_other.get()
        );
    }
}

/// The end of a drag that was let go while the last drop still waited for its target, read from another window, lies where
/// the button went up, though the source window moves before that drag runs: over the window's own target, and over none.
#[trial]
fn a_drag_end_that_waited_for_the_last_drop_stays_where_it_was_released_when_the_source_moves() {
    let near = Rect::from_min_size(Pos2::new(70.0, 10.0), Vec2::new(60.0, 30.0));
    for (to, op) in [(near.center(), Some(DropOperation::Move)), (Pos2::new(600.0, 500.0), None)] {
        let (seen, near_seen) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
        let windows = Windows::new();
        let at = |min: Pos2, size: Vec2| ViewportInfo { inner_rect: Some(Rect::from_min_size(min, size)), ..ViewportInfo::default() };
        windows.root_info(at(Pos2::ZERO, Vec2::new(800.0, 600.0)));
        windows.child_info(at(Pos2::new(100.0, 100.0), Vec2::new(400.0, 300.0)));
        let reads = RefCell::new(Vec::new());
        let frame = |events: Vec<egui::Event>| {
            windows.frame(events, vec![], |ui| {
                Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
                Slot { common: Common::new(), seen: &near_seen, mark: DropMark::Into(near) }.id_salt("near").show_at(ui, near);
                ui.ctx().show_viewport_immediate(ViewportId::from_hash_of("other"), ViewportBuilder::default(), |other_ui, _| {
                    Slot { common: Common::new(), seen: &seen, mark: DropMark::Into(SLOT) }.id_salt("slot").show_at(other_ui, SLOT);
                    if let Some(end) = drag::ended_with::<Payload>(other_ui.ctx(), other_ui.layer_id()) {
                        reads.borrow_mut().push((end.op, end.at));
                    }
                });
            });
        };
        let (from, over) = (CHIP.center(), Pos2::new(350.0, 135.0));
        frame(vec![]);
        frame(vec![]);
        frame(vec![moved(from)]);
        frame(vec![press(from)]);
        frame(vec![moved(from + Vec2::new(30.0, 0.0))]);
        frame(vec![moved(over)]);
        frame(vec![]);
        let beside = over + Vec2::new(4.0, 0.0);
        // The pointer still moves as the button goes up, so the other window looks for the target once more.
        frame(vec![moved(beside), release(beside)]);
        frame(vec![moved(from), press(from)]);
        frame(vec![moved(to), release(to)]);
        // The second drag has not run yet when the source window moves.
        windows.root_info(at(Pos2::new(60.0, 0.0), Vec2::new(800.0, 600.0)));
        for _ in 0..5 {
            frame(vec![]);
        }
        assert_eq!(seen.borrow().dropped, vec![(7, DropOperation::Move)], "the first drop lands in the other window ({op:?})");
        let reads = reads.borrow();
        let ops: Vec<_> = reads.iter().map(|(op, _)| *op).collect();
        assert_eq!(ops, vec![Some(DropOperation::Move), op], "the other window reads both ends");
        // The release on the desktop, in the other window's space.
        let expected = to - Vec2::new(100.0, 100.0);
        assert!((reads[1].1 - expected).length() < 0.5, "the end lies where the button went up ({op:?}): {:?}", reads[1].1);
    }
}

/// A window that cannot place a drag's end from another window on the desktop does not read it: the point would lie
/// in the other window's space.
#[trial]
fn a_drag_end_from_another_window_without_a_desktop_place_is_not_read() {
    let seen = RefCell::new(Seen::default());
    let windows = Windows::new();
    let other = ViewportId::from_hash_of("other");
    let at = |min: Pos2, size: Vec2| ViewportInfo { inner_rect: Some(Rect::from_min_size(min, size)), ..ViewportInfo::default() };
    windows.root_info(at(Pos2::ZERO, Vec2::new(800.0, 600.0)));
    windows.child_info(at(Pos2::new(100.0, 100.0), Vec2::new(400.0, 300.0)));
    let read_root = Cell::new(None);
    let read_other = Cell::new(None);
    let frame = |events: Vec<egui::Event>| {
        windows.frame(events, vec![], |ui| {
            Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
            if let Some(craft_ui::contract::DragEnd { at, .. }) = drag::ended_with::<Payload>(ui.ctx(), ui.layer_id()) {
                read_root.set(Some(at));
            }
            ui.ctx().show_viewport_immediate(other, ViewportBuilder::default(), |other_ui, _| {
                Slot { common: Common::new(), seen: &seen, mark: DropMark::Into(SLOT) }.id_salt("slot").show_at(other_ui, SLOT);
                if let Some(craft_ui::contract::DragEnd { at, .. }) = drag::ended_with::<Payload>(other_ui.ctx(), other_ui.layer_id()) {
                    read_other.set(Some(at));
                }
            });
        });
    };
    // Released in the source window, away from the other window, where no target takes it.
    let away = Pos2::new(700.0, 550.0);
    let from = CHIP.center();
    for _ in 0..2 {
        frame(vec![]);
    }
    frame(vec![moved(from)]);
    frame(vec![press(from)]);
    for to in [from + Vec2::new(30.0, 0.0), from + Vec2::new(100.0, 0.0), away] {
        frame(vec![moved(to)]);
    }
    // The other window stops reporting where it lies.
    windows.child_info(ViewportInfo::default());
    frame(vec![]);
    frame(vec![release(away)]);
    for _ in 0..3 {
        frame(vec![]);
    }
    assert!(read_root.get().is_some_and(|at| (at - away).length() < 0.5), "the source window reads the end: {:?}", read_root.get());
    assert_eq!(read_other.get(), None, "the other window cannot place the end, so it does not read it");
}

/// A release for another window's target with no place on the desktop gives that window no pointer: its target does
/// not take the drop at the pointer it sees later.
#[trial]
fn a_drop_in_another_window_without_a_desktop_place_has_no_pointer() {
    let seen = RefCell::new(Seen::default());
    let windows = Windows::new();
    let over = Pos2::new(350.0, 135.0);
    let _ = cross_window_drag(&windows, &seen, over);
    let other = ViewportId::from_hash_of("other");
    let frame = |root: Vec<egui::Event>, child: Vec<egui::Event>| {
        windows.frame(root, child, |ui| {
            Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
            ui.ctx().show_viewport_immediate(other, ViewportBuilder::default(), |other_ui, _| {
                Slot { common: Common::new(), seen: &seen, mark: DropMark::Into(SLOT) }.id_salt("slot").show_at(other_ui, SLOT);
            });
        });
    };
    // The source window stops reporting where it lies, so the release has no desktop place.
    windows.root_info(ViewportInfo::default());
    frame(vec![release(over)], vec![]);
    for _ in 0..3 {
        frame(vec![], vec![moved(SLOT.center())]);
    }
    assert_eq!(seen.borrow().dropped, Vec::new(), "the other window's target does not take the drop at its own pointer");
}

/// A drag between windows on displays of different density: outside macOS a window's points are its physical pixels
/// over its own scale, so the pointer of the source window is taken to the target's window at that window's scale. The
/// target in the other window takes the drop under the pointer, whether the system tells the pointer's pixels or only
/// the source window sees it, and the source reads the drop where the button went up in its own window.
#[trial]
fn a_drag_between_windows_of_different_density_drops_under_the_pointer() {
    for (root_scale, child_scale, child_at) in [(1.0, 2.0, Pos2::new(100.0, 100.0)), (2.0, 1.0, Pos2::new(400.0, 300.0))] {
        for system_pointer in [false, true] {
            let case = format!("scales {root_scale} and {child_scale}, system pointer: {system_pointer}");
            let seen = RefCell::new(Seen::default());
            let system = Arc::new(FakeSystem::new());
            let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Windows), system.clone()));
            let other = ViewportId::from_hash_of("other");
            let at = |min: Pos2, size: Vec2, scale: f32| {
                let rect = Some(Rect::from_min_size(min, size));
                ViewportInfo { inner_rect: rect, native_pixels_per_point: Some(scale), ..ViewportInfo::default() }
            };
            windows.root_info(at(Pos2::ZERO, Vec2::new(800.0, 600.0), root_scale));
            windows.child_info(at(child_at, Vec2::new(400.0, 300.0), child_scale));
            // The slot's centre in the other window, in physical pixels and in the source window's points.
            let pixels = (child_at + SLOT.center().to_vec2()) * child_scale;
            let over = pixels / root_scale;
            let frame = |events: Vec<egui::Event>| {
                windows.frame(events, vec![], |ui| {
                    Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
                    ui.ctx().show_viewport_immediate(other, ViewportBuilder::default(), |other_ui, _| {
                        Slot { common: Common::new(), seen: &seen, mark: DropMark::Into(SLOT) }.id_salt("slot").show_at(other_ui, SLOT);
                    });
                });
            };
            let from = CHIP.center();
            for _ in 0..2 {
                frame(vec![]);
            }
            frame(vec![moved(from)]);
            frame(vec![press(from)]);
            frame(vec![moved(from + Vec2::new(30.0, 0.0))]);
            if system_pointer {
                // The points are those of a display at 1 pixel per point.
                system.set_pointer_sample(DesktopPointer { points: Some([pixels.x, pixels.y]), pixels: Some([pixels.x, pixels.y]) });
            }
            frame(vec![moved(over)]);
            frame(vec![]);
            assert!(drag::mark(&windows.ctx).is_some(), "the slot marks the drag over it ({case})");
            frame(vec![release(over)]);
            for _ in 0..3 {
                frame(vec![]);
            }
            let seen = seen.borrow();
            assert_eq!(seen.dropped, vec![(7, DropOperation::Move)], "the slot under the pointer took the drop once ({case})");
            assert_eq!(seen.ended.len(), 1, "the source saw the end once ({case}): {:?}", seen.ended);
            let (_, at) = seen.ended[0];
            assert!((at - over).length() < 0.5, "the source reads the drop where the button went up ({case}): {at:?}, not {over:?}");
        }
    }
}

/// After `drag::front_window_only` a target that lies behind another window under the pointer takes nothing, and one
/// in front of that window takes the drop. Without it the target behind takes the drop.
#[trial]
fn a_drag_for_the_front_window_drops_on_no_target_behind_another_window() {
    for (front_window, covered, takes) in [(false, true, true), (true, true, false), (true, false, true)] {
        let case = format!("for the front window: {front_window}, covered: {covered}");
        let seen = RefCell::new(Seen::default());
        let windows = Windows::new();
        let other = ViewportId::from_hash_of("other");
        let at = |rect: Rect, focused: bool| ViewportInfo { inner_rect: Some(rect), focused: Some(focused), ..ViewportInfo::default() };
        windows.root_info(at(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0)), !covered));
        // The other window lies over the slot of the main window and shows nothing there.
        windows.child_info(at(SLOT.expand(5.0), covered));
        let frame = |events: Vec<egui::Event>| {
            windows.frame(events, vec![], |ui| {
                Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
                Slot { common: Common::new(), seen: &seen, mark: DropMark::Into(SLOT) }.id_salt("slot").show_at(ui, SLOT);
                ui.ctx().show_viewport_immediate(other, ViewportBuilder::default(), |_, _| {});
            });
        };
        let from = CHIP.center();
        for events in [vec![], vec![], vec![moved(from)], vec![press(from)], vec![moved(from + Vec2::new(30.0, 0.0))]] {
            frame(events);
        }
        assert!(drag::active::<Payload>(&windows.ctx).is_some(), "the drag runs ({case})");
        if front_window {
            drag::front_window_only(&windows.ctx);
        }
        for events in [vec![moved(SLOT.center())], vec![], vec![release(SLOT.center())], vec![], vec![], vec![]] {
            frame(events);
        }
        let expected = if takes { vec![(7, DropOperation::Move)] } else { Vec::new() };
        assert_eq!(seen.borrow().dropped, expected, "the slot's drops ({case})");
        assert_eq!(seen.borrow().ended.len(), 1, "the source saw the end once ({case})");
    }
}

#[derive(Clone, PartialEq, MemoProps)]
struct CatchView {}

fn catch_view(_: &mut CatchView, ui: &mut Ui) {
    IN_VIEW.with(|seen| Catch { common: Common::new(), seen }.id_salt("catch").show(ui));
}

/// After `drag::front_window_only` a window-wide target takes nothing released over another window in front of its own,
/// though no target lies there, and takes a drop over its own window or outside every window. Without it the target
/// takes the drop in all three places. A memoized view that settled around the target, away from the pointer, follows the
/// pointer from behind the other window and back.
#[trial]
fn a_drag_for_the_front_window_drops_on_no_window_wide_target_behind_another_window() {
    let main = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
    let front = Rect::from_min_size(Pos2::new(400.0, 300.0), Vec2::new(200.0, 100.0));
    let (behind, open, outside) = (front.center(), Pos2::new(700.0, 500.0), Pos2::new(900.0, 700.0));
    let cases = [(false, open, behind, 1), (true, open, behind, 0), (true, behind, open, 1), (true, behind, outside, 1), (false, behind, outside, 1)];
    for (front_window, over, to, caught) in cases {
        let case = format!("for the front window: {front_window}, from {over:?} to {to:?}");
        IN_VIEW.with(|seen| *seen.borrow_mut() = Seen::default());
        let seen = RefCell::new(Seen::default());
        let windows = Windows::new();
        let other = ViewportId::from_hash_of("other");
        let at = |rect: Rect, focused: bool| ViewportInfo { inner_rect: Some(rect), focused: Some(focused), ..ViewportInfo::default() };
        windows.root_info(at(main, false));
        windows.child_info(at(front, true));
        let frame = |events: Vec<egui::Event>| {
            windows.frame(events, vec![], |ui| {
                Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
                in_region(ui, SLOT, |ui| {
                    let _ = MemoView::new("catch view", CatchView {}, catch_view).show(ui);
                });
                ui.ctx().show_viewport_immediate(other, ViewportBuilder::default(), |_, _| {});
            });
        };
        let from = CHIP.center();
        for events in [vec![], vec![], vec![moved(from)], vec![press(from)], vec![moved(from + Vec2::new(0.0, 30.0))]] {
            frame(events);
        }
        assert!(drag::active::<Payload>(&windows.ctx).is_some(), "the drag runs ({case})");
        if front_window {
            drag::front_window_only(&windows.ctx);
        }
        for events in [vec![moved(over)], vec![], vec![], vec![], vec![moved(to)], vec![release(to)], vec![], vec![], vec![]] {
            frame(events);
        }
        IN_VIEW.with(|in_view| assert_eq!(in_view.borrow().caught, caught, "the window-wide target's drops ({case})"));
        assert_eq!(seen.borrow().ended.len(), 1, "the source saw the end once ({case})");
    }
}

/// A window whose target names a refusal keeps the drop from the window-wide target of the window behind it while the drag is
/// let go over it. Let go beside it, the window-wide target takes the drop, also in the frame the pointer leaves it.
#[trial]
fn a_refusal_in_another_window_ends_as_the_pointer_leaves_that_window() {
    let main = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
    let front = Rect::from_min_size(Pos2::new(400.0, 300.0), Vec2::new(200.0, 100.0));
    let (over, beside, outside) = (front.center(), Pos2::new(700.0, 500.0), Pos2::new(900.0, 700.0));
    let mut wrong = Vec::new();
    for (to, caught) in [(over + Vec2::new(5.0, 0.0), 0), (beside, 1), (outside, 1)] {
        for at_once in [true, false] {
            let seen = RefCell::new(Seen::default());
            let windows = Windows::new();
            let other = ViewportId::from_hash_of("other");
            let at = |rect: Rect, focused: bool| ViewportInfo { inner_rect: Some(rect), focused: Some(focused), ..ViewportInfo::default() };
            windows.root_info(at(main, false));
            windows.child_info(at(front, true));
            let frame = |events: Vec<egui::Event>| {
                windows.frame(events, vec![], |ui| {
                    Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
                    Catch { common: Common::new(), seen: &seen }.id_salt("catch").show_at(ui, SLOT);
                    ui.ctx().show_viewport_immediate(other, ViewportBuilder::default(), |other_ui, _| {
                        Full { common: Common::new() }.id_salt("full").show_at(other_ui, Rect::from_min_size(Pos2::ZERO, front.size()));
                    });
                });
            };
            let from = CHIP.center();
            for events in [vec![], vec![], vec![moved(from)], vec![press(from)], vec![moved(from + Vec2::new(0.0, 30.0))]] {
                frame(events);
            }
            for events in [vec![moved(over)], vec![], vec![], vec![]] {
                frame(events);
            }
            let end = if at_once { vec![vec![moved(to), release(to)]] } else { vec![vec![moved(to)], vec![], vec![release(to)]] };
            // A release no target takes ends the drag once the other window had its passes to look for one.
            for events in end.into_iter().chain([vec![], vec![], vec![], vec![], vec![]]) {
                frame(events);
            }
            let seen = seen.borrow();
            if (seen.caught, seen.ended.len()) != (caught, 1) {
                wrong.push(format!("to {to:?}, in one frame {at_once}: {} drops, {} ends", seen.caught, seen.ended.len()));
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// A drop released on a target in the frontmost window is delivered though another window comes to the front there before
/// the delivery, over a component's target and a window-wide one.
#[trial]
fn a_drop_for_the_front_window_keeps_the_window_it_was_released_over() {
    for (to, dropped, caught) in [(SLOT.center(), 1, 0), (Pos2::new(600.0, 500.0), 0, 1)] {
        let seen = RefCell::new(Seen::default());
        let windows = Windows::new();
        let other = ViewportId::from_hash_of("other");
        let at = |rect: Rect, focused: bool| ViewportInfo { inner_rect: Some(rect), focused: Some(focused), ..ViewportInfo::default() };
        windows.root_info(at(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0)), false));
        windows.child_info(at(Rect::from_min_size(Pos2::new(900.0, 0.0), Vec2::splat(100.0)), true));
        let frame = |events: Vec<egui::Event>| {
            windows.frame(events, vec![], |ui| {
                // The other window runs first, so the targets see its new place in the frame it moves.
                ui.ctx().show_viewport_immediate(other, ViewportBuilder::default(), |_, _| {});
                Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
                Slot { common: Common::new(), seen: &seen, mark: DropMark::Into(SLOT) }.id_salt("slot").show_at(ui, SLOT);
                Catch { common: Common::new(), seen: &seen }.id_salt("catch").show_at(ui, SLOT.translate(Vec2::new(0.0, 100.0)));
            });
        };
        let from = CHIP.center();
        for events in [vec![], vec![], vec![moved(from)], vec![press(from)], vec![moved(from + Vec2::new(0.0, 30.0))]] {
            frame(events);
        }
        drag::front_window_only(&windows.ctx);
        for events in [vec![moved(to)], vec![], vec![release(to)]] {
            frame(events);
        }
        windows.child_info(at(Rect::from_center_size(to, Vec2::splat(100.0)), true));
        for _ in 0..3 {
            frame(vec![]);
        }
        let seen = seen.borrow();
        assert_eq!((seen.dropped.len(), seen.caught), (dropped, caught), "the drops of the slot and the window at {to:?}");
    }
}

/// A drag for the front window released on the frame of another window, outside its content, drops on that window's
/// window-wide target, and not on the one of the source's window behind it.
#[trial]
fn a_drag_for_the_front_window_drops_on_a_window_wide_target_by_its_windows_frame() {
    let (behind, front) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
    let windows = Windows::new();
    let other = ViewportId::from_hash_of("other");
    let inner = Rect::from_min_size(Pos2::new(400.0, 300.0), Vec2::new(300.0, 200.0));
    // A title row of 30 points over the content.
    let outer = Rect::from_min_max(inner.min - Vec2::new(0.0, 30.0), inner.max);
    let at = |inner: Rect, outer: Rect, focused: bool| ViewportInfo {
        inner_rect: Some(inner),
        outer_rect: Some(outer),
        focused: Some(focused),
        ..ViewportInfo::default()
    };
    let main = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
    windows.root_info(at(main, main, false));
    windows.child_info(at(inner, outer, true));
    let frame = |events: Vec<egui::Event>| {
        windows.frame(events, vec![], |ui| {
            Chip { common: Common::new(), seen: &behind, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
            Catch { common: Common::new(), seen: &behind }.id_salt("catch").show_at(ui, SLOT);
            ui.ctx().show_viewport_immediate(other, ViewportBuilder::default(), |other_ui, _| {
                Catch { common: Common::new(), seen: &front }.id_salt("catch").show_at(other_ui, SLOT);
            });
        });
    };
    let from = CHIP.center();
    for events in [vec![], vec![], vec![moved(from)], vec![press(from)], vec![moved(from + Vec2::new(0.0, 30.0))]] {
        frame(events);
    }
    drag::front_window_only(&windows.ctx);
    let title = Pos2::new(500.0, 285.0);
    for events in [vec![moved(title)], vec![], vec![release(title)], vec![], vec![], vec![]] {
        frame(events);
    }
    assert_eq!((behind.borrow().caught, front.borrow().caught), (0, 1), "the drops of the main window and of the one in front");
}

/// Where the windows report no place on the desktop (Wayland), a drag for the front window drops on a window-wide target of
/// another window or of the source's as any other drag does.
#[trial]
fn a_drag_for_the_front_window_without_a_desktop_place_drops_on_a_window_wide_target() {
    for (front_window, in_other) in [(false, true), (true, true), (false, false), (true, false)] {
        let case = format!("for the front window: {front_window}, the target in the other window: {in_other}");
        let seen = RefCell::new(Seen::default());
        let windows = Windows::new();
        let other = ViewportId::from_hash_of("other");
        windows.root_info(ViewportInfo::default());
        windows.child_info(ViewportInfo::default());
        let frame = |events: Vec<egui::Event>| {
            windows.frame(events, vec![], |ui| {
                Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
                if !in_other {
                    Catch { common: Common::new(), seen: &seen }.id_salt("catch").show_at(ui, SLOT);
                }
                ui.ctx().show_viewport_immediate(other, ViewportBuilder::default(), |other_ui, _| {
                    if in_other {
                        Catch { common: Common::new(), seen: &seen }.id_salt("catch").show_at(other_ui, SLOT);
                    }
                });
            });
        };
        let from = CHIP.center();
        for events in [vec![], vec![], vec![moved(from)], vec![press(from)], vec![moved(from + Vec2::new(0.0, 30.0))]] {
            frame(events);
        }
        assert!(drag::active::<Payload>(&windows.ctx).is_some(), "the drag runs ({case})");
        if front_window {
            drag::front_window_only(&windows.ctx);
        }
        let to = Pos2::new(600.0, 400.0);
        for events in [vec![moved(to)], vec![], vec![release(to)], vec![], vec![], vec![]] {
            frame(events);
        }
        assert_eq!(seen.borrow().caught, 1, "the window-wide target's drops ({case})");
        assert_eq!(seen.borrow().ended.len(), 1, "the source saw the end once ({case})");
    }
}

/// A drag for the front window that rests over a list behind another window selects nothing there. Once that window
/// goes, the row the pointer rested on all along is selected after the wait; one that scrolled under the still pointer
/// behind the window is selected only after the pointer moves.
#[trial]
fn a_row_that_scrolled_under_a_still_drag_behind_a_window_waits_for_the_pointer_to_move() {
    use crate::collection::kit::{List, ROW_H, Row, Words};
    use craft_behavior::{ScrollPos, Selection};
    use craft_ui::contract::{Bind, SelectMode, ShowCollection as _};
    /// More frames than the tooltip delay lasts.
    const PAST_THE_REST: usize = 60;
    let area = Rect::from_min_size(Pos2::new(200.0, 100.0), Vec2::new(150.0, 4.0 * ROW_H));
    let words = Words::flat(&["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l"]);
    for scrolls in [false, true] {
        let seen = RefCell::new(Seen::default());
        let windows = Windows::new();
        let other = ViewportId::from_hash_of("other");
        let at = |rect: Rect, focused: bool| ViewportInfo { inner_rect: Some(rect), focused: Some(focused), ..ViewportInfo::default() };
        windows.root_info(at(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0)), false));
        windows.child_info(at(area.expand(5.0), true));
        let (selection, scroll) = (RefCell::new(Selection::default()), Cell::new(ScrollPos::default()));
        let picked = || selection.borrow().items.clone();
        let frame = |events: Vec<egui::Event>| {
            windows.frame(events, vec![], |ui| {
                Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
                let (mut rows, mut offset) = (selection.borrow_mut(), scroll.get());
                in_region(ui, area, |ui| {
                    let list = List::new(SelectMode::Single).select_under_drag();
                    let list = list.selection(Bind::bound(&mut *rows)).scrolled(Bind::bound(&mut offset));
                    let _ = list.id_salt("list").show_items(ui, &words, &mut |_, _| Row::new());
                });
                scroll.set(offset);
                ui.ctx().show_viewport_immediate(other, ViewportBuilder::default(), |_, _| {});
            });
        };
        let rest = || (0..PAST_THE_REST).for_each(|_| frame(vec![]));
        let from = CHIP.center();
        for events in [vec![], vec![], vec![moved(from)], vec![press(from)], vec![moved(from + Vec2::new(30.0, 0.0))]] {
            frame(events);
        }
        drag::front_window_only(&windows.ctx);
        // The second row of the list.
        let over = area.min + Vec2::new(50.0, 1.5 * ROW_H);
        frame(vec![moved(over)]);
        rest();
        assert_eq!(picked(), Vec::<usize>::new(), "nothing is selected behind the window (scrolls: {scrolls})");
        if scrolls {
            scroll.set(ScrollPos { x: 0.0, y: f64::from(ROW_H) });
            frame(vec![]);
        }
        windows.child_info(at(Rect::from_min_size(Pos2::new(500.0, 400.0), Vec2::splat(100.0)), true));
        rest();
        assert_eq!(picked(), if scrolls { vec![] } else { vec![1] }, "after the window went (scrolls: {scrolls})");
        if scrolls {
            frame(vec![moved(over + Vec2::new(2.0, 0.0))]);
            rest();
            assert_eq!(picked(), [2], "after the pointer moved");
        }
    }
}

/// A window that closes while a drag that started in it runs has no pass left to see the release: its session ends
/// without a drop, and a drag in another window starts after it.
#[trial]
fn a_drag_whose_window_closed_ends_without_a_drop() {
    let seen = RefCell::new(Seen::default());
    let windows = Windows::new();
    let other = ViewportId::from_hash_of("other");
    let at = |min: Pos2, size: Vec2| ViewportInfo { inner_rect: Some(Rect::from_min_size(min, size)), ..ViewportInfo::default() };
    windows.root_info(at(Pos2::ZERO, Vec2::new(800.0, 600.0)));
    windows.child_info(at(Pos2::new(100.0, 100.0), Vec2::new(400.0, 300.0)));
    let open = Cell::new(true);
    let frame = |root: Vec<egui::Event>, child: Vec<egui::Event>| {
        windows.frame(root, child, |ui| {
            Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
            Slot { common: Common::new(), seen: &seen, mark: DropMark::Into(SLOT) }.id_salt("slot").show_at(ui, SLOT);
            if open.get() {
                ui.ctx().show_viewport_immediate(other, ViewportBuilder::default(), |other_ui, _| {
                    Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("other chip").show_at(other_ui, CHIP);
                });
            }
        });
    };
    let from = CHIP.center();
    let further = from + Vec2::new(30.0, 0.0);
    for _ in 0..2 {
        frame(vec![], vec![]);
    }
    for events in [vec![moved(from)], vec![press(from)], vec![moved(further)]] {
        frame(vec![], events);
    }
    assert!(drag::active::<Payload>(&windows.ctx).is_some(), "the drag in the other window runs");
    open.set(false);
    for _ in 0..2 {
        frame(vec![], vec![]);
    }
    assert!(drag::active::<Payload>(&windows.ctx).is_none(), "the drag ended with its window");
    for events in [vec![moved(from)], vec![press(from)], vec![moved(further)], vec![moved(SLOT.center())], vec![release(SLOT.center())]] {
        frame(events, vec![]);
    }
    for _ in 0..2 {
        frame(vec![], vec![]);
    }
    assert_eq!(seen.borrow().dropped, vec![(7, DropOperation::Move)], "only the drag started after it dropped");
}

/// The chip and the slot, the chip dragged from its centre to `to` over four frames.
fn drag_chip_to(frames: &mut Frames, to: Pos2, show: &mut impl FnMut(&mut Ui)) {
    let from = CHIP.center();
    frames.frame(vec![moved(from)], &mut *show);
    frames.frame(vec![press(from)], &mut *show);
    for step in 1..=4 {
        frames.frame(vec![moved(from + (to - from) * (step as f32 / 4.0))], &mut *show);
    }
}

/// q118: a drag released where no target takes it ends with no operation, at the point the button went up, in the
/// source's layer space; the source reads it once.
#[trial]
fn a_drag_released_with_no_taker_ends_at_its_release_point() {
    let seen = RefCell::new(Seen::default());
    let mut show = |ui: &mut Ui| {
        Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
        Slot { common: Common::new(), seen: &seen, mark: DropMark::region(SLOT) }.id_salt("slot").show_at(ui, SLOT);
    };
    let mut frames = Frames::new();
    let open = Pos2::new(120.0, 200.0);
    assert!(!SLOT.contains(open) && !CHIP.contains(open));
    drag_chip_to(&mut frames, open, &mut show);
    frames.frame(vec![release(open)], &mut show);
    frames.idle(2, &mut show);
    let seen = seen.borrow();
    assert!(seen.dropped.is_empty(), "no target took the drop");
    assert_eq!(seen.ended.len(), 1, "the source saw the end once: {:?}", seen.ended);
    let (op, at) = seen.ended[0];
    assert_eq!(op, None, "no taker means no operation");
    assert!((at - open).length() < 0.5, "the end is where the button went up: {at:?}");
}

#[trial]
fn a_finished_drag_releases_its_payload_after_the_reporting_frame() {
    struct ReentrantPayload(egui::Context);

    impl Drop for ReentrantPayload {
        fn drop(&mut self) {
            let _ = drag::started(&self.0);
        }
    }

    let mut frames = Frames::new();
    let payload = Arc::new(ReentrantPayload(frames.ctx.clone()));
    let weak = Arc::downgrade(&payload);
    let payload = Cell::new(Some(payload));
    let mut show = |ui: &mut Ui| {
        let tile = ui.interact(CHIP, ui.scope_id().with("tile"), egui::Sense::drag());
        if tile.drag_started()
            && let Some(payload) = payload.take()
        {
            let env = Env::of(ui);
            drag::start(ui.ctx(), tile.id, &env.view(), payload, Vec::new(), DragPreview::None);
        }
    };
    let open = Pos2::new(120.0, 200.0);
    drag_chip_to(&mut frames, open, &mut show);
    assert!(payload.take().is_none(), "the drag holds the only strong reference");
    frames.frame(vec![release(open)], &mut show);
    frames.idle(1, &mut show);
    assert!(weak.upgrade().is_some(), "the drag result keeps its payload through the reporting frame");
    frames.idle(1, &mut show);
    assert!(weak.upgrade().is_none(), "the board releases the completed drag payload without another drag");
}

/// Reads how the last drag of a `Payload` ended, from outside its source.
#[derive(MemoProps)]
struct EndView {}

fn end_view(_: &mut EndView, ui: &mut Ui) -> Option<u32> {
    drag::ended_with::<Payload>(ui.ctx(), ui.layer_id()).map(|end| end.payload.0)
}

/// A memoized view that read a drag's end runs again once the end is no longer readable, so it does not keep showing
/// the end in the frames after.
#[trial]
fn a_memoized_view_that_read_a_drag_end_stops_seeing_it_in_the_frame_after() {
    let seen = RefCell::new(Seen::default());
    let read = Cell::new(None);
    let mut show = |ui: &mut Ui| {
        Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
        read.set(MemoView::new("end view", EndView {}, end_view).show(ui).flatten());
    };
    let mut frames = Frames::new();
    frames.idle(5, &mut show);
    let open = Pos2::new(120.0, 200.0);
    drag_chip_to(&mut frames, open, &mut show);
    frames.frame(vec![release(open)], &mut show);
    let mut reads = Vec::new();
    for _ in 0..3 {
        frames.frame(vec![], &mut show);
        reads.push(read.get());
    }
    assert!(reads.contains(&Some(7)), "the view saw the end: {reads:?}");
    assert_eq!(reads.last(), Some(&None), "the view no longer sees the end: {reads:?}");
}

/// A drag let go with the pointer outside the window ends where the pointer last was in it, never at the origin.
#[trial]
fn a_drag_released_outside_the_window_ends_at_the_last_pointer_place() {
    let seen = RefCell::new(Seen::default());
    let mut show = |ui: &mut Ui| {
        Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
        Slot { common: Common::new(), seen: &seen, mark: DropMark::region(SLOT) }.id_salt("slot").show_at(ui, SLOT);
    };
    let mut frames = Frames::new();
    let open = Pos2::new(120.0, 200.0);
    drag_chip_to(&mut frames, open, &mut show);
    frames.frame(vec![gone(), release(open)], &mut show);
    frames.idle(2, &mut show);
    let seen = seen.borrow();
    assert_eq!(seen.ended.len(), 1, "the source saw the end once: {:?}", seen.ended);
    let (op, at) = seen.ended[0];
    assert_eq!(op, None);
    assert!((at - open).length() < 0.5, "the end is the last place the pointer was in the window: {at:?}");
}

/// q118: a drag cancelled with Escape reports no end, and the release that follows reports none either.
#[trial]
fn a_cancelled_drag_reports_no_end() {
    let seen = RefCell::new(Seen::default());
    let mut show = |ui: &mut Ui| {
        Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
        Slot { common: Common::new(), seen: &seen, mark: DropMark::region(SLOT) }.id_salt("slot").show_at(ui, SLOT);
    };
    let mut frames = Frames::new();
    drag_chip_to(&mut frames, SLOT.center(), &mut show);
    frames.idle(1, &mut show);
    assert!(drag::mark(&frames.ctx).is_some(), "the slot would take the drop");
    frames.frame(vec![craft_ui::testing::input::key_press(egui::Key::Escape, egui::Modifiers::NONE)], &mut show);
    frames.frame(vec![release(SLOT.center())], &mut show);
    frames.idle(2, &mut show);
    let seen = seen.borrow();
    assert!(seen.dropped.is_empty(), "the cancelled drag drops nothing");
    assert!(seen.ended.is_empty(), "a cancel is no end: {:?}", seen.ended);
}

/// A drag cancelled from another window's pass (the main window opens a modal while a tool window's drag runs) ends
/// the source's press in the source's window, once, and the release that follows is no release of the grip.
#[trial]
fn a_drag_cancelled_from_another_windows_pass_ends_the_press_in_its_own_window() {
    let seen = RefCell::new(Seen::default());
    let windows = Windows::new();
    let other = ViewportId::from_hash_of("other");
    let cancel = Cell::new(false);
    let frame = |child: Vec<egui::Event>| {
        windows.frame(vec![], child, |ui| {
            if cancel.take() {
                drag::cancel(ui.ctx(), craft_behavior::CancelReason::Dismissed);
            }
            ui.ctx().show_viewport_immediate(other, ViewportBuilder::default(), |other_ui, _| {
                Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(other_ui, CHIP);
            });
        });
    };
    let from = CHIP.center();
    for _ in 0..2 {
        frame(vec![]);
    }
    frame(vec![moved(from)]);
    frame(vec![press(from)]);
    for to in [from + Vec2::new(30.0, 0.0), from + Vec2::new(60.0, 0.0)] {
        frame(vec![moved(to)]);
    }
    assert!(drag::active::<Payload>(&windows.ctx).is_some(), "the chip's drag runs");
    cancel.set(true);
    frame(vec![]);
    frame(vec![moved(from + Vec2::new(70.0, 0.0))]);
    frame(vec![release(from + Vec2::new(70.0, 0.0))]);
    for _ in 0..2 {
        frame(vec![]);
    }
    let seen = seen.borrow();
    assert_eq!(seen.cancelled, [PressCancel::FocusLost], "the source window's press ended once");
    assert!(seen.ended.is_empty(), "a cancel is no end: {:?}", seen.ended);
}

/// A drag cancelled from a child window's pass ends the source's press in its parent window once, whether the source
/// shows in the parent's pass before the child's pass or after it, with the release already in that pass's input.
#[trial]
fn a_drag_cancelled_from_a_child_pass_ends_the_press_in_the_parent() {
    for source_first in [true, false] {
        cancel_from_child(source_first);
    }
}

fn cancel_from_child(source_first: bool) {
    let seen = RefCell::new(Seen::default());
    let windows = Windows::new();
    let other = ViewportId::from_hash_of("other");
    let cancel = Cell::new(false);
    let frame = |events: Vec<egui::Event>| {
        windows.frame(events, vec![], |ui| {
            let chip = |ui: &mut Ui| {
                Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
            };
            if source_first {
                chip(ui);
            }
            ui.ctx().show_viewport_immediate(other, ViewportBuilder::default(), |other_ui, _| {
                if cancel.take() {
                    drag::cancel(other_ui.ctx(), craft_behavior::CancelReason::Escape);
                }
            });
            if !source_first {
                chip(ui);
            }
        });
    };
    let from = CHIP.center();
    for _ in 0..2 {
        frame(vec![]);
    }
    frame(vec![moved(from)]);
    frame(vec![press(from)]);
    for to in [from + Vec2::new(30.0, 0.0), from + Vec2::new(60.0, 0.0)] {
        frame(vec![moved(to)]);
    }
    assert!(drag::active::<Payload>(&windows.ctx).is_some(), "the chip's drag runs");
    cancel.set(true);
    // A source shown after the child reads the release of the cancel's pass; one shown before it has run that pass.
    let up = vec![release(from + Vec2::new(60.0, 0.0))];
    if source_first {
        frame(Vec::new());
        frame(up);
    } else {
        frame(up);
    }
    for _ in 0..2 {
        frame(vec![]);
    }
    frame(vec![press(from)]);
    frame(vec![moved(from + Vec2::new(30.0, 0.0))]);
    let seen = seen.borrow();
    assert_eq!(seen.cancelled, [PressCancel::Escape], "the source window's press ended once, for its reason (source first: {source_first})");
    assert!(seen.ended.is_empty(), "a cancel is no end (source first: {source_first}): {:?}", seen.ended);
    assert!(drag::active::<Payload>(&windows.ctx).is_some(), "the next press drags again (source first: {source_first})");
}

/// A drop whose release already found its target is over for the user: an Escape in the frame its drop is delivered
/// does not cancel it, and its mark does not paint in that frame.
#[trial]
fn an_escape_while_a_won_drop_is_delivered_keeps_the_drop() {
    let seen = RefCell::new(Seen::default());
    let mut show = |ui: &mut Ui| {
        Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
        Slot { common: Common::new(), seen: &seen, mark: DropMark::region(SLOT) }.id_salt("slot").show_at(ui, SLOT);
    };
    let mut frames = Frames::new();
    drag_chip_to(&mut frames, SLOT.center(), &mut show);
    frames.idle(1, &mut show);
    frames.frame(vec![release(SLOT.center())], &mut show);
    assert!(drag::mark(&frames.ctx).is_none(), "the released drag shows no mark while its drop waits");
    frames.frame(vec![craft_ui::testing::input::key_press(egui::Key::Escape, egui::Modifiers::NONE)], &mut show);
    frames.idle(2, &mut show);
    let dropped: Vec<u32> = seen.borrow().dropped.iter().map(|(payload, _)| *payload).collect();
    assert_eq!(dropped, [7], "the slot that won the release takes the drop");
}

/// Sb-9 (3): a drag out of an OS window whose window-wide target (a tab strip's tear-off) takes what no other target
/// does, released over a target in the main window in the frame after the pointer reached it: that target takes the
/// drop, not the window-wide one. Released where no window lies, the window-wide target takes it.
#[trial]
fn a_drag_out_of_an_os_window_drops_on_a_main_window_target_before_its_own_windows_target() {
    let run = |release_at: Pos2| {
        let seen = RefCell::new(Seen::default());
        let windows = Windows::new();
        let other = ViewportId::from_hash_of("other");
        let at = |min: Pos2, size: Vec2| ViewportInfo { inner_rect: Some(Rect::from_min_size(min, size)), ..ViewportInfo::default() };
        windows.root_info(at(Pos2::ZERO, Vec2::new(800.0, 600.0)));
        windows.child_info(at(Pos2::new(100.0, 100.0), Vec2::new(400.0, 300.0)));
        let frame = |events: Vec<egui::Event>| {
            windows.frame(vec![], events, |ui| {
                Slot { common: Common::new(), seen: &seen, mark: DropMark::Into(SLOT) }.id_salt("slot").show_at(ui, SLOT);
                ui.ctx().show_viewport_immediate(other, ViewportBuilder::default(), |other_ui, _| {
                    Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(other_ui, CHIP);
                    Catch { common: Common::new(), seen: &seen }.id_salt("catch").show_at(other_ui, SLOT);
                });
            });
        };
        let from = CHIP.center();
        for _ in 0..2 {
            frame(vec![]);
        }
        frame(vec![moved(from)]);
        frame(vec![press(from)]);
        for step in 1..=3 {
            frame(vec![moved(from + (release_at - from) * (step as f32 / 3.0))]);
        }
        frame(vec![release(release_at)]);
        for _ in 0..3 {
            frame(vec![]);
        }
        seen.into_inner()
    };
    // The slot's centre in the main window, (250, 35), lies at (150, -65) in the OS window at (100, 100).
    let over = run(Pos2::new(150.0, -65.0));
    assert_eq!(over.dropped, vec![(7, DropOperation::Move)], "the main window's target took the drop");
    assert_eq!(over.caught, 0, "the OS window's own window-wide target did not");
    // (150, 600) in the OS window lies below both windows.
    let away = run(Pos2::new(150.0, 600.0));
    assert!(away.dropped.is_empty(), "no target lies there");
    assert_eq!(away.caught, 1, "the window-wide target took the drop");
}

/// A window-wide target that takes every drop of the payload.
struct Anywhere;

impl WindowDropTarget<Payload> for Anywhere {
    type Drop = ();

    fn accept(&self, _: &Payload, _: DropOperation) -> Option<()> {
        Some(())
    }

    fn mark(&self, _: &()) -> DropMark {
        DropMark::Into(Rect::ZERO)
    }
}

/// Takes every drop of the payload over its whole window.
#[derive(Component)]
struct Catch<'a> {
    #[common]
    common: Common,
    seen: &'a RefCell<Seen>,
}

impl Component for Catch<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: CatchStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        SLOT.size()
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if cx.window_drop_target(&Anywhere).is_some() {
            self.seen.borrow_mut().caught += 1;
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

const LIST: Rect = Rect { min: Pos2::new(20.0, 100.0), max: Pos2::new(220.0, 220.0) };

const ROW: f32 = 30.0;

const WINDOW: Rect = Rect { min: Pos2::ZERO, max: Pos2::new(800.0, 600.0) };

/// Where files landed: the row of the list, or the window.
#[derive(Default)]
struct Landed {
    rows: Vec<(usize, Vec<String>)>,
    window: Vec<Vec<String>>,
}

fn names(files: &OsFiles) -> Vec<String> {
    files.files.iter().map(|file| file.name.clone()).collect()
}

/// A drop of files on the row under the pointer; it takes them under a modal layer when it holds `true`.
struct OnRow(bool);

impl DropTarget<OsFiles> for OnRow {
    type Drop = (usize, Vec<String>);

    fn accept(&self, files: &OsFiles, at: Pos2, _: DropOperation) -> Option<Self::Drop> {
        LIST.contains(at).then(|| (((at.y - LIST.min.y) / ROW) as usize, names(files)))
    }

    fn mark(&self, (row, _): &Self::Drop) -> DropMark {
        DropMark::Into(Rect::from_min_size(LIST.min + Vec2::new(0.0, *row as f32 * ROW), Vec2::new(LIST.width(), ROW)))
    }

    fn under_modal(&self) -> bool {
        self.0
    }
}

/// A popup target registers before a modal opens later in the release pass. The release is
/// resolved only after the current layer stack is known, so an older winning target cannot
/// mutate the app underneath the new modal. Without the modal, the same drag is delivered.
#[trial]
fn a_popup_drop_waits_for_the_modal_shown_later_in_its_release_pass() {
    use craft_ui::contract::overlay::{Dismiss, Outside};
    for opens_modal in [false, true] {
        let seen = RefCell::new(Seen::default());
        let modal = Cell::new(false);
        let slot = Cell::new(SLOT);
        let mut frames = Frames::new();
        let mut show = |ui: &mut Ui| {
            Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
            let popup = Overlay::popover().placed(SLOT).dismiss(Dismiss::new().outside(Outside::Keep).focus_left(false).modal(false));
            let props = ContainerProps::new().mount(Mount::Layer(popup));
            Modal { common: Common::new(), props }.id_salt("popup").show(ui, |ui, body| {
                let response = Slot { common: Common::new(), seen: &seen, mark: DropMark::Into(body.rect) }.id_salt("slot").show_at(ui, body.rect);
                slot.set(response.rect);
            });
            if modal.get() {
                let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                Modal { common: Common::new(), props }.id_salt("alert").show(ui, |_, _| {});
            }
        };
        frames.idle(2, &mut show);
        let to = slot.get().center();
        drag_chip_to(&mut frames, to, &mut show);
        frames.idle(1, &mut show);
        assert!(drag::mark(&frames.ctx).is_some(), "popup won before release");
        modal.set(opens_modal);
        frames.frame(vec![release(to)], &mut show);
        assert!(seen.borrow().dropped.is_empty(), "no application mutation in the release pass");
        // The release must remain refused even when the modal no longer shows in the delivery pass.
        modal.set(false);
        frames.idle(2, &mut show);
        assert_eq!(seen.borrow().dropped.len(), usize::from(!opens_modal), "only a target left open at release takes the drop");
    }
}

/// A drop of files anywhere in the window; it takes them under a modal layer when it holds `true`.
struct OnWindow(bool);

struct OnPositionalWindow;

impl WindowDropTarget<OsFiles> for OnPositionalWindow {
    type Drop = Vec<String>;

    fn requires_pointer(&self) -> bool {
        true
    }

    fn accept(&self, files: &OsFiles, _: DropOperation) -> Option<Self::Drop> {
        Some(names(files))
    }

    fn mark(&self, _: &Self::Drop) -> DropMark {
        DropMark::Into(WINDOW)
    }
}

impl WindowDropTarget<OsFiles> for OnWindow {
    type Drop = Vec<String>;

    fn accept(&self, files: &OsFiles, _: DropOperation) -> Option<Self::Drop> {
        Some(names(files))
    }

    fn mark(&self, _: &Self::Drop) -> DropMark {
        DropMark::Into(WINDOW)
    }

    fn under_modal(&self) -> bool {
        self.0
    }
}

/// A list of rows that takes files on a row, with the window as the target of every other drop.
#[derive(Component)]
struct FileList<'a> {
    #[common]
    common: Common,
    landed: &'a RefCell<Landed>,
    /// The targets take files under a modal layer.
    under_modal: bool,
}

#[derive(Component)]
struct RowOnly<'a> {
    #[common]
    common: Common,
    landed: &'a RefCell<Landed>,
}

#[derive(Component)]
struct WindowOnly<'a> {
    #[common]
    common: Common,
    landed: &'a RefCell<Landed>,
}

#[derive(Component)]
struct PositionalWindow<'a> {
    #[common]
    common: Common,
    landed: &'a RefCell<Landed>,
}

impl Component for PositionalWindow<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: PositionalWindowStyleKey) -> PlainStyle {
        PlainStyle::default()
    }
    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        WINDOW.size()
    }
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if let Some(files) = cx.window_drop_target(&OnPositionalWindow) {
            self.landed.borrow_mut().window.push(files);
        }
    }
    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

#[trial]
fn positional_window_waits_for_pointer_to_choose_a_row() {
    let landed = RefCell::new(Landed::default());
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        PositionalWindow { common: Common::new(), landed: &landed }.id_salt("window").show_at(ui, WINDOW);
        RowOnly { common: Common::new(), landed: &landed }.id_salt("rows").show_at(ui, LIST);
    };
    frames.idle(2, &mut show);
    frames.hover_files(&["a.png"]);
    frames.frame(vec![], &mut show);
    frames.idle(2, &mut show);
    frames.drop_files(&["a.png"]);
    frames.frame(vec![], &mut show);
    frames.idle(2, &mut show);
    assert!(landed.borrow().window.is_empty(), "the window waits while the pointer is unknown");
    frames.frame(vec![moved(LIST.center())], &mut show);
    frames.idle(3, &mut show);
    assert_eq!(landed.borrow().rows.len(), 1, "the row under the pointer takes the drop");
    assert!(landed.borrow().window.is_empty());
}

impl Component for WindowOnly<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: WindowOnlyStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        WINDOW.size()
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if let Some(files) = cx.window_drop_target(&OnWindow(false)) {
            self.landed.borrow_mut().window.push(files);
        }
    }
    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Component for RowOnly<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: RowOnlyStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        LIST.size()
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if let Some(row) = cx.drop_target(&OnRow(false)) {
            self.landed.borrow_mut().rows.push(row);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

#[trial]
fn file_drop_uses_the_target_under_the_final_pointer() {
    let landed = RefCell::new(Landed::default());
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        WindowOnly { common: Common::new(), landed: &landed }.id_salt("window").show_at(ui, WINDOW);
        RowOnly { common: Common::new(), landed: &landed }.id_salt("rows").show_at(ui, LIST);
    };
    frames.idle(2, &mut show);
    frames.hover_files(&["a.png"]);
    frames.frame(vec![moved(Pos2::new(400.0, 400.0))], &mut show);
    frames.idle(1, &mut show);
    frames.drop_files(&["a.png"]);
    frames.frame(vec![moved(LIST.center())], &mut show);
    frames.idle(2, &mut show);
    assert_eq!(landed.borrow().rows.len(), 1, "the positional target takes the drop");
    assert!(landed.borrow().window.is_empty(), "the previous window target must not take it");
}

#[trial]
fn file_drop_without_pointer_waits_for_its_target() {
    let landed = RefCell::new(Landed::default());
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        RowOnly { common: Common::new(), landed: &landed }.id_salt("files").show_at(ui, LIST);
    };
    frames.idle(2, &mut show);
    frames.hover_files(&["a.png"]);
    frames.frame(vec![], &mut show);
    frames.drop_files(&["a.png"]);
    frames.frame(vec![], &mut show);
    assert!(landed.borrow().rows.is_empty(), "the position is not known yet");
    frames.frame(vec![moved(LIST.center())], &mut show);
    frames.idle(2, &mut show);
    assert_eq!(landed.borrow().rows.len(), 1, "the drop reaches the row once its position arrives");
    assert!(landed.borrow().window.is_empty(), "the row takes the drop");
}

#[trial]
fn window_file_drop_without_hover_or_pointer_does_not_wait_for_pointer() {
    let landed = RefCell::new(Landed::default());
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        FileList { common: Common::new(), landed: &landed, under_modal: false }.id_salt("files").show_at(ui, LIST);
    };
    frames.idle(2, &mut show);
    frames.drop_files(&["a.png"]);
    frames.frame(vec![], &mut show);
    frames.idle(3, &mut show);
    assert_eq!(landed.borrow().window.len(), 1, "the window receives the drop without a pointer");
}

impl Component for FileList<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: FileListStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        LIST.size()
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if let Some(row) = cx.drop_target(&OnRow(self.under_modal)) {
            self.landed.borrow_mut().rows.push(row);
        }
        if let Some(files) = cx.window_drop_target(&OnWindow(self.under_modal)) {
            self.landed.borrow_mut().window.push(files);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

#[trial]
fn files_that_leave_the_window_end_the_drag_without_a_drop() {
    let landed = RefCell::new(Landed::default());
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        FileList { common: Common::new(), landed: &landed, under_modal: false }.id_salt("files").show_at(ui, LIST);
    };
    frames.idle(2, &mut show);
    frames.hover_files(&["a.png"]);
    frames.frame(vec![moved(LIST.center())], &mut show);
    assert!(drag::active::<OsFiles>(&frames.ctx).is_some(), "hovering files are the active payload");
    frames.leave_files();
    frames.frame(vec![moved(LIST.center())], &mut show);
    assert!(drag::active::<OsFiles>(&frames.ctx).is_none(), "the drag ends when the files leave");
    assert!(landed.borrow().rows.is_empty() && landed.borrow().window.is_empty(), "nothing landed");
}

/// Files that hover in the pass right after a drop start a drag of their own, which their drop ends on the target under
/// the pointer, with or without the pointer moving.
#[trial]
fn files_hovering_right_after_a_drop_drag_and_drop_on_their_own() {
    let landed = RefCell::new(Landed::default());
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        FileList { common: Common::new(), landed: &landed, under_modal: false }.id_salt("files").show_at(ui, LIST);
    };
    let row = |n: usize| LIST.min + Vec2::new(LIST.width() / 2.0, (n as f32 + 0.5) * ROW);
    frames.idle(2, &mut show);
    for (file, events) in [("a.png", vec![moved(row(0))]), ("b.png", vec![moved(row(1))]), ("c.png", vec![])] {
        frames.hover_files(&[file]);
        frames.frame(events, &mut show);
        let held = drag::active::<OsFiles>(&frames.ctx).map(|files| names(&files));
        assert_eq!(held, Some(vec![file.to_owned()]), "the hovering files are the payload, not the last drop's");
        frames.drop_files(&[file]);
        frames.frame(vec![], &mut show);
    }
    frames.frame(vec![], &mut show);
    let on = |n: usize, file: &str| (n, vec![file.to_owned()]);
    assert_eq!(landed.borrow().rows, vec![on(0, "a.png"), on(1, "b.png"), on(1, "c.png")], "each drop lands on its row");
    assert!(drag::active::<OsFiles>(&frames.ctx).is_none(), "the last drop ends the drag");
}

/// A modal layer with an empty body, in the middle of the window.
#[derive(Component)]
#[component(container, unregistered)]
struct Modal {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
}

impl Component for Modal {
    const ROLE: Role = Role::GROUP;
    type Style = craft_ui_test_kit::contract::PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: ModalStyleKey) -> craft_ui_test_kit::contract::PlainStyle {
        craft_ui_test_kit::contract::PlainStyle::min(Vec2::new(120.0, 60.0))
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for Modal {}

/// What a file list whose targets take files `under_modal` took of a file dropped on its first row and one dropped
/// beside it, while a modal layer is open.
fn landed_under_a_modal(under_modal: bool) -> Landed {
    let landed = RefCell::new(Landed::default());
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        FileList { common: Common::new(), landed: &landed, under_modal }.id_salt("files").show_at(ui, LIST);
        let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
        Modal { common: Common::new(), props }.id_salt("alert").show(ui, |_, _| {});
    };
    frames.idle(2, &mut show);
    for (file, at) in [("a.png", LIST.min + Vec2::new(LIST.width() / 2.0, ROW / 2.0)), ("b.png", Pos2::new(LIST.center().x, 500.0))] {
        frames.hover_files(&[file]);
        frames.frame(vec![moved(at)], &mut show);
        frames.frame(vec![], &mut show);
        frames.drop_files(&[file]);
        frames.frame(vec![], &mut show);
        frames.frame(vec![], &mut show);
    }
    landed.into_inner()
}

/// Tb-8 (4): a modal refuses OS files on the layers below it and on the window, unless the target says it takes them
/// there (`DropTarget::under_modal`), as VectorCraft placed files dropped under its alert.
#[trial]
fn files_dropped_under_a_modal_land_only_on_targets_that_take_them_there() {
    let refused = landed_under_a_modal(false);
    assert!(refused.rows.is_empty() && refused.window.is_empty(), "by default the modal refuses the drops");
    let taken = landed_under_a_modal(true);
    assert_eq!(taken.rows, vec![(0, vec!["a.png".to_owned()])], "the row below the modal takes its file");
    assert_eq!(taken.window, vec![vec!["b.png".to_owned()]], "the window takes the file dropped beside the row");
}

/// A drop is judged by the layers of the pass it lands in: a file hovered over a row while a modal is open, then
/// dropped in the pass the modal stops showing in, lands on the row; one dropped in the pass a modal starts showing
/// in is refused.
#[trial]
fn a_drop_follows_the_modal_state_of_its_own_pass() {
    let landed = RefCell::new(Landed::default());
    let modal = std::cell::Cell::new(true);
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        FileList { common: Common::new(), landed: &landed, under_modal: false }.id_salt("files").show_at(ui, LIST);
        if modal.get() {
            let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
            Modal { common: Common::new(), props }.id_salt("alert").show(ui, |_, _| {});
        }
    };
    let row = LIST.min + Vec2::new(LIST.width() / 2.0, ROW / 2.0);
    frames.idle(2, &mut show);
    frames.hover_files(&["a.png"]);
    frames.frame(vec![moved(row)], &mut show);
    frames.frame(vec![], &mut show);
    modal.set(false);
    frames.drop_files(&["a.png"]);
    frames.frame(vec![], &mut show);
    frames.frame(vec![], &mut show);
    assert_eq!(landed.borrow().rows, vec![(0, vec!["a.png".to_owned()])], "the drop in the pass the modal closed lands on the row");

    landed.borrow_mut().rows.clear();
    frames.idle(2, &mut show);
    frames.hover_files(&["b.png"]);
    frames.frame(vec![moved(row)], &mut show);
    frames.frame(vec![], &mut show);
    modal.set(true);
    frames.drop_files(&["b.png"]);
    frames.frame(vec![], &mut show);
    frames.frame(vec![], &mut show);
    assert!(landed.borrow().rows.is_empty(), "the drop in the pass a modal opened is refused: {:?}", landed.borrow().rows);
}

/// Drops a file at a row that a modal's body covers, with the modal gone from the pass of the drop on when it `closes`;
/// the row and the window take files under a modal when `under_modal`. Returns what landed.
fn landed_under_the_modal_body(under_modal: bool, closes: bool) -> Landed {
    let landed = RefCell::new(Landed::default());
    let modal = Cell::new(true);
    let body = Cell::new(Rect::NOTHING);
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        FileList { common: Common::new(), landed: &landed, under_modal }.id_salt("files").show_at(ui, LIST);
        if modal.get() {
            let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal().placed(LIST.expand(40.0))));
            Modal { common: Common::new(), props }.id_salt("alert").show(ui, |_, inside| body.set(inside.rect));
        }
    };
    let row = LIST.min + Vec2::new(LIST.width() / 2.0, ROW / 2.0);
    frames.idle(2, &mut show);
    assert!(body.get().contains(row), "the modal body covers the row's drop point");
    frames.hover_files(&["a.png"]);
    frames.frame(vec![moved(row)], &mut show);
    frames.frame(vec![], &mut show);
    modal.set(!closes);
    frames.drop_files(&["a.png"]);
    frames.frame(vec![], &mut show);
    frames.frame(vec![], &mut show);
    landed.into_inner()
}

/// A row beneath a modal's body takes a file dropped in the pass the modal closes, whether or not it takes files under a
/// modal.
#[trial]
fn a_drop_under_the_modal_body_lands_on_the_row_when_it_closes() {
    for under_modal in [false, true] {
        let landed = landed_under_the_modal_body(under_modal, true);
        assert_eq!(landed.rows, vec![(0, vec!["a.png".to_owned()])], "the row takes the file (under a modal: {under_modal})");
        assert!(landed.window.is_empty(), "the window fallback does not take the row's file (under a modal: {under_modal})");
    }
}

/// A row that takes files under a modal takes none where the open modal's body covers it: the window does.
#[trial]
fn a_drop_on_an_open_modals_body_does_not_land_on_the_row_beneath() {
    let landed = landed_under_the_modal_body(true, false);
    assert!(landed.rows.is_empty(), "the row under the body takes nothing: {:?}", landed.rows);
    assert_eq!(landed.window, vec![vec!["a.png".to_owned()]], "the window takes the file");
}

/// A drop of files anywhere in the window, with each file's content.
struct ReadOnWindow;

impl WindowDropTarget<OsFiles> for ReadOnWindow {
    type Drop = Vec<(String, Option<Vec<u8>>)>;

    fn accept(&self, files: &OsFiles, _: DropOperation) -> Option<Self::Drop> {
        Some(files.files.iter().map(|file| (file.name.clone(), file.bytes.as_deref().map(<[u8]>::to_vec))).collect())
    }

    fn mark(&self, _: &Self::Drop) -> DropMark {
        DropMark::Into(WINDOW)
    }
}

/// The drops a window took: the pass each landed in, with each file's name and content.
type Drops = Vec<(usize, Vec<(String, Option<Vec<u8>>)>)>;

/// A window that takes dropped files with their content, and the pass of its frame each drop landed in.
#[derive(Component)]
struct ReadDrop<'a> {
    #[common]
    common: Common,
    landed: &'a RefCell<Drops>,
    pass: usize,
}

impl Component for ReadDrop<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: ReadDropStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        LIST.size()
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if let Some(files) = cx.window_drop_target(&ReadOnWindow) {
            self.landed.borrow_mut().push((self.pass, files));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// L-54: a web page reads a dropped file's bytes only after the drop, so the drop used to reach its target with no
/// bytes. The drag waits for the read: the drop frame delivers nothing, and the file arrives once, with its bytes, in
/// the first pass after the bytes arrived and all layers of that pass were resolved; a rerun and later frames deliver nothing.
#[trial]
fn a_pathless_drop_is_delivered_once_its_bytes_are_read() {
    let landed = RefCell::new(Vec::new());
    let mut frames = Frames::new();
    let pass = std::cell::Cell::new(0);
    let mut show = |ui: &mut Ui| {
        ReadDrop { common: Common::new(), landed: &landed, pass: pass.get() }.id_salt("window").show_at(ui, LIST);
        pass.set(pass.get() + 1);
    };
    frames.idle(2, &mut show);
    frames.hover_files(&["scan.pdf"]);
    frames.idle(2, &mut show);
    assert!(drag::active::<OsFiles>(&frames.ctx).is_some(), "the hovering file is the active payload");

    frames.read_dropped("scan.pdf", b"%PDF-1.7");
    pass.set(0);
    frames.idle(1, &mut show);
    assert!(landed.borrow().is_empty(), "the drop frame delivers nothing while the file is read");
    assert!(drag::active::<OsFiles>(&frames.ctx).is_some(), "the drag waits for the read");

    pass.set(0);
    frames.idle(1, &mut show);
    assert!(landed.borrow().is_empty(), "the bytes arrival pass still resolves the current layers");
    pass.set(0);
    let mut first = true;
    let passes = frames.frame(Vec::new(), |ui| {
        if std::mem::take(&mut first) {
            craft_ui::runtime::frame::discard_pass(ui.ctx(), "test");
        }
        show(ui);
    });
    assert_eq!(passes, 2, "the delivery frame reruns");
    let delivered = vec![(0, vec![("scan.pdf".to_owned(), Some(b"%PDF-1.7".to_vec()))])];
    assert_eq!(*landed.borrow(), delivered, "the file arrives once, with its bytes, after layer resolution");

    frames.idle(2, &mut show);
    assert_eq!(*landed.borrow(), delivered, "later frames deliver nothing more");
    assert!(drag::active::<OsFiles>(&frames.ctx).is_none(), "the drop ends the drag");
}

/// A browser hands a dropped file over by a relative name, which locates no file, with its bytes. The drop used to keep
/// only that name as a path, so nothing could be opened; it lands with the bytes after the drop pass is resolved.
#[trial]
fn a_drop_by_relative_name_lands_with_its_bytes() {
    let landed = RefCell::new(Vec::new());
    let mut frames = Frames::new();
    let pass = std::cell::Cell::new(0);
    let mut show = |ui: &mut Ui| {
        ReadDrop { common: Common::new(), landed: &landed, pass: pass.get() }.id_salt("window").show_at(ui, LIST);
        pass.set(pass.get() + 1);
    };
    frames.idle(2, &mut show);
    frames.hover_files(&["scan.pdf"]);
    frames.idle(2, &mut show);

    frames.drop_with_bytes("scan.pdf", b"%PDF-1.7");
    pass.set(0);
    frames.idle(1, &mut show);
    assert!(landed.borrow().is_empty(), "the drop pass resolves the current layers");
    frames.idle(1, &mut show);
    let delivered = vec![(1, vec![("scan.pdf".to_owned(), Some(b"%PDF-1.7".to_vec()))])];
    assert_eq!(*landed.borrow(), delivered, "the file lands once, with its bytes, after layer resolution");
    frames.idle(2, &mut show);
    assert_eq!(*landed.borrow(), delivered, "later passes deliver nothing more");
}

/// Where the window's inner rect sits on the desktop in the desktop-pointer trial.
const WINDOW_AT: Pos2 = Pos2::new(100.0, 50.0);

/// Files held over the window target the row under the desktop pointer, which the platform tells while the OS sends
/// the window no pointer events, and drop on it; every pass while they hover asks for the next. Where the platform
/// tells no pointer, the frame's pointer targets.
#[trial]
fn files_over_the_window_are_targeted_at_the_desktop_pointer_while_the_frame_has_none() {
    let landed = RefCell::new(Landed::default());
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    windows.root_info(ViewportInfo { inner_rect: Some(Rect::from_min_size(WINDOW_AT, WINDOW.size())), ..ViewportInfo::default() });
    let frame = |events: Vec<egui::Event>, hovered: Vec<egui::HoveredFile>, dropped: Vec<String>| {
        let _ = windows.frame_with_files(events, vec![], FilesOver::Root, hovered, dropped, |ui| {
            FileList { common: Common::new(), landed: &landed, under_modal: false }.id_salt("files").show_at(ui, LIST);
        });
        windows.ctx.has_requested_repaint()
    };
    let hover = || vec![egui::HoveredFile { path: Some("a.png".into()), ..egui::HoveredFile::default() }];
    let row = |n: usize| Rect::from_min_size(LIST.min + Vec2::new(0.0, n as f32 * ROW), Vec2::new(LIST.width(), ROW));
    for _ in 0..2 {
        frame(vec![], vec![], vec![]);
    }
    let over = WINDOW_AT + row(2).center().to_vec2();
    system.set_pointer(Some([over.x, over.y]));
    for pass in 0..3 {
        assert!(frame(vec![], hover(), vec![]), "frame {pass} with files over the window asks for the next");
    }
    assert!(drag::active::<OsFiles>(&windows.ctx).is_some(), "hovering files are the active payload");
    assert_eq!(drag::mark(&windows.ctx), Some(DropMark::Into(row(2))), "the row under the desktop pointer would take the files");
    frame(vec![], vec![], vec!["a.png".to_owned()]);
    frame(vec![], vec![], vec![]);
    assert_eq!(landed.borrow().rows, vec![(2, vec!["a.png".to_owned()])], "the files dropped on the row under the desktop pointer");
    assert!(landed.borrow().window.is_empty(), "the row took the drop, not the window");
    assert!(drag::active::<OsFiles>(&windows.ctx).is_none(), "the drop ends the drag");

    system.set_pointer(None);
    for _ in 0..2 {
        assert!(!frame(vec![], vec![], vec![]), "idle frames with no hovered files and no events request no repaint");
    }
    frame(vec![], hover(), vec![]);
    assert!(frame(vec![], hover(), vec![]), "hovered files that stay the same still ask for the next frame");
    let first = row(0).center();
    for _ in 0..2 {
        frame(vec![moved(first)], hover(), vec![]);
    }
    assert_eq!(drag::mark(&windows.ctx), Some(DropMark::Into(row(0))), "without a platform pointer the frame's pointer targets");
}

/// A zone target that marks the upper half of the slot and names its mark as an access node.
struct NamedMark;

/// The script key the named mark's node takes.
const MARK_KEY: &str = "script.dropPreview";

impl DropTarget<Payload> for NamedMark {
    type Drop = u32;

    fn accept(&self, payload: &Payload, _: Pos2, _: DropOperation) -> Option<u32> {
        Some(payload.0)
    }

    fn mark(&self, _: &u32) -> DropMark {
        DropMark::Into(Rect::from_min_max(SLOT.min, Pos2::new(SLOT.max.x, SLOT.center().y)))
    }

    fn mark_node(&self, _: &u32) -> Option<(Arc<str>, Label)> {
        Some((Arc::from(MARK_KEY), Label::Static("Drop preview")))
    }
}

/// While a zone target's mark shows, its mark node is in the access tree under its key, at the mark's rect and offering
/// no action; away from the zone the node goes.
#[trial]
fn a_zone_targets_shown_mark_is_a_keyed_read_only_node_at_the_mark() {
    use craft_ui::testing::access::Declared;
    let seen = RefCell::new(Seen::default());
    let mut show = |ui: &mut Ui| {
        Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
        let zone = craft_ui::contract::DropZone::new(ui.layer_id(), SLOT);
        let _ = drag::zone_target(ui, egui::Id::unique("named zone"), zone, &NamedMark);
    };
    let mut frames = Frames::new();
    let (from, open) = (CHIP.center(), Pos2::new(120.0, 200.0));
    frames.frame(vec![moved(from)], &mut show);
    frames.frame(vec![press(from)], &mut show);
    for step in 1..=4 {
        frames.frame(vec![moved(from + (SLOT.center() - from) * (step as f32 / 4.0))], &mut show);
    }
    frames.idle(1, &mut show);
    let tree = frames.tree();
    let nodes = tree.find_key(MARK_KEY);
    assert_eq!(nodes.len(), 1, "the shown mark is one keyed node");
    let mark = NamedMark.mark(&7);
    let DropMark::Into(marked) = mark else { unreachable!("the target marks a rect") };
    let bounds = tree.bounds_of(nodes[0]).expect("the mark node has bounds");
    assert!(bounds.expand(0.5).contains_rect(marked) && marked.expand(0.5).contains_rect(bounds), "the node lies at the mark: {bounds:?}");
    assert_eq!(tree.name_of(nodes[0]), Some("Drop preview"), "the node takes the target's name");
    assert!(!tree.declares_key(nodes[0], Declared::Click) && !tree.declares_key(nodes[0], Declared::Focus), "the node offers no action");
    frames.frame(vec![moved(open)], &mut show);
    frames.idle(1, &mut show);
    assert!(frames.tree().find_key(MARK_KEY).is_empty(), "away from the zone the mark node goes");
    frames.frame(vec![release(open)], &mut show);
}

/// A zone target that sizing runs also draw takes its drop in the real run, however many sizing runs come before it in
/// each pass (LoopCraft: a mixer strip drawn first in a row's sizing runs never received the effect dropped on it).
#[trial]
fn a_zone_target_drawn_in_sizing_runs_too_takes_its_drop() {
    let seen = RefCell::new(Seen::default());
    let (runs, dropped) = (std::cell::Cell::new(0usize), std::cell::Cell::new(None));
    let mut show = |ui: &mut Ui| {
        Chip { common: Common::new(), seen: &seen, preview: DragPreview::None }.id_salt("chip").show_at(ui, CHIP);
        let owner = egui::Id::unique("measured zone");
        runs.set(runs.get() + 1);
        for _ in 0..runs.get() % 3 {
            ui.scope_builder(egui::UiBuilder::new().sizing_pass().invisible(), |ui| {
                let zone = craft_ui::contract::DropZone::new(ui.layer_id(), Rect::from_min_size(SLOT.min, egui::Vec2::ZERO));
                let _ = drag::zone_target(ui, owner, zone, &NamedMark);
            });
        }
        let zone = craft_ui::contract::DropZone::new(ui.layer_id(), SLOT);
        if let Some(drop) = drag::zone_target(ui, owner, zone, &NamedMark) {
            dropped.set(Some(drop));
        }
    };
    let mut frames = Frames::new();
    let from = CHIP.center();
    frames.frame(vec![moved(from)], &mut show);
    frames.frame(vec![press(from)], &mut show);
    for step in 1..=4 {
        frames.frame(vec![moved(from + (SLOT.center() - from) * (step as f32 / 4.0))], &mut show);
    }
    frames.frame(vec![release(SLOT.center())], &mut show);
    frames.idle(2, &mut show);
    assert!(dropped.get().is_some(), "the real run takes the drop");
}
