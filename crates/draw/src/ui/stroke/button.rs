//! [`StrokeButton`]: the field that shows the stroke's style and opens the editor in a popover.

use craft_behavior::{CancelReason, EditEvent, HitLevel, HitPriority, Mixed, PartKey, Sense};
use craft_ui::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, MeasureCx, Overlay, OverlayUi, Overlays as _, PaintUi, PartsCx,
    Props as _, Role, Show as _, Sizing, WordSetCx as _,
};
use craft_ui::display::Text;
use craft_ui::list::ThumbAspect;
use craft_ui::pickers::{SelectFace, toggle_on_key};
use craft_ui::runtime::env::Label;
use craft_ui::runtime::memory::Remember as _;
use craft_ui::style::{ComponentStyle, FocusLook, StyleCx, SurfaceLook, TypeRole};
use egui::Vec2;

use super::{LineStyle, StrokeEditor, StrokeField, StrokePreview, StrokeSections, StrokeStyle, StrokeWords};

/// The face under the whole field.
const FACE: PartKey = PartKey::new("face");

/// The width of the face's line sample as a multiple of its height.
const SAMPLE_ASPECT: (u16, u16) = (3, 1);

/// The style of a stroke button: the field well and the focus edge; the face carries the padding.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct StrokeButtonStyle {
    /// The field well.
    #[style(surface)]
    pub surface: SurfaceLook,
    /// No padding of its own: the face carries the field's.
    #[style(metrics)]
    pub metrics: craft_behavior::Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
}

/// What the popover was opened with: the target, and the value it opened with or its editor last reported. A change
/// of either from outside closes it.
#[derive(Clone, Debug, Default, PartialEq)]
struct Opened(Option<Seen>);

#[derive(Clone, Debug, PartialEq)]
struct Seen {
    target: Option<u64>,
    value: Option<StrokeStyle>,
}

/// Whether `held` is `seen` but for the width: the width is the host's own (the editor never edits it), so a width
/// change leaves the popover open.
fn same_but_width(held: Option<&StrokeStyle>, seen: Option<&StrokeStyle>) -> bool {
    match (held, seen) {
        (Some(held), Some(seen)) => StrokeStyle { width: held.width, ..seen.clone() } == *held,
        (None, None) => true,
        _ => false,
    }
}

/// The stroke style's field in an options bar or the shape Properties (PhotoCraft's `shape_stroke_ui::button`) and the
/// [`StrokeEditor`] in a popover under it.
///
/// - The field shows a line sample, the style's name (Solid, Dashed, Dotted, Custom; "No Color" while
///   [`stroked`](Self::stroked) is false) and a chevron. Its accessible name and tooltip are the title, "Stroke
///   Options", with the style's name as its value.
/// - A click, Enter or Space opens the popover below the field and focus moves into it; Escape closes it and returns
///   focus to the field; a press outside closes it and reaches nothing under it. It closes when the
///   [`target`](Self::target) changes, when the value changes from outside (Undo, another control; the width aside)
///   and when the field is disabled.
/// - `open` is bound to the popover: the button writes whether it is open, and a change of the bound value opens or
///   closes it.
/// - The editor opens from the value, or from [`StrokeStyle::default`] when the value is mixed or fails
///   [`StrokeStyle::validate`]. An edit is the button's edit of the value. While the user has deleted the text of a
///   number field, the value is the one from before the typing, so a mixed value is mixed again. A value that fails
///   `validate` is the style that the editor opened from until Enter or Escape ends the edit. What another control of
///   the editor sets during an edit stays when that edit is canceled. Over a mixed value it sets the whole style of every
///   item, as any other pick does.
///
/// ```ignore
/// let out = StrokeButton::new("Stroke", Bind::bound(&mut style), Bind::bound(&mut open)).closed(true).target(layer).show(ui);
/// ```
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(overlay)]
pub struct StrokeButton<'a> {
    #[common]
    common: Common,
    value: Bind<'a, StrokeStyle>,
    open: Bind<'a, bool>,
    /// Whether the path is closed, as [`StrokeEditor::closed`].
    #[prop]
    closed: bool,
    /// Whether the path has corners, as [`StrokeEditor::corners`].
    #[prop]
    corners: bool,
    /// The editor's sections.
    #[prop]
    sections: StrokeSections,
    /// The host's key of what the stroke belongs to (a layer); the popover closes when it changes.
    #[prop]
    target: Option<u64>,
    /// Whether the shape has a stroke (PhotoCraft: a width above 0). Off shows "No Color".
    #[prop]
    stroked: bool,
}

