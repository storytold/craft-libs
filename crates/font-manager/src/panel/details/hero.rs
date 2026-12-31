//! The large letters at the head of the details dialog: a sample in the middle of a well.

use craft_behavior::{Proposal, Sense};
use craft_ui::contract::{Common, Component, Cx, MeasureCx, PaintUi, Props as _, Role};
use craft_ui::primitives::PaintShape;
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, Metrics, StyleColor, StyleCx};
use egui::{CornerRadius, Rect, Response, Vec2};

use crate::panel::lines;
use crate::panel::specimen::{FontSample, HeldFace};

/// The height of the well.
const WELL_HEIGHT: f32 = 150.0;

/// The style of the well behind the large letters at the head of a family's details.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct SampleWellStyle {
    /// The padding around the well and the least size.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The well behind the letters.
    pub fill: StyleColor,
    /// The well's corners.
    pub radius: CornerRadius,
}

/// `text` in `face`, `points` high, in the middle of a well as wide as it is offered.
#[derive(craft_ui::contract::Component)]
#[component(sample = SampleWell::sample)]
pub(crate) struct SampleWell<'a> {
    #[common]
    common: Common,
    name: String,
    text: String,
    /// `None` leaves the well empty, as while a face loads.
    face: Option<&'a HeldFace>,
    points: f32,
    sample: Vec2,
}

impl<'a> SampleWell<'a> {
    /// The well of `family`'s letters `text`.
    pub(super) fn new(family: &str, text: String, face: &'a HeldFace, points: f32) -> Self {
        SampleWell::over(format!("{family}: {text}"), text, Some(face), points)
    }

    fn over(name: String, text: String, face: Option<&'a HeldFace>, points: f32) -> Self {
        SampleWell { common: Common::new(), name: name.clone(), text, face, points, sample: Vec2::ZERO }.label(Label::from(name))
    }

    /// A well for the checks of its style, which no story shows on its own.
    fn sample() -> SampleWell<'static> {
        SampleWell::over("Hack: AaBbCc".to_owned(), "AaBbCc".to_owned(), None, 56.0)
    }

    fn leaf(&self) -> FontSample<'a> {
        FontSample::new(self.name.clone(), self.text.clone(), HeldFace::sample(self.face), self.points)
    }
}

impl Component for SampleWell<'_> {
    const ROLE: Role = Role::GROUP;
    const STOPS: bool = false;
    type Style = SampleWellStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: SampleWellStyleKey) -> SampleWellStyle {
        SampleWellStyle {
            metrics: Metrics::new(),
            fill: cx.color(cx.tokens.color.surface.sunken),
            radius: craft_ui::style::UiTokens::corner(cx.tokens.shape.radius.surface),
        }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let ideal = cx.built_child("sample", self.leaf(), Proposal::Ideal);
        let width = lines::given_width(cx.proposal, cx.room, cx.style.metrics.padding).unwrap_or(ideal.x);
        self.sample = Vec2::new(ideal.x.min(width), ideal.y.min(WELL_HEIGHT));
        Vec2::new(width, WELL_HEIGHT)
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        ui.draw().fill(&PaintShape::Rect(cx.content_rect, cx.style.radius), cx.style.fill);
        ui.child("sample", Rect::from_center_size(cx.content_rect.center(), self.sample), self.leaf());
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}
