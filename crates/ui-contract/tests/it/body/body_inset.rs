//! A framed body keeps its measured size inside the frame, clear of an after-body end region and an across footer.

use craft_ui::contract::{
    BodyCx, Common, Component, Container, ContainerProps, Cx, EndRegion, FooterRegion, Props as _, Role, ShowContainer as _, Sizing,
};
use craft_ui::style::StyleCx;
use craft_ui::testing::layout::allocate;
use craft_ui::testing::{Fixture, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Rect, Response, Ui, vec2};
use std::cell::Cell;
use std::rc::Rc;

#[derive(Component)]
#[component(container)]
struct Framed {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    end: Rc<Cell<Rect>>,
    footer: Rc<Cell<Rect>>,
}

impl Component for Framed {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: FramedStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for Framed {
    fn end(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        self.end.set(cx.rect);
        allocate(ui, vec2(20.0, 10.0));
    }

    fn footer(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        self.footer.set(cx.rect);
        allocate(ui, vec2(100.0, 16.0));
    }
}

fn progress(a: f32, b: f32) -> bool {
    (a - b).abs() <= 0.5
}

fn shown(cell: &Cell<Rect>, what: &str) -> Rect {
    let rect = cell.get();
    assert!(rect.is_finite() && rect.is_positive(), "the {what} region ran: {rect:?}");
    rect
}

#[trial]
fn a_framed_content_sized_body_keeps_its_width_beside_an_after_body_end_region() {
    let (body, end) = (Rc::new(Cell::new(Rect::NOTHING)), Rc::new(Cell::new(Rect::NOTHING)));
    let (shown_body, shown_end) = (body.clone(), end.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut props = ContainerProps::new().sizing(Sizing::Content).end(EndRegion::new().after_body(true));
        props.body_inset = 6.0;
        let framed = Framed { common: Common::new(), props, end: shown_end.clone(), footer: Rc::new(Cell::new(Rect::NOTHING)) };
        framed.id_salt("framed-width").show(ui, |ui, cx| {
            shown_body.set(cx.rect);
            allocate(ui, vec2(100.0, 20.0));
        });
    });
    fixture.room(vec2(300.0, 200.0)).settle();
    let body = shown(&body, "body");
    let end = shown(&end, "end");
    assert!(progress(body.width(), 100.0), "the body keeps its measured width inside the frame: {body:?}");
    assert!(body.right() + 6.0 <= end.left(), "the frame separates the body from the end region: {body:?}, {end:?}");
}

#[trial]
fn a_framed_content_sized_body_clears_its_footer() {
    let (content, footer) = (Rc::new(Cell::new(Rect::NOTHING)), Rc::new(Cell::new(Rect::NOTHING)));
    let (shown_content, shown_footer) = (content.clone(), footer.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut props = ContainerProps::new().sizing(Sizing::Content).footer(FooterRegion::new());
        props.body_inset = 6.0;
        let framed = Framed { common: Common::new(), props, end: Rc::new(Cell::new(Rect::NOTHING)), footer: shown_footer.clone() };
        framed.id_salt("framed-footer").show(ui, |ui, _| {
            shown_content.set(allocate(ui, vec2(100.0, 20.0)));
        });
    });
    fixture.room(vec2(300.0, 200.0)).settle();
    let content = shown(&content, "content");
    let footer = shown(&footer, "footer");
    assert!(footer.top() >= content.bottom(), "the footer lies under the framed body content: {content:?}, {footer:?}");
}
