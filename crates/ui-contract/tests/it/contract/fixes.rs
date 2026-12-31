//! Rules of the pipeline's steps: the order the hooks run in, sizing passes, `measure_in`, activation, ids, focus
//! on a part that goes away, the body size and the ink and app values a body hands down.

use craft_behavior::{Proposal, Sense};
use craft_ui::contract::{
    Common, Component, Container, ContainerProps, Cx, FieldLayout, GlyphLabel, IdSource, LabelKind, MeasureCx, OverlayUi, Overlays as _, PaintUi,
    PartsCx, Props as _, Role, Show as _, ShowContainer as _, SideLabel, Sizing,
};
use craft_ui::runtime::commands::{CommandRef, CommandState};
use craft_ui::runtime::env::{AppValues, EnvValue};
use craft_ui::style::StyleCx;
use craft_ui::testing::contract::{findings, steps};
use craft_ui::testing::focus::named_id;
use craft_ui::testing::memory::scoped;
use craft_ui::testing::{Fixture, Frames, is_measuring, trial};
use craft_ui_test_kit::contract::{PlainStyle, Probe, Seen};
use egui::{Rect, Response, UiBuilder, Vec2};
use std::any::TypeId;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

type Log = RefCell<Vec<&'static str>>;

#[trial]
fn hiding_one_pattern_keeps_other_patterns_automatic_ids() {
    struct FirstPattern;
    struct SecondPattern;

    let first = IdSource::AutoFor(TypeId::of::<FirstPattern>());
    let second = IdSource::AutoFor(TypeId::of::<SecondPattern>());
    let mut frames = Frames::new();
    let seen = RefCell::new(Seen::default());
    let mut previous = None;
    for show_first in [true, false] {
        frames.frame(vec![], |ui| {
            if show_first {
                Probe::new(&seen).id_source(first).show(ui);
                ui.scope_builder(UiBuilder::new().id_salt(TypeId::of::<SecondPattern>()), |ui| Probe::new(&seen).show(ui));
            }
            let a = Probe::new(&seen).id_source(second).show(ui).id;
            let b = Probe::new(&seen).id_source(second).show(ui).id;
            let bare = Probe::new(&seen).show(ui).id;
            assert!(a != b && a != bare && b != bare);
            let current = (a, b, bare);
            if let Some(previous) = previous.replace(current) {
                assert_eq!(current, previous);
            }
        });
    }
}

/// A style-affecting app value the body hands to its children.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, EnvValue, craft_ui::contract::MemoProps)]
#[env(style, root = Tone(1))]
struct Tone(u8);

/// A body that logs every hook the pipeline calls and can hand `Tone` to its body.
#[derive(Component)]
#[component(container, overlay)]
struct Hooked<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    log: &'a Log,
    /// Where the calls of a measuring run go, when the trial tells the runs apart.
    measured: Option<(&'a Log, egui::Context)>,
    tone: Option<u8>,
    inert: bool,
    in_bar: bool,
}

impl<'a> Hooked<'a> {
    fn new(log: &'a Log) -> Self {
        Hooked {
            common: Common::new(),
            props: ContainerProps::new().sizing(Sizing::Content),
            log,
            measured: None,
            tone: None,
            inert: false,
            in_bar: false,
        }
    }

    fn telling_runs_apart(mut self, measured: &'a Log, ctx: &egui::Context) -> Self {
        self.measured = Some((measured, ctx.clone()));
        self
    }

    fn mark(&self, hook: &'static str) {
        match &self.measured {
            Some((measured, ctx)) if is_measuring(ctx) => measured.borrow_mut().push(hook),
            _ => self.log.borrow_mut().push(hook),
        }
    }
}

impl Component for Hooked<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: HookedStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        self.mark("measure");
        Vec2::ZERO
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn inert(&self) -> bool {
        self.inert
    }

    fn parts(&mut self, _: Rect, _: &mut PartsCx<'_, Self>) {
        self.mark("parts");
    }

    fn content_env(&self, _: &Cx<'_, Self>, values: &mut AppValues) {
        self.mark("content_env");
        if let Some(tone) = self.tone {
            values.set(Tone(tone));
        }
        if self.in_bar {
            values.set(craft_ui::contract::InBar(true));
        }
    }

    fn update(&mut self, _: &mut Cx<'_, Self>) {
        self.mark("update");
    }

    fn overlay(&mut self, _: &mut OverlayUi<'_>, _: &mut Cx<'_, Self>) {
        self.mark("overlay");
    }

    fn flags(&self) -> craft_ui::style::Flags {
        self.mark("flags");
        craft_ui::style::Flags::empty()
    }

    fn activated(&self, _: &Cx<'_, Self>) -> bool {
        self.mark("activated");
        false
    }

    fn paint(&mut self, _: &mut PaintUi<'_>, _: &Cx<'_, Self>) {
        self.mark("paint");
    }

    fn paint_over(&mut self, _: &mut PaintUi<'_>, _: &Cx<'_, Self>) {
        self.mark("paint_over");
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        self.mark("finish");
        cx.response.clone()
    }
}

