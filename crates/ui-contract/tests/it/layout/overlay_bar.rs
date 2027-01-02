//! A scroll body with an overlay bar (`Scroll::overlay`): the content keeps the whole view, the bar lies in the
//! container's end padding, and it shows only while the pointer is over the container, or also at rest with
//! `Scroll::at_rest`.

use crate::body::kept_axis::sideways;
use craft_behavior::{PartKey, Sense};
use craft_ui::contract::{ContainerProps, FooterRegion, Pad, Props as _, Scroll, Show as _, ShowContainer as _, Sizing, scroll_position};
use craft_ui::layout::BodyLayout;
use craft_ui::runtime::env::{Direction, with_env};
use craft_ui::testing::layout::in_region;
use craft_ui::testing::{Fixture, Frames, pointer, trial};
use craft_ui_test_kit::body::Slab;
use craft_ui_test_kit::contract::{Probe, Seen};
use egui::{Id, Pos2, Rect, Shape, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Half a pixel at the scales the box runs.
const SLACK: f32 = 0.5;

/// The container's rect: shorter than its content, so it scrolls.
const AT: Rect = Rect { min: Pos2::new(20.0, 20.0), max: Pos2::new(180.0, 120.0) };

/// A point outside the container.
const AWAY: Pos2 = Pos2::new(300.0, 300.0);

/// The padded container that scrolls along y under `scroll`'s overlay bar, holding a probe that fills its width and is
/// three times its height.
fn overlay(ui: &mut Ui, seen: &RefCell<Seen>, scroll: Scroll) {
    let props = ContainerProps::new().pad(Pad::Control).sizing(Sizing::Fill).scroll(scroll);
    Slab::new(props).id_salt("overlay").show_at(ui, AT, |ui, _| {
        Probe::new(seen).size(Vec2::new(40.0, AT.height() * 3.0)).sizing(Sizing::FillWidth).id_salt("content").show(ui);
    });
}

/// Whether any of `shapes` lies inside `band` (and paints something).
fn paints_in(shapes: &[Shape], band: Rect) -> bool {
    shapes.iter().map(Shape::visual_bounding_rect).any(|bounds| bounds.is_positive() && band.expand(SLACK).contains_rect(bounds))
}

/// The end padding beside `content`, the band an overlay bar lies in.
fn end_band(direction: Direction, content: Rect) -> Rect {
    match direction {
        Direction::Rtl => Rect::from_x_y_ranges(AT.min.x..=content.min.x, content.min.y.max(AT.min.y)..=AT.max.y),
        _ => Rect::from_x_y_ranges(content.max.x..=AT.max.x, content.min.y.max(AT.min.y)..=AT.max.y),
    }
}

#[trial]
fn an_overlay_bar_takes_no_room_lies_in_the_end_padding_and_shows_only_under_the_pointer() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let seen = RefCell::new(Seen::default());
        let mut show = |ui: &mut Ui| with_env(ui, |o| o.direction = Some(direction), |ui| overlay(ui, &seen, Scroll::vertical().overlay()));
        let mut frames = Frames::new();
        frames.frame(vec![pointer::moved(AWAY)], &mut show);
        frames.idle(4, &mut show);
        let content = seen.borrow().rect;
        let (start, end) = (content.min.x - AT.min.x, AT.max.x - content.max.x);
        assert!(start > 0.0 && (start - end).abs() < SLACK, "{direction:?}: the content keeps the whole view between equal pads: {content:?}");
        let band = end_band(direction, content);
        let away = frames.frame_shapes(&mut show);
        assert!(!paints_in(&away, band), "{direction:?}: no bar shows while the pointer is away");
        frames.frame(vec![pointer::moved(Pos2::new(content.center().x, AT.center().y))], &mut show);
        frames.idle(2, &mut show);
        let over = frames.frame_shapes(&mut show);
        assert!(paints_in(&over, band), "{direction:?}: the bar shows in the end padding while the pointer is over the container");
    }
}

