//! Dialog droppers (F04.02): a dialog's pipette that samples the canvas. The dialog's `DropperButton` asks the host to
//! arm its canvas ([`EyedropperRequest`]); the host runs a [`DropperTool`] on the canvas, which samples under the
//! dialog's modal layer (the dialog registers the canvas with the sampler) and answers the request with the sample.
//!
//! ```ignore
//! // In a Levels dialog: the black-point dropper.
//! let button = DropperButton::new("Sample in image to set black point", Bind::bound(&mut armed)).kind(DropperKind::Black).show(ui);
//! if let Some(request) = button.request {
//!     host.arm(request);
//! }
//! // In the app's canvas pass, while a dropper is armed:
//! let mut tool = DropperTool::new(|doc| composite_color(doc)).mode(DropperMode::Pick);
//! Canvas::new("Document").show(ui, |ui, body| {
//!     if let Some(canvas) = tool_pass(&body.env) {
//!         tool_host.run(ui, &canvas, &mut tool);
//!     }
//! });
//! if let Some(color) = tool.take() {
//!     requests.answer_eyedropper(key, color);
//! }
//! if tool.ended() {
//!     host.disarm();
//! }
//! ```

use craft_behavior::kurbo::Point;
use craft_behavior::{CancelReason, Cursor, CursorIcon, IconId, PaintedCursor, PointerButton};
use craft_keymap::Mods;
use craft_theme::Srgba;
use craft_ui::buttons::ToggleButton;
use craft_ui::canvas::{CanvasTool, ToolAction, ToolContext, ToolKey, ToolPath, ToolPointer};
use craft_ui::contract::{Bind, EditResponse, Outcome, Pattern, Props as _, Show as _};
use craft_ui::primitives::{Draw, PaintShape, StrokeWidth, TextRun};
use craft_ui::runtime::env::Label;
use craft_ui::runtime::requests::EyedropperRequest;
use craft_ui::style::{DataColor, SurfaceKind, TypeRole};
use egui::{Color32, CornerRadius, Pos2, Rect, Response, Ui, Vec2, pos2, vec2};

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The pipette icon's tip, in the icon's own 24-unit box.
const HOTSPOT: [f32; 2] = [2.0, 22.0];

/// What a dropper samples into: the colour itself, or one of a levels dialog's three points.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DropperKind {
    /// The sampled colour is the colour.
    #[default]
    Sample,
    /// The black point.
    Black,
    /// The gray point.
    Gray,
    /// The white point.
    White,
}

impl DropperKind {
    /// The key a dropper of this kind files its request under, so one dialog can hold several droppers.
    fn key(self) -> &'static str {
        match self {
            DropperKind::Sample => "dropper",
            DropperKind::Black => "dropper.black",
            DropperKind::Gray => "dropper.gray",
            DropperKind::White => "dropper.white",
        }
    }
}

/// The pipette button of a dialog: a pressed toggle while its dropper is armed.
///
/// The button reports the toggle as an [`EyedropperRequest`] the dialog files with its `HostRequests`; the host owns
/// the armed state and the sampling.
#[must_use = "show the button with `show`"]
#[derive(Pattern)]
pub struct DropperButton<'a> {
    label: Label,
    armed: Bind<'a, bool>,
    kind: DropperKind,
    key: Option<String>,
}

/// What [`DropperButton::show`] reports.
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "the dialog files the request"]
pub struct DropperButtonOutput {
    /// The toggle's edit: the new armed state when the user flipped it.
    pub edit: EditResponse<bool>,
    /// The request to arm the host's canvas, in the pass the user armed the dropper.
    pub request: Option<EyedropperRequest>,
}

impl Outcome for DropperButtonOutput {
    type Value = bool;

    fn response(&self) -> &Response {
        &self.edit.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        self.edit.story_facts()
    }
}

impl<'a> DropperButton<'a> {
    /// A pipette button named `label` ("Sample in image to set black point"), pressed while `armed`.
    pub fn new(label: impl Into<Label>, armed: Bind<'a, bool>) -> Self {
        DropperButton { label: label.into(), armed, kind: DropperKind::Sample, key: None }
    }

