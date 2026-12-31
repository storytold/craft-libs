//! The focus ring in the header of a docked panel group.

use craft_behavior::dock::DockEdge;
use craft_ui::contract::ShowContainer as _;
use craft_ui::docking::{DockCommands, DockGroup, PanelKey, PanelTitle, Titles};
use craft_ui::menu::PanelRow;
use craft_ui::runtime::commands::CommandRef;
use craft_ui::testing::{Fixture, access, trial};
use egui::{Color32, Key, Modifiers, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2};

/// The header's Tab stops of `group` in order, each with whether its focus ring is on top: drawn, and under no fill.
fn header_rings(group: impl for<'a> Fn(DockGroup<'a, usize>) -> DockGroup<'a, usize> + 'static) -> Vec<(String, bool)> {
    let panels = vec![PanelTitle::new(PanelKey::new(1), "Color"), PanelTitle::new(PanelKey::new(2), "Swatches")];
    let mut fixture = Fixture::new(move |ui| {
        let shown = DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[0].key)
            .menu(|| vec![PanelRow::Command(CommandRef::from(DockCommands::ClosePanel))]);
        group(shown).show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(420.0, 200.0)), |_, _| ());
    });
    fixture.settle();
    let mut stops: Vec<(String, bool)> = Vec::new();
    for _ in 0..8 {
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        let shapes = fixture.frame_shapes();
        let tree = fixture.tree();
        let Some(label) = access::name(tree, tree.focused_key()).map(str::to_owned) else { break };
        let Some(stop) = fixture.by_label(&label).filter(|_| stops.iter().all(|(seen, _)| *seen != label)) else { break };
        stops.push((label, ring_on_top(&shapes, stop.rect)));
    }
    stops
}

/// Whether a focus ring (a visible stroke at least two points wide, wider than a border) lies around `part` and no later
/// opaque fill covers any of its stroke.
pub(super) fn ring_on_top(shapes: &[Shape], part: Rect) -> bool {
    let ring = shapes.iter().enumerate().rev().find_map(|(at, shape)| match shape {
        Shape::Rect(rect) => {
            let visible = rect.stroke.width >= 2.0 && rect.stroke.color.a() > 0;
            let around = rect.rect.expand(4.0).contains_rect(part) && part.expand(4.0).contains_rect(rect.rect);
            (visible && around).then_some((at, rect))
        }
        _ => None,
    });
    let Some((at, ring)) = ring else { return false };
    // The stroke lies between these two rects.
    let outer = ring.visual_bounding_rect();
    let inner = outer.shrink(ring.stroke.width);
    let covers = |shape: &Shape| match shape {
        Shape::Rect(rect) if rect.fill.is_opaque() => {
            let shared = rect.rect.intersect(outer);
            shared.is_positive() && !inner.contains_rect(shared)
        }
        _ => false,
    };
    !shapes[at..].iter().any(covers)
}

#[trial]
fn a_later_fill_over_any_of_the_stroke_hides_the_ring() {
    let part = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::splat(24.0));
    let outer = part.expand(2.0);
    let ring = Shape::rect_stroke(outer, 0.0, Stroke::new(2.0, Color32::WHITE), StrokeKind::Inside);
    let fill = |rect: Rect| Shape::rect_filled(rect, 0.0, Color32::BLACK);
    let (left, right) = outer.split_left_right_at_fraction(0.5);
    let (top, _) = outer.split_top_bottom_at_y(part.top());

    assert!(ring_on_top(&[fill(outer), ring.clone()], part), "a fill under the ring");
    assert!(!ring_on_top(&[ring.clone(), fill(outer)], part), "one fill over all of it");
    assert!(!ring_on_top(&[ring.clone(), fill(left), fill(right)], part), "two fills that cover it together");
    assert!(!ring_on_top(&[ring.clone(), fill(top)], part), "a fill over one side");
    assert!(ring_on_top(&[ring.clone(), fill(part)], part), "a fill inside the stroke");
    assert!(ring_on_top(&[ring, fill(outer.translate(Vec2::new(outer.width(), 0.0)))], part), "a fill beside it");
}

#[trial]
fn every_header_button_the_keyboard_reaches_shows_its_focus_ring() {
    let flyout = header_rings(|group| group.float_button().collapse_button(Some(DockEdge::Start)));
    let after_the_tab: Vec<(&str, bool)> = flyout.iter().skip(1).map(|(label, ring)| (label.as_str(), *ring)).collect();
    assert_eq!(after_the_tab, [("Move tab group", true), ("Float", true), ("Collapse panel to icon", true), ("Panel Menu", true)]);

    let titled = header_rings(|group| group.titled());
    assert_eq!(titled, [("Color".to_owned(), true), ("Panel Menu".to_owned(), true)]);
}

#[trial]
fn a_mouse_press_hides_the_focus_ring_of_a_header_button() {
    let panels = vec![PanelTitle::new(PanelKey::new(1), "Color")];
    let mut fixture = Fixture::new(move |ui| {
        let group = DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[0].key).float_button();
        group.show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(420.0, 200.0)), |_, _| ());
    });
    fixture.settle();
    let float = fixture.by_label("Float").expect("the Float button");
    for _ in 0..8 {
        if fixture.tree().focused_key() == float.node {
            break;
        }
        fixture.key(Key::Tab, Modifiers::NONE).settle();
    }
    assert_eq!(fixture.tree().focused_key(), float.node, "Tab reaches Float");
    assert!(ring_on_top(&fixture.frame_shapes(), float.rect), "Tab shows the ring");
    fixture.press(&float).settle();
    assert!(!ring_on_top(&fixture.frame_shapes(), float.rect), "a press hides it");
    fixture.release(&float).settle();
    assert!(!ring_on_top(&fixture.frame_shapes(), float.rect), "it stays hidden after the release");
}