/// The bar of a container with `Scroll::clear` stands that far inside the container's end edge, and paints nothing in
/// the strip it keeps clear.
#[trial]
fn an_overlay_bar_keeps_clear_of_the_containers_edge() {
    const CLEAR: f32 = 3.0;
    for direction in [Direction::Ltr, Direction::Rtl] {
        let seen = RefCell::new(Seen::default());
        let scroll = Scroll::vertical().overlay().at_rest().clear(CLEAR);
        let mut show = |ui: &mut Ui| with_env(ui, |o| o.direction = Some(direction), |ui| overlay(ui, &seen, scroll));
        let mut frames = Frames::new();
        frames.frame(vec![pointer::moved(AWAY)], &mut show);
        frames.idle(4, &mut show);
        let mut band = end_band(direction, seen.borrow().rect);
        let strip = match direction {
            Direction::Rtl => band.split_left_right_at_x(AT.min.x + CLEAR).0,
            _ => band.split_left_right_at_x(AT.max.x - CLEAR).1,
        };
        match direction {
            Direction::Rtl => band.min.x = strip.max.x,
            _ => band.max.x = strip.min.x,
        }
        let shapes = frames.frame_shapes(&mut show);
        assert!(paints_in(&shapes, band), "{direction:?}: the bar shows in the rest of the padding: {band:?}");
        assert!(!paints_in(&shapes, strip), "{direction:?}: the strip along the edge stays clear: {strip:?}");
    }
}

#[trial]
fn an_overlay_bar_at_rest_shows_in_the_end_padding_while_the_pointer_is_away() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let seen = RefCell::new(Seen::default());
        let scroll = Scroll::vertical().overlay().at_rest();
        let mut show = |ui: &mut Ui| with_env(ui, |o| o.direction = Some(direction), |ui| overlay(ui, &seen, scroll));
        let mut frames = Frames::new();
        frames.frame(vec![pointer::moved(AWAY)], &mut show);
        frames.idle(4, &mut show);
        let content = seen.borrow().rect;
        let (start, end) = (content.min.x - AT.min.x, AT.max.x - content.max.x);
        assert!(start > 0.0 && (start - end).abs() < SLACK, "{direction:?}: the bar at rest takes no room either: {content:?}");
        let away = frames.frame_shapes(&mut show);
        assert!(paints_in(&away, end_band(direction, content)), "{direction:?}: the bar shows in the end padding while the pointer is away");
    }
}

/// The horizontal bar of a container that hugs its height in a taller room lies inside the container, below its
/// content. The wheel scrolls over the container and its bar, not over the empty room below.
#[trial]
fn a_horizontal_bar_stays_in_a_container_that_hugs_its_height() {
    let room = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(200.0, 500.0));
    for scroll in [Scroll::horizontal().overlay(), Scroll::horizontal(), Scroll::both().overlay(), Scroll::both()] {
        for sizing in [Sizing::FillWidth, Sizing::Content] {
            let id = Id::unique("hugging row");
            let seen = Rc::new((RefCell::new(Seen::default()), Cell::new(Rect::NOTHING)));
            let shown = Rc::clone(&seen);
            let mut fixture = Fixture::new(move |ui| {
                in_region(ui, room, |ui| {
                    let props = ContainerProps::new().pad(Pad::Control).sizing(sizing).layout(BodyLayout::row()).scroll(scroll);
                    let out = Slab::new(props).id(id).show(ui, |ui, _| {
                        Probe::new(&shown.0).id_salt("content").size(Vec2::new(700.0, 30.0)).sense(Sense::HOVER).show(ui);
                    });
                    shown.1.set(out.output.rect);
                });
            });
            fixture.room(Vec2::new(300.0, 600.0)).settle();
            let case = format!("{scroll:?}, {sizing:?}");
            let (content, container) = (seen.0.borrow().rect, seen.1.get());
            assert!(container.height() < room.height() / 2.0, "{case}: the container hugs its content: {container:?}");
            let bar = fixture.part_rect(id, PartKey::new("body_scroll_x")).expect("the bar is registered");
            assert!(container.expand(SLACK).contains_rect(bar), "{case}: {bar:?} lies in {container:?}");
            assert!(bar.max.y > content.max.y, "{case}: {bar:?} ends below {content:?}");

            let mut wheel = |at: Pos2| {
                fixture.frame(vec![pointer::moved(at)]).frame(vec![sideways(-40.0)]).settle();
                scroll_position(fixture.ctx(), id).x
            };
            assert_eq!(wheel(Pos2::new(container.center().x, container.max.y + 100.0)), 0.0, "{case}: the wheel under the container");
            let over = wheel(content.intersect(container).center());
            assert!(over > 0.0, "{case}: the wheel over it");
            assert!(wheel(bar.center()) > over, "{case}: the wheel over its bar");
        }
    }
}

