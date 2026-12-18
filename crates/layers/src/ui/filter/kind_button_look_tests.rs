//! Filter-only paint states, driven through the public bar rather than the button's style function.

use craft_behavior::IconId;
use craft_layers::ui::filter::{FilterBy, FilterKind, LayerFilter, LayerFilterBar, SmartKind};
use craft_theme::{Contrast, Mode, Rgba, relative_luminance};
use craft_ui::contract::Bind;
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::env::Env;
use craft_ui::sections::{FooterAction, FooterBar};
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, Event, Pos2, Rect, Shape, Stroke};
use std::cell::RefCell;
use std::rc::Rc;

const PIXEL: &str = "Filter for pixel layers";
const LINKED: &str = "Filter for smart objects linked locally";
const LIBRARY: &str = "Filter for smart objects linked in library";

fn rig(mode: Mode, by: FilterBy) -> (Fixture, Rc<RefCell<LayerFilter>>) {
    let mut initial = LayerFilter::default();
    initial.by = by;
    let filter = Rc::new(RefCell::new(initial));
    let shown = Rc::clone(&filter);
    let mut fixture = Fixture::new(move |ui| {
        let _ = LayerFilterBar::new(Bind::bound(&mut *shown.borrow_mut())).show(ui);
    });
    fixture.rounded_theme().theme(mode, Contrast::Standard).settle();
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
        let dropdown = fixture.by_label("Kind filter type").expect("filter dropdown");
        fixture.frame(vec![moved(dropdown.rect.center())]).advance(1.0).settle();
        let dropdown_hover = paint(&mut fixture, "Kind filter type", vec![]);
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
        (
            FilterBy::SmartObject,
            vec![
                LIBRARY,
                LINKED,
                "Filter for linked smart objects that are out of date",
                "Filter for linked smart objects that are missing",
                "Filter for embedded smart objects",
            ],
        ),
    ] {
        let (mut fixture, filter) = rig(Mode::Dark, by);
        let slots: Vec<_> = names.iter().map(|name| fixture.by_label(name).expect("filter slot").rect).collect();
        for pair in slots.windows(2) {
            let [left, right] = pair else { unreachable!("windows of two") };
            assert!((right.left() - left.right()).abs() < 0.1, "adjacent filter slots touch");
            assert_eq!(left.size(), right.size(), "slots retain one pitch");
        }
        for slot in &slots {
            assert!(slot.width() >= 24.0 && slot.height() >= 24.0, "a touching slot is at least the 24 x 24 minimum target: {slot:?}");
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
            FilterBy::SmartObject => assert_eq!(filter.borrow().smart, [SmartKind::Library]),
            _ => unreachable!("only the two filter button rows"),
        }
    }
}

/// The extent of what `shapes` paint inside `rect` other than its plate and outlines: the slot's glyph.
fn glyph_extent(shapes: &[Shape], rect: Rect) -> egui::Vec2 {
    let mut glyph = Rect::NOTHING;
    for shape in shapes {
        let bounds = shape.visual_bounding_rect();
        if !matches!(shape, Shape::Rect(_)) && rect.contains_rect(bounds) {
            glyph = glyph.union(bounds);
        }
    }
    glyph.size()
}

#[trial]
fn kind_glyphs_read_as_large_as_panel_footer_actions() {
    const NEW_LAYER: &str = "New layer";
    // Each footer action shows the first slot's own glyph, so the comparison is of size, not of icon art.
    for (by, first, icon) in [(FilterBy::Kind, PIXEL, "image"), (FilterBy::SmartObject, LINKED, "link")] {
        let mut initial = LayerFilter::default();
        initial.by = by;
        let filter = RefCell::new(initial);
        let mut fixture = Fixture::new(move |ui| {
            let _ = LayerFilterBar::new(Bind::bound(&mut *filter.borrow_mut())).show(ui);
            let _ = FooterBar::actions([FooterAction::new(IconSpec::svg(IconId::new(icon)), NEW_LAYER)]).show_footer(ui);
        });
        fixture.settle();
        let slot = fixture.by_label(first).expect("filter slot").rect;
        let action = fixture.by_label(NEW_LAYER).expect("footer action").rect;
        let shapes = fixture.frame_shapes_with(vec![]);
        let (glyph, footer) = (glyph_extent(&shapes, slot), glyph_extent(&shapes, action));
        assert!(footer.min_elem() > 0.0, "the footer action paints a glyph");
        assert!(glyph.min_elem() >= footer.min_elem(), "a filter glyph ({glyph:?}) is no smaller than a footer action's ({footer:?})");
        assert!(slot.contains_rect(Rect::from_center_size(slot.center(), glyph)), "the glyph stays inside its touching slot");
    }
}

#[trial]
fn a_larger_app_icon_size_keeps_the_filter_slot_pitch() {
    let slot = |sizes: Option<&[u8]>| {
        let (mut fixture, _) = rig(Mode::Dark, FilterBy::Kind);
        if let Some(sizes) = sizes {
            let mut root = craft_ui::runtime::env::RootEnv::default();
            root.sizes = std::sync::Arc::new(craft_theme::AppSizes::parse(sizes).expect("the sizes parse"));
            fixture.root(root).settle();
        }
        fixture.by_label(PIXEL).expect("pixel toggle").rect.size()
    };
    let shipped = slot(None);
    let larger = slot(Some(br#"{"all":{"size.icon.md":32,"size.icon.lg":32}}"#));
    assert!(larger.x > 0.0 && larger.y > 0.0, "the slot is laid out");
    assert_eq!(larger, shipped, "a larger icon size does not widen the touching slots");
}
