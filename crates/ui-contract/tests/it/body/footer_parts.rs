//! The band a container's own parts take under its body (`Container::footer_parts`): the body step reserves it, so
//! the body is shorter by it and a part declared in it takes the pointer there.

use craft_behavior::{PartKey, PressPhase, Sense};
use craft_ui::contract::{
    Common, Component, Container, ContainerProps, Cx, MeasureCx, PartsCx, Pointer as _, Props as _, Role, ShowContainer as _, Sizing,
};
use craft_ui::style::StyleCx;
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Frames, trial};
use craft_ui_test_kit::contract::{PlainStyle, Seen};
use egui::{Pos2, Rect, Response, Ui, Vec2};
use std::cell::{Cell, RefCell};

const BAR: PartKey = PartKey::new("bar");

/// A container that keeps `band` under its body for a part of its own, and records the band it was given.
#[derive(craft_ui::contract::Component)]
#[component(container)]
struct Banded<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    band: f32,
    given: &'a Cell<Option<Rect>>,
    bar: &'a RefCell<Seen>,
}

impl Component for Banded<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: BandedStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn parts(&mut self, _rect: Rect, cx: &mut PartsCx<'_, Self>) {
        self.given.set(cx.footer_band());
        if let Some(band) = cx.footer_band() {
            cx.part(BAR, band).sense(Sense::CLICK);
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        // The bar is declared only in a band: a container that keeps none has no bar part.
        let Some(phase) = cx.part_if_declared(BAR).map(|bar| bar.press.phase) else { return };
        if phase.is_press() {
            self.bar.borrow_mut().press.push(phase);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for Banded<'_> {
    fn footer_parts(&self, _cx: &MeasureCx<'_, Self>) -> f32 {
        self.band
    }
}

#[trial]
fn a_footer_parts_band_shortens_the_body_and_its_part_takes_the_pointer_there() {
    let area = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(120.0, 80.0));
    let (given, plain_given) = (Cell::new(None), Cell::new(None));
    let (body, plain_body) = (Cell::new(None::<Rect>), Cell::new(None::<Rect>));
    let (bar, plain_bar) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
    let mut banded = |ui: &mut Ui| {
        Banded { common: Common::new(), props: ContainerProps::new().sizing(Sizing::Fill), band: 12.0, given: &given, bar: &bar }
            .id_salt("banded")
            .show_at(ui, area, |ui, _| body.set(Some(ui.max_rect())));
    };
    let mut frames = Frames::new();
    frames.idle(3, &mut banded);
    let mut plain = |ui: &mut Ui| {
        Banded { common: Common::new(), props: ContainerProps::new().sizing(Sizing::Fill), band: 0.0, given: &plain_given, bar: &plain_bar }
            .id_salt("plain")
            .show_at(ui, area, |ui, _| plain_body.set(Some(ui.max_rect())));
    };
    Frames::new().idle(3, &mut plain);

    let (band, body, plain_body) =
        (given.get().expect("the band is kept"), body.get().expect("the body ran"), plain_body.get().expect("the body ran"));
    assert!(plain_given.get().is_none(), "a container that keeps no band gets none");
    assert!(body.height() < plain_body.height(), "the band shortens the body: {body:?} against {plain_body:?}");
    assert!(body.bottom() <= band.top(), "the band lies under the body: {body:?}, {band:?}");
    assert!(area.contains_rect(band) && band.height() > 0.0, "the band is inside the container: {band:?} in {area:?}");

    let at = band.center();
    frames.frame(vec![moved(at)], &mut banded);
    frames.frame(vec![press(at)], &mut banded);
    frames.frame(vec![release(at)], &mut banded);
    frames.idle(2, &mut banded);
    let released = bar.borrow().press.iter().any(|phase| matches!(phase, PressPhase::Release { .. }));
    assert!(released, "a press in the band goes to the part declared there: {:?}", bar.borrow().press);
}
