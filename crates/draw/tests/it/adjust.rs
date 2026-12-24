//! `Adjust` on the canvas controls.

use craft_behavior::CanvasView;
use craft_behavior::geometry::quad::{BoxPart, BoxState};
use craft_behavior::kurbo::{Point, Rect as DocRect};
use craft_behavior::{PartKey, PartRef};
use craft_color_ui::ui::gradient::{ColorStop, GradientStops};
use craft_draw::geometry::connector::Routing;
use craft_draw::ui::connector::{ConnectorEnd, ConnectorHandles, ConnectorHandlesStyle, ConnectorItem};
use craft_draw::ui::gradient::{GradientLine, GradientOverlay, GradientOverlayStyle, LineGradient};
use craft_draw::ui::transform::{TransformBox, TransformBoxStyle};
use craft_theme::Srgba;
use craft_ui::canvas::Canvas;
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft_ui::runtime::env::{Env, with_env};
use craft_ui::style::{Adjust, StyleCx};
use craft_ui::testing::{Fixture, trial};
use egui::{Id, Pos2, Rect, vec2};
use std::cell::Cell;
use std::rc::Rc;

/// Handles 40 points across, taken as far out.
static HANDLE: Adjust<TransformBoxStyle> = Adjust::new("test.handle", |style, _| (style.handle.side, style.handle_reach) = (40.0, 28.0));

/// A tool that asks the box what a press would take gets the answer of the shown box, with the box's own adjustment.
#[trial]
fn a_box_asked_for_a_part_knows_its_own_adjustment() {
    let seen = Rc::new(Cell::new([None; 2]));
    let out = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let room = Rect::from_min_size(Pos2::ZERO, vec2(420.0, 400.0));
        let (view, start) = (CanvasView::new(room, Point::new(210.0, 200.0), 1.0), DocRect::new(130.0, 150.0, 290.0, 250.0));
        let env = Env::of(ui);
        let style = StyleCx::of_env(ui.ctx(), &env);
        let at = view.to_screen(start.origin()) - vec2(13.0, 13.0);
        seen.set([false, true].map(|large| {
            let (state, mut bound) = (BoxState::from_rect(start), BoxState::from_rect(start));
            let control = TransformBox::text_frame("Text frame", Bind::bound(&mut bound), start);
            if large { control.adjust(&HANDLE) } else { control }.hit_part(&state, &view, room, at, &style)
        }));
    });
    fixture.settle();
    let [shared, large] = out.get();
    assert_ne!(shared, Some(BoxPart::Corner(0)));
    assert_eq!(large, Some(BoxPart::Corner(0)));
}

/// How far across an app draws the round handles below: wider than their shared press areas.
const WIDE: f32 = 80.0;

static WIDE_RING: Adjust<GradientOverlayStyle> = Adjust::new("test.wide-ring", |style, _| style.marker.large = WIDE / 2.0);
static WIDE_KNOB: Adjust<ConnectorHandlesStyle> = Adjust::new("test.wide-knob", |style, _| style.look.handle = WIDE);

/// A press takes a handle as far out as an app draws it.
#[trial]
fn a_wider_handle_is_pressed_where_it_is_drawn() {
    let ids = Rc::new(Cell::new([Id::NULL; 2]));
    let out = ids.clone();
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let view = CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0);
        let stops = GradientStops::new(vec![ColorStop::new(0.0, Srgba::BLACK), ColorStop::new(0.4, Srgba::BLACK)]);
        let mut gradient = LineGradient::new(GradientLine::new(Point::new(100.0, 120.0), Point::new(480.0, 120.0)), stops);
        let free = |x: f64| ConnectorEnd::Free(Point::new(x, 340.0));
        let mut item = ConnectorItem::new(1, free(100.0), free(480.0), Routing::Straight);
        with_env(
            ui,
            |scope| _ = scope.adjust(&WIDE_RING).adjust(&WIDE_KNOB),
            |ui| {
                Canvas::new("Document").view(view).show(ui, |ui, body| {
                    let gradient = GradientOverlay::new("Gradient", Bind::bound(&mut gradient)).show_at(ui, body.rect);
                    let handles = ConnectorHandles::new("Connector", Bind::bound(&mut item), &[]).show_at(ui, body.rect);
                    ids.set([gradient.edit.response.id, handles.edit.response.id]);
                });
            },
        );
    });
    fixture.room(vec2(600.0, 460.0)).settle();
    let [gradient, connector] = out.get();
    let end = PartKey::new("end");
    let widths = [(gradient, PartRef::from(end)), (connector, end.at(1))]
        .map(|(owner, part)| fixture.part_rect(owner, part).expect("the handle is a part").width());
    assert!(widths.iter().all(|&width| width >= WIDE), "the gradient's end and the connector's: {widths:?}");
}
