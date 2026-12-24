//! A popover that fills its panel (`Popover::fill_panel`): as wide as the panel its opener is in, less the panel's
//! padding, whatever its content is wide. Outside a panel it sizes itself as any popover does.

use craft_behavior::overlay::{Align, Side};
use craft_behavior::{CanvasTransform, keyed};
use craft_i18n::Direction;
use craft_ui::buttons::Button;
use craft_ui::contract::overlay::{Anchor, Place};
use craft_ui::contract::{Bind, LeastWidth, Pad, PaintUi, Props as _, Show as _, ShowCollection as _, ShowContainer as _};
use craft_ui::graph::{Node, NodeGraph, NodeId, NodeKind};
use craft_ui::layout_components::Stack;
use craft_ui::popover::Popover;
use craft_ui::runtime::env::Env;
use craft_ui::style::SurfaceKind;
use craft_ui::testing::snapshot::layer_rects;
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, Ui, Vec2, pos2, vec2};
use std::cell::Cell;
use std::rc::Rc;

const SNAP: f32 = 1.0;
const SHORT: &str = "Sans serif";
const LONG: &str = "Families with a very long name that is wider than any panel in these tests is, so the line has to be cut to fit";

/// How a scene differs from a filling popover with short content in a panel 320 points wide.
#[derive(Clone, Copy)]
struct Scene {
    fills: bool,
    /// The surface of the container round the opener.
    surface: SurfaceKind,
    /// The container's left edge and width.
    at: (f32, f32),
    line: &'static str,
    most: bool,
    resizable: bool,
    /// The scale and the offset of a transformed container between the panel and the opener.
    through: Option<(f32, Vec2)>,
    /// The popover is placed beside the panel instead of at its opener.
    beside: bool,
}

const FILTERS: Scene =
    Scene { fills: true, surface: SurfaceKind::Panel, at: (100.0, 320.0), line: SHORT, most: false, resizable: false, through: None, beside: false };

/// What a scene shows: the container's rect, the opener's, the popover's and its line's, and the panel padding.
#[derive(Clone, Copy, Debug)]
struct Shown {
    panel: Rect,
    opener: Rect,
    popover: Rect,
    line: Rect,
    pad: f32,
}

/// A fixture of the scene `scene` holds, and what its last frame showed.
fn fixture(scene: &Rc<Cell<Scene>>) -> (Fixture, Rc<Cell<Shown>>) {
    let empty = Shown { panel: Rect::NOTHING, opener: Rect::NOTHING, popover: Rect::NOTHING, line: Rect::NOTHING, pad: 0.0 };
    let (seen, scene) = (Rc::new(Cell::new(empty)), Rc::clone(scene));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let Scene { fills, surface, at: (left, width), line, most, resizable, through, beside } = scene.get();
        let area = Rect::from_min_size(pos2(left, 20.0), vec2(width, 300.0));
        let mut shown = Shown { panel: area, pad: Env::of(ui).tokens.space.pad.regular, ..empty };
        let mut filters = |ui: &mut Ui| {
            let opener = Button::new("Filters").show(ui);
            shown.opener = opener.rect;
            let popover = Popover::new("Filters", Bind::given(true)).opened_by(&opener).resizable(resizable);
            let popover = if most { popover.max_width(LeastWidth::Popover) } else { popover };
            let popover = if fills { popover.fill_panel() } else { popover };
            let place = Place::anchored(Anchor::Panel, Side::End, Align::Start);
            let popover = if beside { popover.overlay(|overlay| overlay.place(place).opener_anchor(Anchor::Panel)) } else { popover };
            let output = popover.show(ui, |ui, _| {
                shown.line = Button::new(line).show(ui).rect;
            });
            shown.popover = output.output.response.rect;
        };
        Stack::new().fill().surface(surface).pad(Pad::Regular).show_at(ui, area, |ui, _| match through {
            Some((scale, offset)) => {
                Stack::new().transform(CanvasTransform::new(scale, offset)).show(ui, |ui, _| filters(ui));
            }
            None => filters(ui),
        });
        if !ui.is_sizing_pass() {
            out.set(shown);
        }
    });
    fixture.room(Vec2::new(900.0, 600.0));
    (fixture, seen)
}