    /// What the dropper samples into; the kind is the request's key unless [`key`](Self::key) says otherwise.
    pub fn kind(mut self, kind: DropperKind) -> Self {
        self.kind = kind;
        self
    }

    /// The key of the request the button files.
    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Shows the button.
    pub fn show(self, ui: &mut Ui) -> DropperButtonOutput {
        let DropperButton { label, armed, kind, key } = self;
        let edit = ToggleButton::new(label, armed).icon(IconId::new("eyedropper")).icon_only().id_salt(kind.key()).show(ui);
        let edit = edit.edit;
        let request = edit.value().copied().filter(|on| *on).map(|_| EyedropperRequest::new(key.unwrap_or_else(|| kind.key().to_owned())));
        DropperButtonOutput { edit, request }
    }
}

/// The canvas tool of an armed dropper: continuous sampling while held, or one click picking with a hover loupe.
/// The host keeps the tool for the arming and disarms on [`ended`](DropperTool::ended) in pick mode, or
/// [`cancelled`](DropperTool::cancelled) in sample mode.
#[derive(Pattern)]
#[pattern(tool)]
pub struct DropperTool<'a> {
    sample: Box<dyn FnMut([f64; 2]) -> Option<Srgba> + 'a>,
    sampled: Option<([f64; 2], Srgba)>,
    cancelled: bool,
    mode: DropperMode,
    hover: Option<(Pos2, Option<Srgba>)>,
    dragged: bool,
    ended: bool,
}

impl<'a> DropperTool<'a> {
    /// A dropper sampling the document point it gets through `sample` (`None` outside the document).
    pub fn new(sample: impl FnMut([f64; 2]) -> Option<Srgba> + 'a) -> Self {
        DropperTool {
            sample: Box::new(sample),
            sampled: None,
            cancelled: false,
            mode: DropperMode::Sample,
            hover: None,
            dragged: false,
            ended: false,
        }
    }

    /// The newest sample, once.
    pub fn take(&mut self) -> Option<Srgba> {
        self.take_at().map(|(_, color)| color)
    }

    /// The newest sample and the document point it was taken at, once.
    pub fn take_at(&mut self) -> Option<([f64; 2], Srgba)> {
        self.sampled.take()
    }

    /// Selects continuous sampling or a single pick on release, with a hover swatch and cancellation.
    #[must_use]
    pub fn mode(mut self, mode: DropperMode) -> Self {
        self.mode = mode;
        self
    }

    /// Whether this arming picked or cancelled in pick mode; stays true after its answer is taken. Always false in sample mode.
    pub fn ended(&self) -> bool {
        self.mode == DropperMode::Pick && self.ended
    }

    /// Whether the user cancelled since the last call: Escape, or a pick-mode secondary or off-document press.
    pub fn cancelled(&mut self) -> bool {
        std::mem::take(&mut self.cancelled)
    }

    fn sample_at(&mut self, at: Pos2, cx: &ToolContext<'_>) {
        if let Some(sample) = self.read_at(at, cx) {
            self.sampled = Some(sample);
        }
    }

    fn read_at(&mut self, at: Pos2, cx: &ToolContext<'_>) -> Option<([f64; 2], Srgba)> {
        let space = cx.space()?;
        let Point { x, y } = space.view.to_doc(at);
        (self.sample)([x, y]).map(|color| ([x, y], color))
    }

    fn cancel_sampling(&mut self) {
        self.cancelled = true;
        self.ended = self.mode == DropperMode::Pick;
    }
}

/// Continuous press, drag and release sampling, or a single click pick.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum DropperMode {
    /// Samples while pressing, dragging and releasing.
    #[default]
    Sample,
    /// A click picks once.
    Pick,
}

