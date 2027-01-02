//! The bounds of nodes a scrolling body shows only in part, or not at all.

use craft_behavior::PartKey;
use craft_ui::contract::{Access, Common, Component, ContainerProps, Cx, PaintUi, Props as _, Role, Scroll, Show as _, ShowContainer as _};
use craft_ui::primitives::TextRun;
use craft_ui::style::StyleCx;
use craft_ui::testing::layout::{Block, in_region};
use craft_ui::testing::{Fixture, trial};
use craft_ui_test_kit::body::Slab;
use craft_ui_test_kit::contract::{PlainStyle, Probe, Seen};
use egui::accesskit::{self, NodeId, TextDirection, TreeUpdate};
use egui::{Pos2, Rect, Response, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// The scrolling body's region.
const VIEW: Rect = Rect::from_min_max(Pos2::new(10.0, 10.0), Pos2::new(210.0, 110.0));
/// The region under it, which a control fills.
const BELOW: Rect = Rect::from_min_max(Pos2::new(10.0, 110.0), Pos2::new(210.0, 210.0));

/// A control past the end of a scrolling body's view is not painted, and the bounds the platform gets for its node stay
/// inside the view: a hit test on the control shown under the view finds that control, not the hidden one laid out
/// beneath it. A control the view shows whole keeps its rect as its bounds, and the trials' tree keeps every node's
/// laid-out rect.
#[trial]
fn a_control_scrolled_out_of_view_has_no_bounds_over_the_control_beside_the_view() {
    let seen: Rc<[RefCell<Seen>; 3]> = Rc::new(Default::default());
    let shown = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let [first, hidden, below] = &*shown;
        in_region(ui, VIEW, |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("panel").show(ui, |ui, _| {
                Probe::new(first).label("First").id_salt("first").show(ui);
                Block::new(Vec2::new(VIEW.width(), VIEW.height())).show(ui);
                Probe::new(hidden).label("Hidden").id_salt("hidden").show(ui);
            });
        });
        in_region(ui, BELOW, |ui| {
            Probe::new(below).label("Below").size(BELOW.size()).id_salt("below").show(ui);
        });
    });
    fixture.settle();
    let [first, hidden, below] = &*seen;
    let key = |seen: &RefCell<Seen>| {
        let id = seen.borrow().id.unwrap_or_else(|| panic!("the probe ran"));
        fixture.node_of(id).unwrap_or_else(|| panic!("the probe has a node")).node
    };
    let platform =
        |seen: &RefCell<Seen>| fixture.platform_tree().bounds_of(key(seen)).unwrap_or_else(|| panic!("the platform gets the probe's bounds"));
    let (first_rect, hidden_rect, below_rect) = (first.borrow().rect, hidden.borrow().rect, below.borrow().rect);
    assert!(
        hidden_rect.intersects(below_rect) && hidden_rect.min.y >= VIEW.max.y,
        "the trial lays the hidden control out past the view, over the control below: hidden {hidden_rect:?}, below {below_rect:?}"
    );
    assert_eq!(platform(first), first_rect, "a control shown whole keeps its rect as its bounds");
    let bounds = platform(hidden);
    let overlap = bounds.intersect(below_rect);
    assert!(
        overlap.width() <= 0.0 || overlap.height() <= 0.0,
        "the hidden control's bounds {bounds:?} do not cover the control below {below_rect:?}"
    );
    assert!(VIEW.contains_rect(bounds), "the hidden control's bounds {bounds:?} stay inside the view {VIEW:?}");
    assert_eq!(platform(below), below_rect, "the control below keeps its rect as its bounds");
    let laid_out = fixture.tree().bounds_of(key(hidden));
    assert_eq!(laid_out, Some(hidden_rect), "the trials' tree keeps the hidden control's laid-out rect");
}

/// A line of static text, named by its label.
#[derive(craft_ui::contract::Component)]
struct Words {
    #[common]
    common: Common,
}