impl Container for Hooked<'_> {}

#[derive(Component)]
struct InertPointer {
    #[common]
    common: Common,
    inert: bool,
}

impl Component for InertPointer {
    const ROLE: Role = Role::BUTTON;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: InertPointerStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(80.0, 30.0)
    }

    fn inert(&self) -> bool {
        self.inert
    }

    fn sense(&self) -> Sense {
        Sense::HOVER | Sense::CLICK
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// An inert leaf that keeps the `cx.rect` its `finish` sees.
#[derive(Component)]
struct InertRect<'a> {
    #[common]
    common: Common,
    seen: &'a Cell<Option<Rect>>,
}

impl Component for InertRect<'_> {
    const ROLE: Role = Role::BUTTON;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: InertRectStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(80.0, 30.0)
    }

    fn inert(&self) -> bool {
        true
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        self.seen.set(Some(cx.rect));
        cx.response.clone()
    }
}

#[trial]
fn an_inert_component_has_a_finite_rect_in_every_layout_direction_and_keeps_a_given_rect() {
    let mut frames = Frames::new();
    let mut checked = [false; 2];
    for (i, layout) in [egui::Layout::right_to_left(egui::Align::Center), egui::Layout::bottom_up(egui::Align::Center)].into_iter().enumerate() {
        frames.frame(vec![], |ui| {
            ui.with_layout(layout, |ui| {
                let (flowed, given) = (Cell::new(None), Cell::new(None));
                InertRect { common: Common::new(), seen: &flowed }.show(ui);
                let at = Rect::from_min_size(ui.max_rect().center(), Vec2::new(40.0, 20.0));
                InertRect { common: Common::new(), seen: &given }.show_at(ui, at);
                if !is_measuring(ui.ctx()) && !ui.is_sizing_pass() {
                    assert!(flowed.get().is_some_and(|rect| rect.is_finite()), "{layout:?}: {:?}", flowed.get());
                    assert_eq!(given.get(), Some(at), "{layout:?}");
                    checked[i] = true;
                }
            });
        });
    }
    assert_eq!(checked, [true; 2]);
}

#[trial]
fn an_inert_bar_member_preserves_the_clip_and_the_next_siblings_visibility() {
    use craft_ui::contract::Scroll;
    use craft_ui::layout::BodyLayout;

    let mut frames = Frames::new();
    let log = Log::default();
    let mut checked = false;
    frames.frame(vec![], |ui| {
        let mut bar = Hooked::new(&log);
        bar.in_bar = true;
        bar.props = bar.props.layout(BodyLayout::row()).scroll(Scroll::horizontal());
        let at = Rect::from_min_size(ui.cursor().min, Vec2::new(200.0, 50.0));
        bar.show_at(ui, at, |ui, _| {
            let clip = ui.clip_rect();
            ui.advance_cursor_after_rect(Rect::from_min_size(ui.cursor().min, Vec2::new(600.0, 30.0)));
            InertPointer { common: Common::new(), inert: true }.show(ui);
            let after = ui.clip_rect();
            let sibling = InertPointer { common: Common::new(), inert: false }
                .show_at(ui, Rect::from_min_size(at.min + Vec2::splat(5.0), Vec2::new(80.0, 30.0)));
            if !is_measuring(ui.ctx()) && !ui.is_sizing_pass() {
                assert_eq!(after, clip);
                assert!(ui.is_rect_visible(sibling.rect), "the visible sibling remains inside the clip");
                checked = true;
            }
        });
    });
    assert!(checked);
}