fn show(scene: Scene) -> Shown {
    let (mut fixture, seen) = fixture(&Rc::new(Cell::new(scene)));
    fixture.settle();
    seen.get()
}

/// Whether the popover stands the panel's padding in from both of the panel's sides.
fn fills(shown: &Shown) -> bool {
    let column = shown.panel.x_range().shrink(shown.pad);
    shown.pad > 0.0 && (shown.popover.left() - column.min).abs() <= SNAP && (shown.popover.right() - column.max).abs() <= SNAP
}

/// Content narrower than the panel and content wider than it both show in a popover as wide as the panel, and a most
/// width does not narrow it. Without the option the popover takes its content's width.
#[trial]
fn a_filling_popover_is_as_wide_as_its_panel_whatever_it_holds() {
    let short = show(FILTERS);
    assert!(fills(&short), "short content: {short:?}");
    assert!(short.popover.top() >= short.opener.bottom(), "it hangs below its opener: {short:?}");
    let long = show(Scene { line: LONG, ..FILTERS });
    assert!(fills(&long), "long content: {long:?}");
    assert!(long.line.is_positive() && long.popover.expand(SNAP).contains_rect(long.line), "the long line stays inside: {long:?}");
    let wide = (100.0, 600.0);
    assert!(fills(&show(Scene { at: wide, most: true, ..FILTERS })), "a most width does not narrow it");
    let plain = show(Scene { fills: false, ..FILTERS });
    assert!(plain.popover.is_positive() && !fills(&plain), "a popover without the option fits its content: {plain:?}");
}

/// The popover fills the panel at interface scale 2 and in a right-to-left layout.
#[trial]
fn a_filling_popover_fills_its_panel_at_twice_the_scale_and_right_to_left() {
    let (mut fixture, seen) = fixture(&Rc::new(Cell::new(FILTERS)));
    fixture.pixels_per_point(2.0).settle();
    assert!(fills(&seen.get()), "at two pixels per point: {:?}", seen.get());
    fixture.direction(Direction::Rtl).settle();
    assert!(fills(&seen.get()), "right to left: {:?}", seen.get());
}

/// An open popover follows its panel when the panel gets wider, and keeps to the window where the panel leaves it.
#[trial]
fn a_filling_popover_follows_its_panel_and_stays_in_the_window() {
    let scene = Rc::new(Cell::new(FILTERS));
    let (mut fixture, seen) = fixture(&scene);
    fixture.settle();
    let before = seen.get();
    scene.set(Scene { at: (100.0, 480.0), ..FILTERS });
    fixture.settle();
    let after = seen.get();
    assert!(fills(&after) && after.popover.width() > before.popover.width() + SNAP, "it grew with the panel: {before:?} to {after:?}");
    for at in [(700.0, 400.0), (-180.0, 400.0)] {
        scene.set(Scene { at, ..FILTERS });
        fixture.settle();
        let cut = seen.get();
        let layers = layer_rects(fixture.ctx());
        assert!(cut.popover.is_positive() && !layers.is_empty(), "the popover shows: {cut:?}");
        for rect in layers.into_iter().chain([cut.popover]) {
            assert!(rect.left() >= -SNAP && rect.right() <= 900.0 + SNAP, "{rect:?} stays in the window: {cut:?}");
            assert!(rect.left() >= cut.panel.left() && rect.right() <= cut.panel.right(), "{rect:?} stays in the panel: {cut:?}");
        }
    }
}