impl Component for Words {
    const ROLE: Role = Role::LABEL;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: WordsStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        ui.draw().text(cx.content_rect, &TextRun::new(cx.resolved.label));
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        // Two characters 10 wide whose left edges the layout puts 20 and 60 from the line's left edge.
        access.node(LINE.at(0), Role::TEXT_RUN).text_run("שם", vec![20.0, 60.0], vec![10.0, 10.0], true).bounds(cx.content_rect);
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// The part of [`Words`] that holds its line.
const LINE: PartKey = PartKey::new("line");

/// A text run's node, whether it reads right to left, and each character's span across the screen in character order.
type Spans = (NodeId, bool, Vec<(f64, f64)>);

/// The [`Spans`] of the text runs of `update`, read as AccessKit reads a run: positions count from the edge the text
/// starts at.
fn character_spans(update: &TreeUpdate) -> Vec<Spans> {
    update
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == accesskit::Role::TextRun)
        .filter_map(|(id, node)| {
            let (bounds, positions, widths) = (node.bounds()?, node.character_positions()?, node.character_widths()?);
            let rtl = node.text_direction() == Some(TextDirection::RightToLeft);
            let spans = positions
                .iter()
                .zip(widths)
                .map(|(&at, &width)| {
                    let (at, width) = (f64::from(at), f64::from(width));
                    if rtl { (bounds.x1 - at - width, bounds.x1 - at) } else { (bounds.x0 + at, bounds.x0 + at + width) }
                })
                .collect();
            Some((*id, rtl, spans))
        })
        .collect()
}

/// A right-to-left run that a clip cuts on both sides keeps each character where the layout put it, in the trials'
/// laid-out tree and in the clipped bounds the platform gets.
#[trial]
fn a_clipped_right_to_left_run_keeps_each_character_in_place() {
    const AT: Rect = Rect::from_min_max(Pos2::new(10.0, 10.0), Pos2::new(110.0, 40.0));
    const CLIP: Rect = Rect::from_min_max(Pos2::new(25.0, 0.0), Pos2::new(85.0, 100.0));
    let mut fixture = Fixture::new(|ui| {
        ui.scope(|ui| {
            ui.set_clip_rect(CLIP);
            Words { common: Common::new() }.label("Words").show_at(ui, AT);
        });
    });
    fixture.settle();
    let laid_out = character_spans(fixture.tree().update());
    let platform = character_spans(fixture.platform_tree().update());
    let placed = vec![(30.0, 40.0), (70.0, 80.0)];
    let [(id, true, spans)] = &laid_out[..] else { panic!("the text has one right-to-left run: {laid_out:?}") };
    assert_eq!(spans, &placed, "the run puts each character where the layout did");
    let Some((_, _, clipped)) = platform.iter().find(|(other, ..)| other == id) else { panic!("the platform gets the run {id:?}") };
    let bounds = fixture.platform_tree().update().nodes.iter().find(|(other, _)| other == id).and_then(|(_, node)| node.bounds());
    assert_eq!(bounds.map(|bounds| (bounds.x0, bounds.x1)), Some((25.0, 85.0)), "the platform's run is clipped on both sides");
    assert_eq!(clipped, &placed, "the clip keeps each character of the run in place");
}

/// A clip that cuts through characters of a run gives the platform only the part of each character inside the run's
/// clipped bounds, so no character's span reaches past the clip.
#[trial]
fn a_clip_through_characters_keeps_their_spans_inside_the_run() {
    const AT: Rect = Rect::from_min_max(Pos2::new(10.0, 10.0), Pos2::new(110.0, 40.0));
    const CLIP: Rect = Rect::from_min_max(Pos2::new(35.0, 0.0), Pos2::new(75.0, 100.0));
    let mut fixture = Fixture::new(|ui| {
        ui.scope(|ui| {
            ui.set_clip_rect(CLIP);
            Words { common: Common::new() }.label("Words").show_at(ui, AT);
        });
    });
    fixture.settle();
    let platform = character_spans(fixture.platform_tree().update());
    let [(_, true, clipped)] = &platform[..] else { panic!("the platform gets one right-to-left run: {platform:?}") };
    assert_eq!(clipped, &vec![(35.0, 40.0), (70.0, 75.0)], "each character's span is cut at the clip");
}