#[trial]
fn an_inert_leaf_does_not_change_side_label_alignment_or_wrapping() {
    for width in [100.0, 300.0, 600.0] {
        let layout = |inert: bool| {
            let mut frames = Frames::new();
            let log = Log::default();
            let seen = RefCell::new(Seen::default());
            let mut control = Rect::NOTHING;
            let mut show = |ui: &mut egui::Ui| {
                let mut field = Hooked::new(&log).label("Visible control");
                field.props = field.props.label(SideLabel::new());
                let at = Rect::from_min_size(ui.cursor().min, Vec2::new(width, 100.0));
                field.show_at(ui, at, |ui, _| {
                    if inert {
                        InertPointer { common: Common::new(), inert: true }.show(ui);
                    }
                    control = Probe::new(&seen).size(Vec2::new(240.0, 30.0)).id_salt("visible").show(ui).rect;
                });
            };
            frames.idle(3, &mut show);
            let label = frames.texts().iter().find(|text| text.text == "Visible control").expect("the side label paints");
            assert!(control.is_positive() && label.rect.is_positive());
            (control, label.rect, label.baseline, label.elided)
        };
        let without = layout(false);
        if width == 300.0 {
            assert!(without.1.bottom() <= without.0.top(), "the visible control needs a stacked label");
        } else if width == 600.0 {
            assert!(without.1.right() <= without.0.left(), "the label fits beside the visible control");
        }
        assert_eq!(layout(true), without, "width: {width}");
    }
}

/// A composite that paints an `InertPointer` with a side label.
#[derive(Component)]
struct LabelledPainter {
    #[common]
    common: Common,
    inert: bool,
}

impl Component for LabelledPainter {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: LabelledPainterStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::new(300.0, 40.0))
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let side = SideLabel::new();
        ui.labelled("child", cx.rect, "Painted label".into(), side, InertPointer { common: Common::new(), inert: self.inert });
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

#[trial]
fn an_inert_labelled_child_shows_no_label_in_a_body_and_in_a_composite() {
    let shown = |inert: bool| {
        let mut frames = Frames::new();
        let log = Log::default();
        let mut advance = Vec2::ZERO;
        frames.idle(3, |ui| {
            Hooked::new(&log).show(ui, |ui, cx| {
                let start = ui.cursor().min;
                let child = || InertPointer { common: Common::new(), inert };
                cx.labelled(ui, "plain", "Body label".into(), SideLabel::new(), child());
                let sample = InertPointer { common: Common::new(), inert: false };
                cx.labelled_with(ui, "sample", "Sample label".into(), SideLabel::new(), child(), sample);
                advance = ui.cursor().min - start;
            });
            LabelledPainter { common: Common::new(), inert }.show(ui);
        });
        let painted: Vec<String> = frames.texts().iter().map(|text| text.text.clone()).collect();
        (advance.y > 0.0, ["Body label", "Sample label", "Painted label"].map(|label| painted.iter().any(|text| text.starts_with(label))))
    };
    assert_eq!(shown(false), (true, [true; 3]), "live children take room and show their labels");
    assert_eq!(shown(true), (false, [false; 3]), "inert children take no room and show no label");
}

/// An app's change can make a labelled child inert: its label goes with it, as for a child its owner built inert.
#[trial]
fn a_labelled_child_that_a_change_makes_inert_shows_no_label() {
    use craft_ui::contract::Change;

    static INERT: Change<InertPointer> = InertPointer::change("test.inert", |mut child, _| {
        child.inert = true;
        child
    });
    let shown = |changed: bool| {
        let mut frames = Frames::new();
        let log = Log::default();
        let mut advance = Vec2::ZERO;
        frames.idle(3, |ui| {
            let content = |ui: &mut egui::Ui| {
                Hooked::new(&log).show(ui, |ui, cx| {
                    let start = ui.cursor().min;
                    let child = InertPointer { common: Common::new(), inert: false };
                    cx.labelled(ui, "plain", "Body label".into(), SideLabel::new(), child);
                    advance = ui.cursor().min - start;
                });
                LabelledPainter { common: Common::new(), inert: false }.show(ui);
            };
            craft_ui::runtime::env::with_env(
                ui,
                |scope| {
                    if changed {
                        scope.change(&INERT);
                    }
                },
                content,
            );
        });
        let painted: Vec<String> = frames.texts().iter().map(|text| text.text.clone()).collect();
        (advance.y > 0.0, ["Body label", "Painted label"].map(|label| painted.iter().any(|text| text.starts_with(label))))
    };
    assert_eq!(shown(false), (true, [true; 2]), "without the change the children show");
    assert_eq!(shown(true), (false, [false; 2]), "the changed children take no room and show no label");
}

