//! A tooltip's spec and the frame's hovered hint: the parts of the tooltip mechanism (`contract::tooltip`) the runtime
//! reads, a field label's tooltip and the end hook's clearing of a hint no subject wrote.

use crate::runtime::egui::pass;
use crate::runtime::env::Label;
use crate::runtime::frame::{self, PerViewport, Stamped};
use crate::runtime::pointer;
use crate::runtime::reads::BindKey;

/// A tooltip: one type for components and parts.
#[derive(Clone, Debug, PartialEq)]
pub struct Tooltip(Box<TooltipSpec>);

/// What a tooltip shows and when.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TooltipSpec {
    /// The text.
    pub text: Label,
    /// The text shown while the control is disabled; the control then stays focusable.
    pub disabled_text: Option<Label>,
    /// A second row under the text, in the secondary text colour: what a key or a click does there. It shows with
    /// the text, not with the disabled text, and on the tooltip's card only: the frame's hovered hint
    /// ([`hovered_hint`]) and a canvas tool's `ToolResponse::tip` carry the text without it.
    pub hint: Option<Label>,
    /// Where it appears.
    pub at: TooltipAt,
    /// When it appears.
    pub when: TooltipWhen,
    /// Seconds the pointer or the keyboard rests on the subject before it appears, in place of the common delay.
    pub(crate) delay: Option<f64>,
    /// Whether rich content can show when the window's plain tooltips are disabled.
    pub(crate) independent_rich_content: bool,
}

/// Where a tooltip appears.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TooltipAt {
    /// Below the control.
    Control,
    /// At the pointer.
    Pointer,
}

/// When a tooltip appears.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TooltipWhen {
    /// After the hover delay.
    Hover,
    /// At once.
    Now,
}

impl TooltipSpec {
    /// A tooltip of `text` under the control, after the hover delay.
    pub fn new(text: impl Into<Label>) -> Self {
        TooltipSpec {
            text: text.into(),
            disabled_text: None,
            hint: None,
            at: TooltipAt::Control,
            when: TooltipWhen::Hover,
            delay: None,
            independent_rich_content: false,
        }
    }

    /// The text shown while the control is disabled.
    pub fn disabled_text(mut self, text: impl Into<Label>) -> Self {
        self.disabled_text = Some(text.into());
        self
    }

    /// A second row under the text, set apart from it and in the secondary text colour: a link's address with
    /// "Ctrl+Click to follow link" under it. The tooltip's accessible name is the text, a line break and the hint.
    /// The row shows on the card only: the frame's hovered hint ([`hovered_hint`]), which a status bar's hint well
    /// reads, and a canvas tool's `ToolResponse::tip` still carry the text alone.
    pub fn hint(mut self, text: impl Into<Label>) -> Self {
        self.hint = Some(text.into());
        self
    }

    /// Where it appears.
    pub const fn at(mut self, at: TooltipAt) -> Self {
        self.at = at;
        self
    }

    /// When it appears.
    pub const fn when(mut self, when: TooltipWhen) -> Self {
        self.when = when;
        self
    }

    /// Waits `seconds` in place of the common delay (`contract::tooltip::DELAY`). A tooltip that follows another one at
    /// once still does, and one that appears [`Now`](TooltipWhen::Now) waits for nothing. A value that is not
    /// between nothing and an hour keeps the common delay.
    pub fn delay(mut self, seconds: f64) -> Self {
        self.delay = (0.0..=3600.0).contains(&seconds).then_some(seconds);
        self
    }

    /// Allows content from `show_with_tip` to appear even when the window disables tooltips.
    /// Use this for rich content governed by a separate host preference. Text-only tooltips still follow the
    /// window setting.
    pub const fn independent_rich_content(mut self) -> Self {
        self.independent_rich_content = true;
        self
    }
}

impl From<TooltipSpec> for Tooltip {
    fn from(spec: TooltipSpec) -> Self {
        Tooltip(Box::new(spec))
    }
}

impl<T: Into<Label>> From<T> for Tooltip {
    fn from(text: T) -> Self {
        Tooltip(Box::new(TooltipSpec::new(text)))
    }
}

impl Tooltip {
    /// What the tooltip shows and when.
    pub fn spec(&self) -> &TooltipSpec {
        &self.0
    }
}

