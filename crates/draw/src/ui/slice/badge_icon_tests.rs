//! The icons a slice's badge carries after its number (storytold/photocraft#26611).

use super::{SliceItem, SliceOrigin, SliceOverlay};
use craft_behavior::CanvasView;
use craft_behavior::kurbo::{Point, Rect};
use craft_theme::Srgba;
use craft_ui::canvas::{CanvasSpace, with_canvas_space};
use craft_ui::contract::Show as _;
use craft_ui::testing::trial;
use egui::{Color32, Pos2, RawInput, Shape, Vec2};

/// One painted badge: its filled rectangle, its number, what else is painted on it, and everything the overlay paints
/// that is not inside it (`strays`), so an icon painted past the badge's edge shows as a change there.
#[derive(Debug)]
struct Badge {
    rect: egui::Rect,
    fill: Color32,
    number: egui::Rect,
    marks: Vec<egui::Rect>,
    strays: Vec<egui::Rect>,
}

/// Every shape the overlay paints for the one slice of `item`'s place and size, on a canvas at 100 % whose document
/// origin is the screen's.
fn leaves(item: &SliceItem, selected: bool) -> Vec<Shape> {
    let room = egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 200.0));
    let view = CanvasView::new(room, Point::new(150.0, 100.0), 1.0);
    let items = [item.clone()];
    let ctx = egui::Context::default();
    let mut output = ctx.run_ui(RawInput { screen_rect: Some(room), ..Default::default() }, |ui| {
        with_canvas_space(ui, CanvasSpace::new(view, 1.0), |ui| {
            let overlay = SliceOverlay::new("Slices", &items).color(Srgba::rgb(0.2, 0.4, 0.6));
            let overlay = if selected { overlay.selected_slice(item.number) } else { overlay };
            overlay.show_at(ui, room);
        });
    });
    output.textures_delta.clear();
    let mut pending: Vec<&Shape> = output.shapes.iter().map(|entry| &entry.shape).collect();
    let mut leaves = Vec::new();
    while let Some(shape) = pending.pop() {
        match shape {
            Shape::Vec(children) => pending.extend(children),
            Shape::PaintChunk(children) => pending.extend(children.iter().map(|entry| &entry.shape)),
            Shape::Noop => {}
            leaf => leaves.push(leaf.clone()),
        }
    }
    leaves
}

/// Where everything but text is painted for that slice.
fn untexted(item: &SliceItem, selected: bool) -> Vec<egui::Rect> {
    leaves(item, selected).iter().filter(|shape| !matches!(shape, Shape::Text(_))).map(Shape::visual_bounding_rect).collect()
}

/// The badge of that slice, if the overlay paints one.
fn badge(item: &SliceItem, selected: bool) -> Option<Badge> {
    let leaves = leaves(item, selected);
    let number = leaves.iter().find(|shape| matches!(shape, Shape::Text(_)))?.visual_bounding_rect();
    let (rect, fill) = leaves.iter().find_map(|shape| match shape {
        Shape::Rect(rect) if rect.fill != Color32::TRANSPARENT && rect.rect.contains_rect(number) => Some((rect.rect, rect.fill)),
        _ => None,
    })?;
    let (marks, strays) = leaves
        .iter()
        .filter(|shape| !matches!(shape, Shape::Text(_)))
        .map(|shape| shape.visual_bounding_rect())
        .filter(|mark| *mark != rect)
        .partition(|mark| rect.expand(0.5).contains_rect(*mark));
    Some(Badge { rect, fill, number, marks, strays })
}

/// A slice with room for any badge.
fn roomy(origin: SliceOrigin) -> SliceItem {
    SliceItem::new(1, (origin != SliceOrigin::Auto).then_some(1), Rect::new(20.0, 20.0, 220.0, 120.0), origin)
}