/// The width of a [`Grip`] whose inside label scrubs, and of one whose label does not.
const GRIP_WIDTHS: [f32; 2] = [30.0, 10.0];

/// A control bound to a command that is wider while its inside label scrubs.
#[derive(Component)]
struct Grip {
    #[common]
    common: Common,
    painted: Rc<Cell<Option<bool>>>,
}

impl Component for Grip {
    const ROLE: Role = Role::BUTTON;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: GripStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let scrubs = cx.env.inside_label().is_some_and(|inside| inside.scrubs());
        Vec2::new(if scrubs { GRIP_WIDTHS[0] } else { GRIP_WIDTHS[1] }, 20.0)
    }

    fn paint(&mut self, _: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        self.painted.set(cx.env.inside_label().map(|inside| inside.scrubs()));
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// A composite that measures and paints a [`Grip`] with a scrubbing label inside it.
#[derive(Component)]
struct GripPainter {
    #[common]
    common: Common,
    measured: Rc<Cell<f32>>,
    painted: Rc<Cell<Option<bool>>>,
}

impl GripPainter {
    fn side() -> SideLabel {
        SideLabel::new().kind(LabelKind::Glyph(GlyphLabel::text("W"))).layout(FieldLayout::Inside).scrub(true)
    }

    fn grip(&self) -> Grip {
        Grip { common: Common::new(), painted: Rc::clone(&self.painted) }.command(grip_command())
    }
}

/// The command a [`Grip`] is bound to.
fn grip_command() -> CommandRef {
    CommandRef::new("insideLabelTrial.grip")
}

impl Component for GripPainter {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: GripPainterStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let size = cx.built_labelled("grip", &Self::side(), self.grip(), Proposal::Ideal);
        self.measured.set(size.x);
        size
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        ui.labelled("grip", cx.rect, "Width".into(), Self::side(), self.grip());
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// A composite measures a labelled child with the inside label it paints: one that scrubs only while the child's command
/// is enabled.
#[trial]
fn a_labelled_child_is_measured_with_the_inside_label_it_paints() {
    for enabled in [true, false] {
        let (measured, painted) = (Rc::new(Cell::new(0.0)), Rc::new(Cell::new(None)));
        let (width, scrubs) = (Rc::clone(&measured), Rc::clone(&painted));
        let mut fixture = Fixture::new(move |ui| {
            GripPainter { common: Common::new(), measured: Rc::clone(&width), painted: Rc::clone(&scrubs) }.label("Painter").show(ui);
        });
        fixture.command_state(grip_command(), CommandState::new().enabled(enabled));
        fixture.settle();
        assert_eq!(painted.get(), Some(enabled), "the painted label scrubs while the command is enabled: {enabled}");
        let expected = GRIP_WIDTHS[usize::from(!enabled)];
        assert!((measured.get() - expected).abs() < 0.01, "command enabled {enabled}: measured {}, expected {expected}", measured.get());
    }
}

/// A control with a popup of its own, which opens when `ask` is set.
#[derive(Component)]
#[component(overlay)]
struct PopupOwner<'a> {
    #[common]
    common: Common,
    ask: &'a Cell<bool>,
    runs: &'a Cell<usize>,
}

impl Component for PopupOwner<'_> {
    const ROLE: Role = Role::BUTTON;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: PopupOwnerStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::new(40.0, 20.0))
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let menu = cx.popup("menu");
        if self.ask.take() {
            menu.open(cx);
        }
    }

    fn overlay(&mut self, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, Self>) {
        ui.show(cx.popup("menu"), craft_ui::contract::Overlay::menu(), |_, _| self.runs.set(self.runs.get() + 1));
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// An open layer that turns inert leaves the screen, so the popups opened from inside it close with it: they are not
/// open when the layer is live again.
#[trial]
fn an_open_layer_that_turns_inert_closes_the_popups_opened_from_it() {
    use craft_ui::contract::{Mount, Overlay};

    let mut frames = Frames::new();
    let log = Log::default();
    let (ask, runs, inert) = (Cell::new(false), Cell::new(0), Cell::new(false));
    let mut show = |ui: &mut egui::Ui| {
        let mut modal = Hooked::new(&log).label("Modal").id(egui::Id::unique("modal"));
        modal.inert = inert.get();
        modal.props = modal.props.mount(Mount::Layer(Overlay::modal()));
        modal.show(ui, |ui, _| PopupOwner { common: Common::new(), ask: &ask, runs: &runs }.show(ui));
    };
    frames.idle(3, &mut show);
    ask.set(true);
    frames.idle(20, &mut show);
    assert!(runs.replace(0) > 0, "the popup shows over the live layer");
    inert.set(true);
    frames.idle(3, &mut show);
    inert.set(false);
    // The popup takes the close in the first pass of its owner and may fade out after it.
    frames.idle(20, &mut show);
    runs.set(0);
    frames.idle(3, &mut show);
    assert_eq!(runs.get(), 0, "the popup is closed when the layer is live again");
}

#[trial]
fn an_inert_content_container_neither_measures_its_body_nor_widens_its_parent() {
    for placed in [false, true] {
        let layout = |include: bool| {
            let mut frames = Frames::new();
            let log = Log::default();
            let mut parent = Rect::NOTHING;
            let mut bodies = 0;
            frames.frame(vec![], |ui| {
                let at = Rect::from_min_size(ui.cursor().min, Vec2::new(100.0, 100.0));
                ui.scope_builder(UiBuilder::new().max_rect(at), |ui| {
                    parent = Hooked::new(&log)
                        .show(ui, |ui, _| {
                            InertPointer { common: Common::new(), inert: false }.show(ui);
                            if include {
                                let mut container = Hooked::new(&log);
                                container.inert = true;
                                let body = |ui: &mut egui::Ui, _: &mut craft_ui::contract::BodyCx<'_>| {
                                    bodies += 1;
                                    ui.allocate_space(Vec2::new(800.0, 30.0));
                                };
                                if placed {
                                    container.show_at(ui, at, body);
                                } else {
                                    container.show(ui, body);
                                }
                            }
                        })
                        .output
                        .rect;
                });
            });
            (parent.width(), bodies)
        };
        let (width, bodies) = layout(true);
        assert_eq!(width, layout(false).0, "placed: {placed}");
        assert_eq!(bodies, 0, "placed: {placed}");
    }
}

