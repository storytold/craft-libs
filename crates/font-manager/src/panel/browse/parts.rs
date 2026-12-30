//! Two small controls of the panel: the Filters button with its dot, and the answers of the download card.

use craft_behavior::{IconId, Metrics, Proposal, Sense};
use craft_ui::buttons::{Button, IconButton};
use craft_ui::contract::{Common, Component, Cx, MeasureCx, NoValue, Outcome, PaintUi, PartsCx, Props as _, Role, clicked};
use craft_ui::primitives::{IconSpec, PaintShape};
use craft_ui::runtime::access::PopupKind;
use craft_ui::runtime::env::Label;
use craft_ui::runtime::focus::{self, FocusTarget};
use craft_ui::style::{ComponentStyle, StyleColor, StyleCx, Variant, held};
use egui::{Pos2, Rect, Response, Vec2};

/// The radius of the dot on the Filters button, as a share of the button's height.
const DOT_IN_CONTROL: f32 = 0.1;

/// The style of the Filters button.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct FiltersButtonStyle {
    /// The padding around the button and the least size.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The dot that shows while a filter is on.
    pub dot: StyleColor,
    /// The radius of the dot, whose middle stands two radii from the button's top and end edges. The dot is drawn at most
    /// half as high as the button.
    pub radius: f32,
    /// The dot's radius by the tokens.
    #[style(closed = "it is what `radius` starts from, which tells a dot an adjustment made larger")]
    own_radius: f32,
}

/// The button that opens the filters, with a dot at its top reading-end corner while a filter is on. Its tooltip, which
/// is its accessible description too, says how many are on.
#[derive(craft_ui::contract::Component)]
#[component(sample = FiltersButton::sample)]
pub(crate) struct FiltersButton {
    #[common]
    common: Common,
    label: Label,
    /// How many filters are on, in words; `None` while none is.
    on: Option<Label>,
    open: bool,
    pressed: bool,
}

/// What the Filters button reports.
pub(crate) struct FiltersOut {
    pub(crate) response: Response,
    /// The button was pressed in this pass.
    pub(crate) pressed: bool,
}

impl Outcome for FiltersOut {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

impl FiltersButton {
    pub(crate) fn new(label: Label, on: Option<Label>, open: bool) -> Self {
        FiltersButton { common: Common::new(), label: label.clone(), on, open, pressed: false }.label(label)
    }

    /// The button with its dot, for the checks of its style.
    fn sample() -> Self {
        FiltersButton::new(Label::from("Filters"), Some(Label::from("2 filters on")), false)
    }

    fn button(&self) -> IconButton<'static> {
        let button = IconButton::new(IconSpec::svg(IconId::new("funnel"))).label(self.label.clone()).popup(PopupKind::Dialog).expanded(self.open);
        match &self.on {
            Some(on) => button.tooltip(on.clone()).description(on.as_str().to_owned()),
            None => button.tooltip(self.label.clone()),
        }
    }
}

impl Component for FiltersButton {
    const ROLE: Role = Role::GROUP;
    const STOPS: bool = false;
    type Style = FiltersButtonStyle;
    type Output = FiltersOut;

    fn style(cx: &StyleCx<'_>, _: FiltersButtonStyleKey) -> FiltersButtonStyle {
        let radius = cx.control().height * DOT_IN_CONTROL;
        FiltersButtonStyle { metrics: Metrics::new(), dot: cx.color(cx.tokens.color.accent.indicator), radius, own_radius: radius }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        cx.child("button", &mut self.button(), Proposal::Ideal)
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let rect = cx.content_rect;
        let out = ui.child("button", rect, self.button());
        self.pressed = clicked(&out.response);
        if self.on.is_some() {
            let radius = held(cx.style.radius, cx.style.own_radius, rect.width().min(rect.height()) / 4.0);
            let inset = 2.0 * radius;
            let x = if cx.flow.is_rtl() { rect.left() + inset } else { rect.right() - inset };
            ui.draw().fill(&PaintShape::Circle(Pos2::new(x, rect.top() + inset), radius), cx.style.dot);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> FiltersOut {
        FiltersOut { response: cx.response.clone(), pressed: self.pressed }
    }
}

/// The style of the download card's answers.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct ConsentAnswersStyle {
    /// The padding around the answers and the least size. `gap` spaces the answers.
    #[style(metrics)]
    pub metrics: Metrics,
    /// Space between the two answers, side by side or one over the other.
    pub gap: f32,
}

/// Not Now and Allow Downloads at the reading end of the download card, one over the other where the card is too narrow
/// for both.
#[derive(craft_ui::contract::Component)]
#[component(sample = ConsentAnswers::sample)]
pub(crate) struct ConsentAnswers {
    #[common]
    common: Common,
    allow: Label,
    not_now: Label,
    /// Moves the keyboard focus to Allow Downloads: the card has just appeared.
    take_focus: bool,
    placed: [Rect; 2],
    answer: Option<bool>,
}

/// What the download card's answers report.
pub(crate) struct ConsentAnswer {
    pub(crate) response: Response,
    /// Allow Downloads (`true`) or Not Now (`false`), in the pass it is pressed.
    pub(crate) answer: Option<bool>,
}

impl Outcome for ConsentAnswer {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

impl ConsentAnswers {
    pub(crate) fn new(label: Label, not_now: Label, allow: Label, take_focus: bool) -> Self {
        ConsentAnswers { common: Common::new(), allow, not_now, take_focus, placed: [Rect::NOTHING; 2], answer: None }.label(label)
    }