impl<'a> StrokeButton<'a> {
    /// A button named `label` over `value`, as wide as its widest face; `open` follows whether the popover is open.
    pub fn new(label: impl Into<Label>, value: Bind<'a, StrokeStyle>, open: Bind<'a, bool>) -> Self {
        StrokeButton {
            common: Common::new(),
            value,
            open,
            closed: true,
            corners: true,
            sections: StrokeSections::POPOVER,
            target: None,
            stroked: true,
        }
        .label(label)
        .sizing(Sizing::Content)
    }

    /// The name the face shows for `style`.
    fn name(&self, words: &StrokeWords, style: Option<&StrokeStyle>) -> Label {
        let Some(style) = style.filter(|_| self.stroked) else { return words.no_color.clone() };
        match style.line_style() {
            LineStyle::Solid => words.solid.clone(),
            LineStyle::Dashed => words.dashed.clone(),
            LineStyle::Dotted => words.dotted.clone(),
            LineStyle::Custom => words.custom.clone(),
        }
    }

    /// The face of a field showing `text`, with the sample of `style` when the shape has a stroke. The measured
    /// candidates and the painted face are both built here.
    fn face_of(&self, text: Label, style: Option<StrokeStyle>) -> SelectFace<'static> {
        let style = style.filter(|_| self.stroked);
        SelectFace::new(text).thumb(ThumbAspect::new(SAMPLE_ASPECT.0, SAMPLE_ASPECT.1), move |cx, rect| match style {
            Some(style) => StrokePreview::sized(&style, rect).paint(cx, rect),
            None => StrokePreview::paint_off(cx, rect),
        })
    }

    /// Cancels the running edit, which gives the whole value from before it back. `left` is the editor's style without
    /// the canceled number: what the editor's other controls changed in it during the edit is set after the cancel.
    fn cancel_number(cx: &mut Cx<'_, Self>, reason: CancelReason, left: Option<StrokeStyle>) {
        let before = cx.gesture_before();
        cx.cancel(reason);
        let Some(left) = left.filter(|left| left.validate().is_ok()) else { return };
        let is_changed = match &before {
            Some(Mixed::Same(held)) if held.validate().is_ok() => cx.value() != Some(&left),
            // Over a mixed or an invalid value the editor opens from the default style.
            Some(_) => !same_but_width(Some(&left), Some(&StrokeStyle::default())),
            None => false,
        };
        if is_changed {
            cx.set(left);
        }
    }
}