#[trial]
fn an_inert_container_shown_taking_room_leaves_the_flow_where_it_was() {
    for inert in [false, true] {
        let mut frames = Frames::new();
        let log = Log::default();
        let (mut before, mut after) = (egui::Pos2::ZERO, egui::Pos2::ZERO);
        frames.frame(vec![], |ui| {
            before = ui.cursor().min;
            let rect = Rect::from_min_size(before, Vec2::new(100.0, 40.0));
            let mut container = Hooked::new(&log);
            container.inert = inert;
            container.show_at_taking_room(ui, rect, |_, _| {});
            after = ui.cursor().min;
        });
        if inert {
            assert_eq!(after, before, "an inert container takes no room");
        } else {
            assert!(after.y >= before.y + 40.0, "a shown container takes its rect: {before:?} -> {after:?}");
        }
    }
}

#[trial]
fn explicitly_inert_pointer_leaves_and_containers_have_no_nodes_or_hit_targets() {
    use craft_ui::testing::pointer::moved;
    use egui::{Pos2, Ui};

    for placed in [false, true] {
        let mut frames = Frames::new();
        let log = Log::default();
        let mut responses = Vec::new();
        let rect = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(80.0, 30.0));
        let mut show = |ui: &mut Ui| {
            responses.clear();
            let leaf = InertPointer { common: Common::new(), inert: true }.label("Inert pointer");
            responses.push(if placed { leaf.show_at(ui, rect) } else { leaf.show(ui) });
            let mut container = Hooked::new(&log).label("Inert container");
            container.inert = true;
            let shown = if placed { container.show_at(ui, rect, |_, _| {}) } else { container.show(ui, |_, _| {}) };
            responses.push(shown.output);
        };
        frames.frame(vec![], &mut show);
        frames.frame(vec![moved(rect.center())], &mut show);
        let tree = frames.tree();
        for response in &responses {
            assert!(!tree.has(response.id), "placed: {placed}, {:?}", response.id);
            assert!(!response.interact_rect.is_positive(), "placed: {placed}: {:?}", response.interact_rect);
            assert!(!response.hovered() && !response.contains_pointer(), "placed: {placed}");
        }
    }

    let mut frames = Frames::new();
    let mut response = None;
    frames.frame(vec![], |ui| {
        let rect = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(craft_ui::contract::MAX_EXTENT * 2.0, 30.0));
        response = Some(InertPointer { common: Common::new(), inert: false }.show_at(ui, rect));
    });
    assert_eq!(frames.tree().role(response.unwrap().id), Some(Role::GROUP));
}