impl CanvasTool for DropperTool<'_> {
    fn each_pass(&mut self, cx: &mut ToolContext<'_>) {
        // Held hover is paint state; only the host's hooks apply this pass's input, including a rerun.
        if cx.pointer.is_none() {
            self.hover = None;
        }
    }

    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        if self.ended() {
            return ToolAction::Claimed;
        }
        self.dragged = false;
        match self.mode {
            DropperMode::Sample => self.sample_at(pointer.pos, cx),
            DropperMode::Pick => {
                self.hover(pointer, cx);
                if pointer.button == PointerButton::Secondary || self.hover.is_none_or(|(_, color)| color.is_none()) {
                    self.cancel_sampling();
                }
            }
        }
        ToolAction::Claimed
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        if self.ended() {
            return;
        }
        match self.mode {
            DropperMode::Sample => self.sample_at(pointer.pos, cx),
            DropperMode::Pick => {
                // ToolHost's PressPhase::Drag arm calls drag_moves after the gesture crosses its click distance.
                self.dragged = true;
                self.hover(pointer, cx);
            }
        }
    }

    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        if self.ended() {
            return;
        }
        match self.mode {
            DropperMode::Sample => self.sample_at(pointer.pos, cx),
            DropperMode::Pick if !self.dragged => {
                self.sample_at(pointer.pos, cx);
                self.ended = self.sampled.is_some();
            }
            DropperMode::Pick => {}
        }
    }

    fn hover(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        if self.mode == DropperMode::Pick && !self.ended() {
            let color = self.read_at(pointer.pos, cx).map(|(_, color)| color);
            self.hover = Some((pointer.pos, color));
        }
    }

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {
        self.cancel_sampling();
    }

    fn key(&mut self, key: &ToolKey, _: &mut ToolContext<'_>) -> bool {
        if matches!(key, ToolKey::Cancel) {
            self.cancel_sampling();
            return true;
        }
        false
    }

    fn paint(&self, draw: &Draw<'_>, cx: &ToolContext<'_>) {
        if self.mode != DropperMode::Pick || self.ended() {
            return;
        }
        let Some((pointer, Some(color))) = self.hover else { return };
        let (Some(style), Some(space)) = (cx.style(), cx.space()) else { return };
        let tokens = style.tokens;
        let color = Color32::from(color);
        let hex = TextRun::new(format!("#{:02X}{:02X}{:02X}", color.r(), color.g(), color.b())).role(TypeRole::Mono);
        let text = draw.layout(&hex, f32::INFINITY);
        let side = tokens.size.thumb.sm;
        let pad = tokens.space.gap.inline;
        let gap = tokens.space.gap.tight;
        let size = vec2(side.max(text.size().x) + pad + pad, pad + side + gap + text.size().y + pad);
        let offset = tokens.space.gap.section;
        let wanted = pointer + Vec2::splat(offset);
        let view = space.view.rect;
        let x = if wanted.x + size.x > view.right() { pointer.x - offset - size.x } else { wanted.x };
        let y = if wanted.y + size.y > view.bottom() { pointer.y - offset - size.y } else { wanted.y };
        let at = pos2(x.max(view.left()), y.max(view.top()));
        draw.surface(Rect::from_min_size(at, size), SurfaceKind::Popup, Default::default());
        let swatch = Rect::from_min_size(at + vec2((size.x - side) / 2.0, pad), Vec2::splat(side));
        let shape = PaintShape::Rect(swatch, CornerRadius::ZERO);
        draw.data_fill(&shape, DataColor::new(color));
        draw.stroke(&shape, StrokeWidth::Thin, style.color(tokens.color.line.mark));
        draw.galley(at + vec2((size.x - text.size().x) / 2.0, pad + side + gap), &text);
    }

    /// The pipette with its tip on the sampled pixel (the icon's lower left, in its 24-unit box).
    fn cursor(&self, _: &ToolContext<'_>) -> Cursor {
        if self.mode == DropperMode::Pick {
            return Cursor::System(if self.hover.is_some_and(|(_, color)| color.is_some()) {
                CursorIcon::Crosshair
            } else {
                CursorIcon::NotAllowed
            });
        }
        PaintedCursor::tool(IconId::new("eyedropper"), Vec2::from(HOTSPOT), None).into()
    }

    fn takes(&self, button: PointerButton, _: Mods) -> bool {
        button == PointerButton::Primary || (self.mode == DropperMode::Pick && button == PointerButton::Secondary)
    }

    fn autoscrolls(&self) -> bool {
        false
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the Color Picker command")
    }
}