impl Component for StrokeButton<'_> {
    const ROLE: Role = Role::BUTTON;
    const SHOWS_LABEL: bool = false;
    type Style = StrokeButtonStyle;
    type Output = EditResponse<StrokeStyle>;

    fn style(cx: &StyleCx<'_>, _: StrokeButtonStyleKey) -> StrokeButtonStyle {
        StrokeButtonStyle { surface: cx.dropdown(), metrics: craft_behavior::Metrics::new(), focus: cx.focus_look() }
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS
    }

    /// The widest face that can show, so the field keeps its width whichever name is shown.
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let words = cx.words::<StrokeWords>();
        let sample = StrokeStyle::default();
        let names = [LineStyle::Solid, LineStyle::Dashed, LineStyle::Dotted, LineStyle::Custom];
        let mut size = cx.face(self.face_of(words.no_color.clone(), None));
        for line in names {
            let style = sample.with_line_style(line);
            size = size.max(cx.face(self.face_of(self.name(&words, Some(&style)), Some(style))));
        }
        size
    }

    fn parts(&mut self, rect: egui::Rect, cx: &mut PartsCx<'_, Self>) {
        cx.part(FACE, rect)
            .sense(Sense::CLICK | Sense::HOVER | Sense::TAKE_FOCUS)
            .priority(HitPriority::new(HitLevel::Body, 0))
            .pointer_only("Enter and Space open the stroke options")
            .toggles("editor");
    }

    fn bind(&mut self) -> Option<BindMut<'_, StrokeStyle>> {
        Some(self.value.reborrow())
    }

    fn flips_on_activation(&self, _: &Cx<'_, Self>, part: Option<craft_behavior::PartRef>) -> bool {
        part.is_none()
    }

    /// Enter and Space toggle the popover (a click does through the face's `toggles`). A change of target, or of the
    /// value from outside, closes it. `open` is bound to the popover.
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let popup = cx.popup("editor");
        toggle_on_key(cx, popup);
        let is_open = popup.is_open(cx);
        if is_open {
            let held = cx.value().cloned();
            let opened = cx.memory::<Opened>().clone();
            match opened.0 {
                Some(seen) if seen.target != self.target || !same_but_width(held.as_ref(), seen.value.as_ref()) => popup.close(cx),
                Some(_) => {}
                None => *cx.memory::<Opened>() = Opened(Some(Seen { target: self.target, value: held })),
            }
        } else {
            *cx.memory::<Opened>() = Opened(None);
        }
        popup.bind_open(cx, self.open.reborrow());
    }

    /// The popover: the editor over the value, from the title.
    fn overlay(&mut self, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, Self>) {
        let popup = cx.popup("editor");
        let words = cx.words::<StrokeWords>();
        let style = cx.value().filter(|style| style.validate().is_ok()).cloned().unwrap_or_default();
        let (sections, closed, corners) = (self.sections, self.closed, self.corners);
        let out = ui.show(popup, Overlay::popover(), |ui, _| {
            Text::new(words.title.clone()).role(TypeRole::BodyStrong).show(ui);
            StrokeEditor::new(words.title.clone(), Bind::given(style.clone())).sections(sections).closed(closed).corners(corners).show(ui)
        });
        let Some(out) = out else { return };
        let is_mixed = matches!(cx.gesture_before(), Some(Mixed::Mixed));
        let gives_back = |(event, field): (&EditEvent<StrokeStyle>, &StrokeField)| match event {
            EditEvent::Cancel { before: Some(Mixed::Same(left)), .. } => left.validate().is_ok(),
            EditEvent::Update { .. } => is_mixed && out.empty_draft == Some(*field),
            _ => false,
        };
        let canceled = cx.gesture_before().and_then(|_| out.events.iter().zip(&out.event_fields).position(gives_back));
        for (at, (event, field)) in out.events.into_iter().zip(out.event_fields).enumerate() {
            let emptied = out.empty_draft == Some(field);
            match event {
                // A setting made before the cancel of the running number is set after it, without the number. It is then
                // one step, and the cancel still finds its gesture.
                EditEvent::Set { .. } if canceled.is_some_and(|canceled| at < canceled) => {}
                EditEvent::Set { after, .. } => cx.set(after),
                EditEvent::Begin { .. } => cx.begin(),
                // Items that differ have no one style to go back to, so the edit ends and each has its own style again.
                EditEvent::Update { value, .. } if emptied && matches!(cx.gesture_before(), Some(Mixed::Mixed)) => {
                    Self::cancel_number(cx, CancelReason::Dismissed, Some(value));
                }
                EditEvent::Update { value, .. } => cx.propose(value),
                EditEvent::Commit { after, .. } => {
                    cx.propose(after);
                    cx.commit();
                }
                EditEvent::Cancel { reason, before, .. } => Self::cancel_number(cx, reason, before.and_then(|before| before.same().cloned())),
                _ => {}
            }
            // The value after the editor's edit is what the host holds next: recorded, so it does not count as a change
            // from outside.
            let value = cx.value().cloned();
            if let Some(seen) = cx.memory::<Opened>().0.as_mut() {
                seen.value = value;
            }
        }
    }

    /// The style's name as the value.
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let words = cx.words::<StrokeWords>();
        access.value(self.name(&words, cx.value()).as_str().to_owned());
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let words = cx.words::<StrokeWords>();
        let style = cx.value().cloned();
        ui.face(FACE, self.face_of(self.name(&words, style.as_ref()), style));
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<StrokeStyle> {
        cx.edit_response()
    }
}