#[trial]
fn an_explicitly_inert_modal_does_not_block_the_control_behind_it() {
    use craft_ui::contract::{Mount, Overlay};
    use craft_ui::testing::pointer::moved;

    let mut frames = Frames::new();
    let log = Log::default();
    let rect = Rect::from_min_size(egui::pos2(10.0, 10.0), Vec2::new(80.0, 30.0));
    let mut response = None;
    let mut modal_response = None;
    let mut bodies = 0;
    let mut show = |ui: &mut egui::Ui| {
        response = Some(InertPointer { common: Common::new(), inert: false }.label("Behind modal").show_at(ui, rect));
        let mut modal = Hooked::new(&log).label("Inert modal");
        modal.inert = true;
        modal.props = modal.props.mount(Mount::Layer(Overlay::modal()));
        modal_response = Some(modal.show(ui, |_, _| bodies += 1).output);
    };
    frames.idle(3, &mut show);
    frames.frame(vec![moved(rect.center())], &mut show);
    let response = response.unwrap();
    let modal = modal_response.unwrap();
    assert!(response.hovered() && response.contains_pointer());
    assert!(frames.tree().has(response.id));
    assert!(!frames.tree().has(modal.id));
    assert!(!modal.rect.is_positive() && !modal.interact_rect.is_positive());
    assert_eq!(bodies, 0);
    assert!(!log.borrow().contains(&"paint"));
}

#[trial]
fn an_explicitly_inert_inline_dialog_does_not_take_tab_focus() {
    use craft_ui::runtime::focus::FocusPolicy;
    use craft_ui::testing::focus::is_focused;
    use craft_ui::testing::input::key_press;

    let mut frames = Frames::new();
    let log = Log::default();
    let live = egui::Id::unique("live control");
    let hidden = egui::Id::unique("inert dialog");
    let seen = RefCell::new(Seen::default());
    let mut show = |ui: &mut egui::Ui| {
        let mut dialog = Hooked::new(&log).id(hidden);
        dialog.inert = true;
        dialog.props = dialog.props.focus(FocusPolicy::DIALOG);
        dialog.show(ui, |_, _| panic!("an inert dialog must not run its body"));
        Probe::new(&seen).id(live).sense(Sense::FOCUS | Sense::CLICK).show(ui);
    };
    frames.idle(3, &mut show);
    frames.frame(vec![key_press(egui::Key::Tab, egui::Modifiers::NONE)], &mut show);
    assert!(!is_focused(&frames.ctx, hidden));
    assert!(is_focused(&frames.ctx, live));
}

#[trial]
fn an_explicitly_inert_reorder_header_does_not_capture_the_stacking_keys() {
    use craft_ui::contract::{DragBand, HeaderRegion};
    use craft_ui::runtime::focus::{FocusTarget, request};
    use craft_ui::testing::focus::is_focused;
    use craft_ui::testing::input::key_press;

    for inert in [false, true] {
        let mut frames = Frames::new();
        let log = Log::default();
        let seen = RefCell::new(Seen::default());
        let field = named_id("field in section");
        let going_inert = Cell::new(false);
        let reached = Cell::new(false);
        let mut show = |ui: &mut egui::Ui| {
            let mut section = Hooked::new(&log).id(named_id("reorder section"));
            section.inert = going_inert.get();
            section.props = section.props.header(HeaderRegion::new().band(DragBand::Reorder));
            section.show(ui, |ui, _| {
                Probe::new(&seen).id(field).sense(Sense::FOCUS | Sense::CLICK).show(ui);
            });
            let pressed = |event: &egui::Event| matches!(event, egui::Event::Key { key: egui::Key::CloseBracket, pressed: true, .. });
            reached.set(reached.get() || ui.input(|i| i.events.iter().any(pressed)));
        };
        frames.idle(2, &mut show);
        request(&frames.ctx, FocusTarget::Id(field));
        frames.idle(2, &mut show);
        assert!(is_focused(&frames.ctx, field), "the field in the section has focus");
        going_inert.set(inert);
        frames.idle(1, &mut show);
        reached.set(false);
        frames.frame(vec![key_press(egui::Key::CloseBracket, egui::Modifiers::COMMAND)], &mut show);
        assert_eq!(reached.get(), inert, "inert: {inert}: a live section holds Cmd+], an inert one leaves it to egui");
    }
}