    /// Both answers, for the checks of their style.
    fn sample() -> Self {
        ConsentAnswers::new(Label::from("Allow font downloads?"), Label::from("Not Now"), Label::from("Allow Downloads"), false)
    }

    /// Not Now, then Allow Downloads.
    fn buttons(&self) -> [Button<'static>; 2] {
        [Button::new(self.not_now.clone()).variant(Variant::SECONDARY), Button::new(self.allow.clone()).variant(Variant::PRIMARY)]
    }

    fn sizes(&self, cx: &MeasureCx<'_, Self>) -> [Vec2; 2] {
        let [mut not_now, mut allow] = self.buttons();
        [cx.child("not-now", &mut not_now, Proposal::Ideal), cx.child("allow", &mut allow, Proposal::Ideal)]
    }

    /// Whether both answers fit side by side in `width`.
    fn beside(sizes: [Vec2; 2], gap: f32, width: f32) -> bool {
        sizes[0].x + gap + sizes[1].x <= width
    }
}

impl Component for ConsentAnswers {
    const ROLE: Role = Role::GROUP;
    const STOPS: bool = false;
    type Style = ConsentAnswersStyle;
    type Output = ConsentAnswer;

    fn style(cx: &StyleCx<'_>, _: ConsentAnswersStyleKey) -> ConsentAnswersStyle {
        ConsentAnswersStyle { metrics: Metrics::new(), gap: cx.tokens.space.gap.item }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let sizes = self.sizes(cx);
        let gap = cx.style.gap;
        let line = sizes[0].x + gap + sizes[1].x;
        let width = crate::panel::lines::given_width(cx.proposal, cx.room, cx.style.metrics.padding).unwrap_or(line);
        let height = if Self::beside(sizes, gap, width) { sizes[0].y.max(sizes[1].y) } else { sizes[0].y + gap + sizes[1].y };
        Vec2::new(width, height)
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let rect = cx.content_rect;
        let sizes = self.sizes(&*cx);
        let gap = cx.style.gap;
        let rtl = cx.flow.is_rtl();
        // `from_end` is how far the answer stands from the reading end.
        let place = |from_end: f32, top: f32, size: Vec2| {
            let size = Vec2::new(size.x.min(rect.width()), size.y);
            let x = if rtl { rect.left() + from_end } else { rect.right() - from_end - size.x };
            Rect::from_min_size(Pos2::new(x, top), size)
        };
        self.placed = if Self::beside(sizes, gap, rect.width()) {
            [place(sizes[1].x + gap, rect.top(), sizes[0]), place(0.0, rect.top(), sizes[1])]
        } else {
            [place(0.0, rect.top(), sizes[0]), place(0.0, rect.top() + sizes[0].y + gap, sizes[1])]
        };
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, _: &Cx<'_, Self>) {
        let [not_now, allow] = self.buttons();
        let [not_now_rect, allow_rect] = self.placed;
        let not_now = ui.child("not-now", not_now_rect, not_now);
        let allow = ui.child("allow", allow_rect, allow);
        if self.take_focus {
            focus::request(&allow.response.ctx, FocusTarget::Id(allow.response.id));
        }
        if clicked(&not_now.response) {
            self.answer = Some(false);
        } else if clicked(&allow.response) {
            self.answer = Some(true);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> ConsentAnswer {
        ConsentAnswer { response: cx.response.clone(), answer: self.answer }
    }
}