/// The overlay bar of a padded container with a footer lies over the end of the body, not over the footer, and the wheel
/// over the footer scrolls nothing.
#[trial]
fn an_overlay_bar_and_its_wheel_leave_a_footer_clear() {
    const FOOTER: f32 = 16.0;
    let cases = [
        (Scroll::horizontal(), Sizing::FillWidth, 30.0),
        (Scroll::both(), Sizing::FillWidth, 30.0),
        (Scroll::horizontal(), Sizing::Fill, 30.0),
        (Scroll::both(), Sizing::Fill, 400.0),
        (Scroll::vertical(), Sizing::Fill, 400.0),
    ];
    for (scroll, sizing, height) in cases {
        let id = Id::unique("padded with a footer");
        let seen = Rc::new((RefCell::new(Seen::default()), Cell::new(Rect::NOTHING)));
        let shown = Rc::clone(&seen);
        let mut fixture = Fixture::new(move |ui| {
            in_region(ui, Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(200.0, 160.0)), |ui| {
                let props = ContainerProps::new().pad(Pad::Control).footer(FooterRegion::new()).sizing(sizing).scroll(scroll.overlay());
                let out = Slab::new(props).id(id).show(ui, |ui, _| {
                    Probe::new(&shown.0).id_salt("content").size(Vec2::new(700.0, height)).sense(Sense::HOVER).show(ui);
                });
                shown.1.set(out.output.rect);
            });
        });
        fixture.room(Vec2::new(300.0, 300.0)).settle();
        let case = format!("{scroll:?}, content {height} high, {sizing:?}");
        let (content, container) = (seen.0.borrow().rect, seen.1.get());
        let pad = content.min.y - container.min.y;
        let footer_top = container.max.y - pad - FOOTER;
        assert!(pad > 0.0, "{case}: the container is padded");
        let bar = fixture.part_rect(id, PartKey::new("body_scroll_x"));
        assert_eq!(bar.is_some(), scroll.horizontal_on(), "{case}: a bar shows along each axis that scrolls");
        if let Some(bar) = bar {
            assert!((bar.max.y - footer_top).abs() < SLACK, "{case}: {bar:?} ends where the footer starts, at {footer_top}");
        }
        let mut wheel = |y: f32| {
            let at = pointer::moved(Pos2::new(container.center().x, y));
            fixture.advance(1.0).frame(vec![at]).frame(vec![sideways(-40.0)]).advance(1.0).frame(vec![pointer::wheel(-40.0)]).settle();
            let position = scroll_position(fixture.ctx(), id);
            (position.x, position.y)
        };
        assert_eq!(wheel(footer_top + 2.0), (0.0, 0.0), "{case}: the wheel over the footer");
        assert_ne!(wheel(footer_top - 2.0), (0.0, 0.0), "{case}: the wheel over the end of the body");
    }
}

/// The edge fades of a container that hugs its height end with its body, not over its footer.
#[trial]
fn the_fades_of_a_container_that_hugs_its_height_leave_its_footer_clear() {
    let id = Id::unique("row with a footer");
    let seen = Rc::new(RefCell::new(Seen::default()));
    let shown = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        in_region(ui, Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(200.0, 500.0)), |ui| {
            let props = ContainerProps::new().footer(FooterRegion::new()).layout(BodyLayout::row()).scroll(Scroll::horizontal().overlay());
            Slab::new(props.sizing(Sizing::FillWidth)).id(id).show(ui, |ui, _| {
                Probe::new(&shown).id_salt("content").size(Vec2::new(700.0, 30.0)).sense(Sense::HOVER).show(ui);
            });
        });
    });
    fixture.room(Vec2::new(300.0, 600.0)).settle();
    fixture.frame(vec![pointer::moved(Pos2::new(100.0, 30.0))]).frame(vec![sideways(-200.0)]).frame(vec![pointer::moved(AWAY)]).settle();
    assert!(scroll_position(fixture.ctx(), id).x > 0.0, "the row is scrolled between its ends");
    let fades: Vec<Rect> = fixture.frame_shapes().iter().filter(|shape| is_fade(shape)).map(Shape::visual_bounding_rect).collect();
    assert_eq!(fades.len(), 2, "a fade at each side: {fades:?}");
    let bottom = seen.borrow().rect.max.y;
    assert!(fades.iter().all(|fade| (fade.max.y - bottom).abs() < SLACK), "the fades end with the content at {bottom}: {fades:?}");
}

fn is_fade(shape: &Shape) -> bool {
    matches!(shape, Shape::Mesh(_))
}