/// The image icon follows the number and the link icon follows the image icon (or the number, when it is alone), each
/// inside a badge that grew for it, on a user and an auto slice alike; the badge keeps its fill, and a slice that asks
/// for no icon has none.
#[trial]
fn a_badge_icon_follows_the_number_inside_a_badge_that_grew_for_it() {
    for origin in [SliceOrigin::User, SliceOrigin::Auto] {
        for selected in [false, true] {
            let case = format!("{origin:?}, selected {selected}");
            let painted = |item: SliceItem| badge(&item, selected);
            let (Some(plain), Some(image), Some(both)) =
                (painted(roomy(origin)), painted(roomy(origin).image_icon(true)), painted(roomy(origin).image_icon(true).link_icon(true)))
            else {
                panic!("{case}: a roomy slice has its badge");
            };
            assert!(plain.marks.is_empty(), "{case}: no icon unless asked for: {plain:?}");
            assert!(!image.marks.is_empty(), "{case}: the image icon is painted: {image:?}");
            assert!(image.marks.iter().all(|mark| mark.left() > image.number.right()), "{case}: the image icon follows the number: {image:?}");
            assert!(image.rect.width() > plain.rect.width(), "{case}: the badge grows for the image icon");
            let image_end = image.marks.iter().map(|mark| mark.right()).fold(f32::MIN, f32::max);
            let link: Vec<_> = both.marks.iter().filter(|mark| mark.left() > image_end).collect();
            assert!(!link.is_empty(), "{case}: the link icon follows the image icon: {both:?}");
            assert_eq!(both.marks.len(), image.marks.len() + link.len(), "{case}: the link icon adds nothing before itself: {both:?}");
            assert!(image.marks.iter().all(|mark| both.marks.contains(mark)), "{case}: the image icon stays where it was: {both:?}");
            assert!(both.rect.width() > image.rect.width(), "{case}: the badge grows for the link icon");
            // The link icon alone takes the place the image icon would have had, in a badge grown for one icon.
            let Some(alone) = painted(roomy(origin).link_icon(true)) else { panic!("{case}: a roomy slice has its badge") };
            let by_left = |marks: Vec<egui::Rect>| {
                let mut marks = marks;
                marks.sort_by(|a, b| a.left().total_cmp(&b.left()));
                marks
            };
            let (link, lone) = (by_left(link.into_iter().copied().collect()), by_left(alone.marks.clone()));
            assert_eq!(lone.len(), link.len(), "{case}: the link icon alone is the link icon, not the image icon: {alone:?}");
            assert_ne!(lone, by_left(image.marks.clone()), "{case}: the link icon alone is not drawn as the image icon: {alone:?}");
            let shift = link[0].left() - lone[0].left();
            assert!(shift > 0.0 && lone[0].left() > alone.number.right(), "{case}: the link icon alone moves up to the number: {alone:?}");
            for (lone, link) in lone.iter().zip(&link) {
                assert!((lone.translate(Vec2::new(shift, 0.0)).min - link.min).length() < 0.01, "{case}: the same icon, moved: {alone:?}");
                assert!((lone.size() - link.size()).length() < 0.01, "{case}: the same icon, moved: {alone:?}");
            }
            assert_eq!(alone.rect, image.rect, "{case}: one icon, one icon's room");
            for badge in [&image, &both, &alone] {
                assert_eq!((badge.rect.min, badge.rect.height(), badge.fill), (plain.rect.min, plain.rect.height(), plain.fill), "{case}");
                assert_eq!(badge.number, plain.number, "{case}: the number stays where it was");
                assert_eq!(badge.strays, plain.strays, "{case}: an icon is painted inside its badge only: {badge:?}");
            }
        }
    }
}

/// A layer slice that asks for no icon keeps its one square after the number.
#[trial]
fn a_layer_badge_without_icons_keeps_its_square() {
    let Some(layer) = badge(&roomy(SliceOrigin::Layer), false) else { panic!("a roomy slice has its badge") };
    let [square] = layer.marks[..] else { panic!("one mark: {layer:?}") };
    assert!((square.width() - square.height()).abs() < 0.01 && square.left() > layer.number.right(), "{layer:?}");
    let Some(with_image) = badge(&roomy(SliceOrigin::Layer).image_icon(true), false) else { panic!("a roomy slice has its badge") };
    assert!(with_image.marks.contains(&square), "the square stays where it was under an icon: {with_image:?}");
    let image: Vec<_> = with_image.marks.iter().filter(|mark| **mark != square).collect();
    assert!(!image.is_empty() && image.iter().all(|mark| mark.left() > square.right()), "the image icon follows the square: {with_image:?}");
    assert_eq!(with_image.strays, layer.strays, "the image icon is painted inside its badge only: {with_image:?}");
}

/// The icons count in the room a badge needs, and a slice too small for them keeps its number: it leaves out the link
/// icon first, then the image icon, and a slice too small for the number alone has no badge.
#[trial]
fn a_slice_too_small_for_its_icons_keeps_its_number() {
    let asked = |item: SliceItem| item.image_icon(true).link_icon(true);
    let (Some(plain), Some(image), Some(both)) = (
        badge(&roomy(SliceOrigin::Auto), false),
        badge(&roomy(SliceOrigin::Auto).image_icon(true), false),
        badge(&asked(roomy(SliceOrigin::Auto)), false),
    ) else {
        panic!("a roomy slice has its badge");
    };
    // A slice as wide as the middle of two badges holds the narrower one and not the wider one.
    let between = |narrow: &Badge, wide: &Badge| {
        let width = f64::from((narrow.rect.width() + wide.rect.width()) / 2.0).round();
        SliceItem::new(1, None, Rect::new(20.0, 20.0, 20.0 + width, 120.0), SliceOrigin::Auto)
    };
    // An icon left out is not painted at all, past the badge's edge either: the slice paints what it would have
    // painted had it asked for the icons it holds only.
    let slice = between(&image, &both);
    let (Some(no_link), Some(unasked)) = (badge(&asked(slice.clone()), false), badge(&slice.image_icon(true), false)) else {
        panic!("a slice that holds the image icon has its badge")
    };
    assert_eq!((no_link.rect, &no_link.marks), (image.rect, &image.marks), "only the link icon is left out");
    assert_eq!(no_link.strays, unasked.strays, "the link icon left out is not painted: {no_link:?}");
    let slice = between(&plain, &image);
    let (Some(number), Some(unasked)) = (badge(&asked(slice.clone()), false), badge(&slice, false)) else {
        panic!("a slice that holds the number has its badge")
    };
    assert_eq!((number.rect, &number.marks), (plain.rect, &plain.marks), "both icons are left out");
    assert_eq!(number.strays, unasked.strays, "the icons left out are not painted: {number:?}");
    let narrow = f64::from(plain.rect.width() / 2.0);
    let slice = SliceItem::new(1, None, Rect::new(20.0, 20.0, 20.0 + narrow, 120.0), SliceOrigin::Auto);
    assert!(badge(&asked(slice.clone()), false).is_none(), "a slice too small for the number has no badge");
    assert_eq!(untexted(&asked(slice.clone()), false), untexted(&slice, false), "and no icon without one");
}
