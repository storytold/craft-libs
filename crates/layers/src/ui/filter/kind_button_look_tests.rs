//! Filter-only paint states, driven through the public bar rather than the button's style function.

use craft_layers::ui::filter::{FilterBy, FilterKind, LayerFilter, LayerFilterBar, SmartKind};
use craft_theme::{Contrast, Mode, Rgba, relative_luminance};
use craft_ui::contract::Bind;
use craft_ui::runtime::env::Env;
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, Event, Pos2, Rect, Shape, Stroke};
use std::cell::RefCell;
use std::rc::Rc;

const PIXEL: &str = "Filter for pixel layers";
const LINKED: &str = "Filter for smart objects linked locally";

fn rig(mode: Mode, by: FilterBy) -> (Fixture, Rc<RefCell<LayerFilter>>) {
    let mut initial = LayerFilter::default();
    initial.by = by;
    let filter = Rc::new(RefCell::new(initial));
    let shown = Rc::clone(&filter);
    let mut fixture = Fixture::new(move |ui| {
        let _ = LayerFilterBar::new(Bind::bound(&mut *shown.borrow_mut())).show(ui);
    });
    fixture.theme(mode, Contrast::Standard).settle();
    (fixture, filter)
}

/// The last fill and outline on the entire button, excluding its icon and the keyboard focus ring.
fn plate(shapes: &[Shape], rect: Rect) -> (Color32, Stroke) {
    let mut fill = Color32::TRANSPARENT;
    let mut stroke = Stroke::NONE;
    for shape in shapes {
        if let Shape::Rect(shape) = shape
            // A well's fill snaps to physical pixels; its state outline uses the logical bounds.
            && (shape.rect.min - rect.min).length() < 0.75
            && (shape.rect.max - rect.max).length() < 0.75
        {
            if shape.fill.a() > 0 {
                fill = shape.fill;
            }
            if shape.stroke.color.a() > 0 && shape.stroke.width > 0.0 {
                stroke = shape.stroke;
            }
        }
    }
    (fill, stroke)
}

fn paint(fixture: &mut Fixture, name: &str, events: Vec<Event>) -> (Color32, Stroke) {
    let rect = fixture.by_label(name).expect("the named filter control").rect;
    let shapes = fixture.frame_shapes_with(events);
    plate(&shapes, rect)
}

#[trial]
fn kind_filter_paints_neutral_pressed_and_selected_plates_in_both_modes() {
    for mode in [Mode::Dark, Mode::Light] {
        let (mut fixture, filter) = rig(mode, FilterBy::Kind);
        let pixel = fixture.by_label(PIXEL).expect("pixel toggle");
        assert_eq!(paint(&mut fixture, PIXEL, vec![]), (Color32::TRANSPARENT, Stroke::NONE), "off has no box");

        // Hover matches this bar's dropdown, rather than the generic ghost toggle's accent style.
        let dropdown = fixture.by_label("Filter type").expect("filter dropdown");
        fixture.frame(vec![moved(dropdown.rect.center())]).advance(1.0).settle();
        let dropdown_hover = paint(&mut fixture, "Filter type", vec![]);
        fixture.frame(vec![moved(pixel.rect.center())]).advance(1.0).settle();
        assert_eq!(paint(&mut fixture, PIXEL, vec![]), dropdown_hover);

        // Read the down frame itself: selection feedback must not wait for release or an animation.
        let pressed = paint(&mut fixture, PIXEL, vec![press(pixel.rect.center())]);
        assert!(filter.borrow().kinds.is_empty(), "press previews, release commits");
        let env = Env::of_root(fixture.ctx());
        let colors = &env.tokens.color;
        assert!(relative_luminance(Rgba::from(pressed.0)) < relative_luminance(colors.surface.panel), "selection is darker than the panel");
        assert_eq!(Rgba::from(pressed.1.color), colors.line.control_edge, "selection has the neutral control edge");

        fixture.frame(vec![release(pixel.rect.center())]).settle();
        assert_eq!(filter.borrow().kinds, [FilterKind::Pixel]);
        assert_eq!(paint(&mut fixture, PIXEL, vec![]), pressed, "selected hover does not brighten the plate");
        fixture.frame(vec![moved(Pos2::new(700.0, 500.0))]).settle();
        assert_eq!(paint(&mut fixture, PIXEL, vec![]), pressed, "selected rest keeps the same plate");
    }
}