#[trial]
fn hooks_run_in_pipeline_order_with_the_body_between_paint_and_paint_over() {
    let mut frames = Frames::new();
    let log: Log = RefCell::new(Vec::new());
    let measured: Log = RefCell::new(Vec::new());
    frames.frame(vec![], |ui| {
        log.borrow_mut().clear();
        measured.borrow_mut().clear();
        let ctx = ui.ctx().clone();
        Hooked::new(&log).telling_runs_apart(&measured, &ctx).show(ui, |ui, _| {
            let into = if is_measuring(ui.ctx()) { &measured } else { &log };
            into.borrow_mut().push("body");
        });
    });
    assert_eq!(
        *log.borrow(),
        ["measure", "parts", "update", "overlay", "flags", "paint", "content_env", "body", "paint_over", "activated", "finish"],
        "the real run"
    );
    let mut order = ["content_env", "body", "measure"].into_iter();
    assert!(!measured.borrow().is_empty(), "the measuring run called the hooks");
    assert!(
        measured.borrow().iter().all(|call| order.any(|allowed| allowed == *call)),
        "a measuring run calls only content_env, body, measure, in this order: {:?}",
        measured.borrow()
    );
}

/// A sizing pass of the parent `Ui` allocates the size and runs nothing else.
#[trial]
fn a_sizing_pass_registers_nothing_and_its_id_is_the_real_passs() {
    let sized_id = {
        let mut frames = Frames::new();
        let seen = RefCell::new(Seen::default());
        let mut id = None;
        frames.frame(vec![], |ui| {
            id = Some(ui.scope_builder(UiBuilder::new().sizing_pass(), |ui| Probe::new(&seen).show(ui)).inner.id);
        });
        assert_eq!(seen.borrow().updates, 0, "a sizing pass runs no update");
        id
    };
    let mut frames = Frames::new();
    let seen = RefCell::new(Seen::default());
    let mut real_id = None;
    frames.frame(vec![], |ui| {
        real_id = Some(scoped(ui, |ui| Probe::new(&seen).show(ui)).id);
    });
    assert_eq!(sized_id, real_id, "the Auto ordinal of a sizing pass is the real pass's");

    // The id a sizing pass used is free for the real show in the same pass.
    let mut frames = Frames::new();
    let seen = RefCell::new(Seen::default());
    let shared = named_id("shared");
    frames.frame(vec![], |ui| {
        ui.scope_builder(UiBuilder::new().sizing_pass(), |ui| Probe::new(&seen).id(shared).show(ui));
        Probe::new(&seen).id(shared).show(ui);
    });
    assert!(findings(&frames.ctx).is_empty(), "a sizing pass registers no id: {:?}", findings(&frames.ctx));
}

/// A leaf whose width follows `Tone`.
#[derive(Component)]
struct Chip {
    #[common]
    common: Common,
}

impl Component for Chip {
    const ROLE: Role = Role::None;
    type Style = PlainStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: ChipStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::splat(f32::from(cx.env::<Tone>().0) * 10.0))
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

#[trial]
fn a_style_value_set_in_content_env_changes_a_body_childs_style() {
    let mut frames = Frames::new();
    let log: Log = RefCell::new(Vec::new());
    let (mut outside, mut inside) = (0.0, 0.0);
    frames.frame(vec![], |ui| {
        outside = Chip { common: Common::new() }.id_salt("outside").show(ui).rect.width();
        let mut body = Hooked::new(&log).id_salt("scoped");
        body.tone = Some(5);
        body.show(ui, |ui, _| inside = Chip { common: Common::new() }.id_salt("inside").show(ui).rect.width());
    });
    assert!(inside > outside, "the body's child read the body's value: {outside} -> {inside}");
}

/// A fixture pays for pipeline step records only when the caller inspects a region.
#[trial]
fn the_step_log_is_kept_only_for_an_inspected_region() {
    let mut fixture = Frames::new();
    let seen = RefCell::new(Seen::default());
    fixture.frame(Vec::new(), |ui| {
        Probe::new(&seen).show(ui);
    });
    let id = seen.borrow().id.expect("the probe ran");
    assert!(steps(&fixture.ctx, id).is_empty(), "an ordinary fixture frame has no step log");
    fixture.frame(Vec::new(), |ui| {
        craft_ui::runtime::inspect::record(ui, egui::Id::unique("inspect probe"), |ui| Probe::new(&seen).show(ui));
    });
    assert!(!steps(&fixture.ctx, seen.borrow().id.expect("the inspected probe ran")).is_empty());

    let app = Frames::new();
    let seen = RefCell::new(Seen::default());
    let mut output = app.ctx.run_ui(craft_ui::testing::windows::RawInput::default(), |ui| {
        Probe::new(&seen).show(ui);
    });
    output.textures_delta.clear();
    let id = seen.borrow().id.expect("the probe ran");
    assert!(steps(&app.ctx, id).is_empty(), "an app frame records no steps");
}