/// A moved or zoomed container between the panel and the opener changes neither the column the popover fills nor the
/// panel a popover is placed beside.
#[trial]
fn a_popover_finds_its_panel_through_a_transformed_container() {
    let still = show(Scene { fills: false, beside: true, ..FILTERS });
    assert!(still.popover.left() >= still.panel.right(), "it stands beside the panel: {still:?}");
    for through in [(1.0, vec2(40.0, 12.0)), (2.0, Vec2::ZERO), (0.5, vec2(30.0, 0.0))] {
        let shown = show(Scene { through: Some(through), line: LONG, ..FILTERS });
        assert!(fills(&shown), "{through:?}: {shown:?}");
        assert!(shown.popover.expand(SNAP).contains_rect(shown.line), "{through:?}: the long line stays inside: {shown:?}");
        let beside = show(Scene { through: Some(through), fills: false, beside: true, ..FILTERS });
        assert_eq!(beside.popover, still.popover, "{through:?}: beside the panel");
    }
}

/// The popover of a node's controls fills the panel round the graph, whatever the graph's zoom and pan are.
#[trial]
fn a_popover_in_a_zoomed_graph_fills_the_panel_round_it() {
    struct Filters {
        popover: Cell<Rect>,
    }

    impl NodeKind for Filters {
        fn title(&self) -> &str {
            "Filters"
        }

        fn controls(&self, ui: &mut PaintUi<'_>, rect: Rect) -> Option<()> {
            let side = Rect::from_min_size(rect.min, vec2(60.0, 20.0));
            let opener = ui.child("open", side, Button::new("Filters"));
            let popover = Popover::new("Filters", Bind::given(true)).opened_by(&opener).fill_panel();
            let output = ui.container("filters", side, popover, |ui, _| Button::new(SHORT).show(ui).rect);
            self.popover.set(output.output.response.rect);
            None
        }
    }

    let empty = Shown { panel: Rect::NOTHING, opener: Rect::NOTHING, popover: Rect::NOTHING, line: Rect::NOTHING, pad: 0.0 };
    for (zoom, pan) in [(1.0, Vec2::ZERO), (1.0, vec2(40.0, 10.0)), (0.5, vec2(20.0, 0.0)), (1.5, vec2(-10.0, 5.0))] {
        let seen = Rc::new(Cell::new(empty));
        let out = Rc::clone(&seen);
        let mut fixture = Fixture::new(move |ui| {
            let panel = Rect::from_min_size(pos2(100.0, 20.0), vec2(320.0, 300.0));
            let pad = Env::of(ui).tokens.space.pad.regular;
            let kind = Filters { popover: Cell::new(Rect::NOTHING) };
            Stack::new().fill().surface(SurfaceKind::Panel).pad(Pad::Regular).show_at(ui, panel, |ui, _| {
                let ids = [NodeId::new(0)];
                let (kinds, rects): ([&dyn NodeKind; 1], _) = ([&kind], [Rect::from_min_size(pos2(20.0, 20.0), vec2(100.0, 60.0))]);
                let graph = NodeGraph::new(&rects, &kinds, &[]).label("Graph").zoom(CanvasTransform::new(zoom, pan));
                let _ = graph.show_items(ui, &keyed(&ids, |id: &NodeId| *id), &mut |id, _| Node::new(*id, kinds[id.0 as usize]));
            });
            if !ui.is_sizing_pass() {
                out.set(Shown { panel, popover: kind.popover.get(), pad, ..empty });
            }
        });
        fixture.room(Vec2::new(900.0, 600.0)).settle();
        assert!(fills(&seen.get()), "zoom {zoom}, pan {pan:?}: {:?}", seen.get());
    }
}

/// Outside a panel and on a resizable popover the option does nothing: the popover is where and as wide as one
/// without it.
#[trial]
fn the_option_does_nothing_outside_a_panel_or_on_a_resizable_popover() {
    for scene in [Scene { surface: SurfaceKind::Canvas, ..FILTERS }, Scene { resizable: true, ..FILTERS }] {
        let (with, without) = (show(scene), show(Scene { fills: false, ..scene }));
        assert!(without.popover.is_positive(), "the popover shows: {without:?}");
        assert_eq!(with.popover, without.popover, "the option changed nothing");
    }
}