/// The text the tooltip mechanism resolves this pass for the hovered part (part tip, else member tip, else command
/// hint), whether or not popups are on; `None` when nothing hinted is hovered. It shows no popup and asks for no
/// repaint.
///
/// A reader shown before the hovered component (a bar's hint well) reads the hint its subject wrote last, while this
/// pass still hovers that subject, including during a drag away from it, and notes its read here. A write that differs from
/// what it read, or no write at all by the end of the pass, reruns the pass by the value-edit rule, so the frame
/// settles on this frame's hint; a pointer resting or moving on one subject runs one pass per frame.
pub fn hovered_hint(ctx: &egui::Context) -> Option<std::sync::Arc<str>> {
    crate::runtime::reads::note(ctx, BindKey::Record(hint_key()), egui::Id::NULL, crate::runtime::measure::active(ctx), &[]);
    with_hint(ctx, |hint| hint.kept.as_ref().map(|(_, text)| std::sync::Arc::clone(text)))
}

/// The hint text of the pointer's subject. Stamped by the frame, not the pass: `written` lives through the frame's
/// reruns, so the subject writes once per frame, and starts unset with the next frame, which keeps the text only while
/// its subject is still under the pointer or holds the press.
#[derive(Default)]
struct HoveredHint {
    /// The subject whose hover the hint is (the component, or a pointer tip's owner) and its text.
    kept: Option<(egui::Id, std::sync::Arc<str>)>,
    /// A subject wrote the hint in this frame.
    written: bool,
}

impl frame::Stored for HoveredHint {}

/// The key the hint's reads and edits share in the read record.
fn hint_key() -> egui::Id {
    crate::runtime::egui::memory::unique("craft tooltip hovered hint")
}

fn with_hint<R>(ctx: &egui::Context, f: impl FnOnce(&mut HoveredHint) -> R) -> R {
    let viewport = pass::current_viewport(ctx);
    // Asked outside the record's borrow, as the hover lives in another pass record.
    let kept = PerViewport::<Stamped<HoveredHint>>::with_existing(ctx, viewport, |hint| hint.value().kept.as_ref().map(|(subject, _)| *subject));
    // A drag keeps its source hovered beyond its bounds. A collection may own the hint for a pressed member.
    // Dropping that hint here would make the same text written later request another pass every frame.
    let still_hovered = kept.flatten().is_some_and(|subject| pointer::over(ctx, subject) || pointer::held_press_in(ctx, subject).is_some());
    let start = |hint: &mut HoveredHint, _| {
        hint.written = false;
        if !still_hovered {
            hint.kept = None;
        }
    };
    PerViewport::<Stamped<HoveredHint>>::with_pass(ctx, viewport, pass::frame_nr(ctx, viewport), start, f)
}

/// Writes `text` as the frame's hovered hint, for the hovered `subject`. The arena hands its hover to one hit, so one
/// subject writes per frame; a rerun of the frame does not write it again. A write that changes the record reruns the
/// pass when something read it earlier in the pass.
pub(crate) fn note_hint(ctx: &egui::Context, subject: egui::Id, text: &str) {
    // A resting pointer can replay its view. Its hint still needs a writer in every frame, even
    // on a rerun that already wrote it, so record the call before checking the frame stamp.
    crate::runtime::replay::journal(ctx, || (subject, std::sync::Arc::<str>::from(text)), |ctx, (subject, text)| note_hint(ctx, *subject, text));
    let changed = with_hint(ctx, |hint| {
        if hint.written {
            return false;
        }
        hint.written = true;
        if hint.kept.as_ref().is_some_and(|(kept, kept_text)| *kept == subject && **kept_text == *text) {
            return false;
        }
        hint.kept = Some((subject, std::sync::Arc::from(text)));
        true
    });
    if changed {
        crate::runtime::inspect::edited(ctx, BindKey::Record(hint_key()), subject);
    }
}

/// The end of a pass: a hint no subject wrote in this frame is gone, and its going reruns the pass when something read
/// it earlier in the pass (the pointer stays on a subject that no longer has a hint).
pub(crate) fn end_pass(ctx: &egui::Context) {
    let cleared = with_hint(ctx, |hint| !hint.written && hint.kept.take().is_some());
    if cleared {
        crate::runtime::inspect::edited(ctx, BindKey::Record(hint_key()), hint_key());
    }
}