/// A component whose declaration says the pipeline need not run its parts hook.
#[derive(Component)]
struct NoParts<'a> {
    #[common]
    common: Common,
    calls: &'a std::cell::Cell<usize>,
    declare: bool,
}

impl Component for NoParts<'_> {
    const ROLE: Role = Role::None;
    const PARTS: bool = false;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: NoPartsStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::splat(20.0))
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        self.calls.set(self.calls.get() + 1);
        if self.declare {
            cx.part(craft_behavior::PartKey::new("unexpected"), rect);
        }
    }

    fn paint(&mut self, _: &mut PaintUi<'_>, _: &Cx<'_, Self>) {}

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

#[trial]
fn a_component_declaring_no_parts_skips_the_parts_hook() {
    let mut frames = Frames::new();
    let calls = std::cell::Cell::new(0);
    frames.frame(vec![], |ui| {
        NoParts { common: Common::new(), calls: &calls, declare: false }.show(ui);
    });
    assert_eq!(calls.get(), 0, "the parts hook is skipped on ordinary runs");
}

#[trial]
fn parts_declaration_checks_report_bad_components_and_restore_nested_checks() {
    use craft_ui::testing::contract::check_parts_declarations;
    let calls = std::cell::Cell::new(0);
    let show = || {
        Frames::new().frame(vec![], |ui| {
            NoParts { common: Common::new(), calls: &calls, declare: true }.show(ui);
        });
    };
    let outer = check_parts_declarations(|| {
        show();
        let inner = check_parts_declarations(show);
        assert!(inner.iter().any(|name| name.contains("NoParts")), "{inner:?}");
        show();
    });
    assert!(outer.len() >= 2 && outer.iter().all(|name| name.contains("NoParts")), "{outer:?}");

    let panic = std::panic::catch_unwind(|| check_parts_declarations(|| panic!("guard test")));
    assert!(panic.is_err());
    let before = calls.get();
    show();
    assert_eq!(calls.get(), before, "the check is disabled after unwinding");
}

#[derive(Component)]
struct FocusParts {
    #[common]
    common: Common,
}

impl Component for FocusParts {
    const ROLE: Role = Role::None;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: FocusPartsStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::splat(20.0))
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        cx.part(craft_behavior::PartKey::new("first"), rect).focusable();
        cx.part(craft_behavior::PartKey::new("second"), rect).focusable();
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

#[trial]
fn inspector_places_synthetic_focus_parts_after_each_owner() {
    let mut frames = Frames::new();
    let mut recorded = None;
    let mut ids = Vec::new();
    frames.frame(vec![], |ui| {
        let (shown, record) = craft_ui::runtime::inspect::record(ui, named_id("focus-region"), |ui| {
            ["one", "two"].map(|salt| FocusParts { common: Common::new() }.id_salt(salt).show(ui).id)
        });
        ids = shown.to_vec();
        recorded = record;
    });
    let record = recorded.expect("real pass was recorded");
    let mut stops = Vec::new();
    for id in ids {
        let owner = record.elements.iter().position(|element| element.id == id && element.part.is_none()).unwrap();
        let parts = &record.elements[owner + 1..owner + 3];
        assert!(parts.iter().all(|part| part.id == id && part.part.is_some() && part.facts.is_none()), "{parts:?}");
        stops.extend(parts.iter().map(|part| part.stop.expect("part is a focus stop")));
    }
    stops.sort_unstable();
    assert_eq!(stops, [1, 2, 3, 4]);
}

/// The optional setter accepts both a value and its removal without wrapping either one.
#[derive(craft_ui::contract::Props)]
struct OptionalSetter {
    /// The optional value.
    #[prop(optional)]
    value: Option<String>,
}

#[craft_ui::testing::trial]
fn an_optional_prop_setter_can_set_and_clear_its_value() {
    let value = OptionalSetter { value: None }.value(Some("set".to_owned()));
    assert!(value.value.is_some());
    assert!(value.value(None).value.is_none());
}