#[trial]
fn filter_slots_touch_and_release_outside_cancels_for_kind_and_smart_objects() {
    for (by, names) in [
        (
            FilterBy::Kind,
            vec![PIXEL, "Filter for adjustment layers", "Filter for type layers", "Filter for shape layers", "Filter for smart objects"],
        ),
        (FilterBy::SmartObject, vec![LINKED, "Filter for linked smart objects that are missing", "Filter for embedded smart objects"]),
    ] {
        let (mut fixture, filter) = rig(Mode::Dark, by);
        let slots: Vec<_> = names.iter().map(|name| fixture.by_label(name).expect("filter slot").rect).collect();
        for pair in slots.windows(2) {
            let [left, right] = pair else { unreachable!("windows of two") };
            assert!((right.left() - left.right()).abs() < 0.1, "adjacent filter slots touch");
            assert_eq!(left.size(), right.size(), "slots retain one pitch");
        }
        let first = slots.first().expect("at least one slot");
        let outside = Pos2::new(700.0, 500.0);
        fixture.frame(vec![moved(first.center())]).settle();
        let pressed = paint(&mut fixture, names[0], vec![press(first.center())]);
        assert!(pressed.0.a() > 0 && pressed.1.color.a() > 0, "both filter types show the down plate");
        fixture.frame(vec![moved(outside)]).frame(vec![release(outside)]).advance(1.0).settle();
        assert!(filter.borrow().kinds.is_empty() && filter.borrow().smart.is_empty(), "a drag out does not toggle");
        assert_eq!(paint(&mut fixture, names[0], vec![]), (Color32::TRANSPARENT, Stroke::NONE));

        fixture.frame(vec![moved(first.center())]).frame(vec![press(first.center())]).frame(vec![release(first.center())]).settle();
        match by {
            FilterBy::Kind => assert_eq!(filter.borrow().kinds, [FilterKind::Pixel]),
            FilterBy::SmartObject => assert_eq!(filter.borrow().smart, [SmartKind::Linked]),
            _ => unreachable!("only the two filter button rows"),
        }
    }
}

fn glyph_bounds(shapes: &[Shape], rect: Rect) -> Option<Rect> {
    fn walk(shape: &Shape, rect: Rect, best: &mut Option<Rect>) {
        match shape {
            Shape::Vec(list) => list.iter().for_each(|s| walk(s, rect, best)),
            Shape::Rect(shape) if shape.fill_texture_id() != egui::TextureId::default() && rect.contains_rect(shape.rect) => {
                if best.is_none_or(|b| shape.rect.width() > b.width()) {
                    *best = Some(shape.rect);
                }
            }
            Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => {
                let bounds = mesh.calc_bounds();
                if rect.contains_rect(bounds) && best.is_none_or(|b| bounds.width() > b.width()) {
                    *best = Some(bounds);
                }
            }
            _ => {}
        }
    }
    let mut best = None;
    for shape in shapes {
        walk(shape, rect, &mut best);
    }
    best
}

#[trial]
fn kind_filter_glyphs_use_tool_scale_and_fit_their_slots() {
    for (by, names) in [
        (
            FilterBy::Kind,
            vec![PIXEL, "Filter for adjustment layers", "Filter for type layers", "Filter for shape layers", "Filter for smart objects"],
        ),
        (FilterBy::SmartObject, vec![LINKED, "Filter for linked smart objects that are missing", "Filter for embedded smart objects"]),
    ] {
        let (mut fixture, _) = rig(Mode::Dark, by);
        let env = Env::of_root(fixture.ctx());
        let small_glyph = env.tokens.size.icon.glyph_sm;
        let shapes = fixture.frame_shapes();
        for name in names {
            let slot = fixture.by_label(name).expect("filter slot").rect;
            let glyph = glyph_bounds(&shapes, slot).unwrap_or_else(|| panic!("{name} painted a glyph inside {slot:?}"));
            assert!(glyph.width() > small_glyph, "{name}: glyph width {} must exceed small control mark {small_glyph}", glyph.width());
            assert!(slot.contains_rect(glyph), "{name}: glyph {glyph:?} must stay inside slot {slot:?}");
        }
    }
}
