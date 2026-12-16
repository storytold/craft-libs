//! The room a container's own parts take at the edges of its header's line (`Container::header_parts`): an end edge
//! that narrows (`HeaderParts::end_narrows`) gives its room to the header's children on a narrow line.

use craft_behavior::Sense;
use craft_ui::contract::{
    BodyCx, Common, Component, Container, ContainerProps, Cx, HeaderParts, HeaderRegion, MeasureCx, Props as _, Role, ShowContainer as _, Sizing,
};
use craft_ui::style::StyleCx;
use craft_ui::testing::layout::{allocate, peek_size};
use craft_ui::testing::{Fixture, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Rect, Response, Ui, UiBuilder, Vec2};
use std::cell::Cell;
use std::rc::Rc;

/// The width the end parts take on a wide line.
const BAND: f32 = 60.0;
/// The least the end edge narrows to.
const LEAST: f32 = 12.0;
/// The room the header's child keeps before the end edge narrows.
const KEEP: f32 = 200.0;

/// A container whose header child takes up to `KEEP` of its line and whose end edge narrows to keep that room.
#[derive(craft_ui::contract::Component)]
#[component(container)]
struct Narrowing<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    child: &'a Cell<Rect>,
}

impl Component for Narrowing<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: NarrowingStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for Narrowing<'_> {
    fn header_parts(&self, _: &MeasureCx<'_, Self>) -> HeaderParts {
        HeaderParts::NONE.end(BAND).end_narrows(LEAST, KEEP)
    }

    fn header(&mut self, ui: &mut Ui, _: &mut BodyCx<'_>) {
        let width = ui.available_width().min(KEEP);
        self.child.set(allocate(ui, Vec2::new(width, 20.0)));
    }
}

/// The container's rect, its header child's rect and the size its header recorded, settled in a room `width` wide.
fn settled(width: f32) -> (Rect, Rect, Vec2) {
    let rect = Rc::new(Cell::new(Rect::NOTHING));
    let child = Rc::new(Cell::new(Rect::NOTHING));
    let header = Rc::new(Cell::new(None));
    let (shown_rect, shown_child, shown_header) = (Rc::clone(&rect), Rc::clone(&child), Rc::clone(&header));
    let mut fixture = Fixture::new(move |ui| {
        let props = ContainerProps::new().sizing(Sizing::FillWidth).header(HeaderRegion::new());
        let out = Narrowing { common: Common::new(), props, child: &shown_child }.id_salt("narrowing").show(ui, |ui, _| {
            allocate(ui, Vec2::new(40.0, 20.0));
        });
        shown_rect.set(out.output.rect);
        shown_header.set(ui.scope_builder(UiBuilder::new().scope_id(out.output.id), |ui| peek_size(ui, "header")).inner);
    });
    fixture.room(Vec2::new(width, 300.0)).settle();
    fixture.frame(Vec::new());
    (rect.get(), child.get(), header.get().expect("the header recorded its size"))
}

/// A header whose end edge narrowed records the width it took on its line, the end edge counted narrowed: no wider
/// than the container, so the measured header and the container agree. On a wide line the end edge keeps its whole
/// width beside the child.
#[trial]
fn a_header_whose_end_edge_narrows_records_no_more_than_its_line() {
    // Too narrow for the child's room and the whole end edge, so the end edge narrows.
    for width in [KEEP - 50.0, KEEP + BAND / 2.0] {
        let (rect, child, header) = settled(width);
        assert!(child.width() > 0.0 && child.right() <= rect.right(), "the child {child:?} lies in the container {rect:?} ({width} pt)");
        assert!(header.x <= rect.width() + 0.5, "the header records {header:?}, no wider than the container {rect:?} ({width} pt)");
    }
    let (rect, child, header) = settled(KEEP + 2.0 * BAND);
    assert!(child.width() >= KEEP - 0.5, "a wide line gives the child its room: {child:?}");
    assert!(header.x >= child.width() + BAND, "a wide line keeps the end edge whole: {header:?} beside {child:?} in {rect:?}");
}
