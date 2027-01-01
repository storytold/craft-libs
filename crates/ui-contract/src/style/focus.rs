//! The keyboard focus stays visible through an adjustment. An app may move it between the ring and the surface, so what the
//! pipeline paints is only marked here, and `steps::paint_focus` judges it as it shows. A mark a component draws itself comes
//! back at once where an adjustment hid it. A look no adjustment changed carries no mark and is painted as it is.

use super::cx::StyleCx;
use super::look::{FocusLook, StyleColor, SurfaceLook};
use super::paint::ResizeLineLook;
use super::{StateSet, UiTokens};
use craft_theme::{Flags, State, StateMix, Stateful};
use egui::{Color32, Stroke};

/// The flags of a component that has the keyboard focus.
const KEYS: Flags = Flags::FOCUSED.union(Flags::FOCUS_VISIBLE);

/// How far apart, in one channel, two fills are at least where the fill alone shows the focus: more than any built-in theme
/// but Classic puts between a field and the panel it lies on.
const FILL_STEP: u8 = 32;

/// Whether a line `width` points wide can be seen.
pub(super) fn wide(width: f32) -> bool {
    width.is_finite() && width >= 0.25
}

fn shows(stroke: Stroke) -> bool {
    wide(stroke.width) && stroke.color.a() > 0
}

/// A look the pipeline paints that can show the focus: the ring and the surface of a style.
#[doc(hidden)]
pub trait GuardFocus {
    /// Marks this look of a style an adjustment changed, in this look or in any other field, where `was`, the look before
    /// it, showed the focus.
    fn guard(&mut self, was: &Self, cx: &StyleCx<'_>);
}

impl GuardFocus for FocusLook {
    fn guard(&mut self, was: &Self, _: &StyleCx<'_>) {
        self.guarded = was.guarded || shows(was.stroke);
    }
}

/// A ring the app took out stays as one that doesn't show, which carries the mark.
impl GuardFocus for Option<FocusLook> {
    fn guard(&mut self, was: &Self, cx: &StyleCx<'_>) {
        if let Some(was) = was {
            self.get_or_insert(FocusLook::new(Stroke::NONE, 0.0)).guard(was, cx);
        }
    }
}

impl GuardFocus for SurfaceLook {
    fn guard(&mut self, was: &Self, cx: &StyleCx<'_>) {
        self.guarded = was.guarded || was.tells_focus(cx.tokens, Flags::empty(), None);
    }
}

/// A surface the app took out carries no mark: a style with an optional surface that shows the focus has a ring too.
impl GuardFocus for Option<SurfaceLook> {
    fn guard(&mut self, was: &Self, cx: &StyleCx<'_>) {
        if let (Some(look), Some(was)) = (self, was) {
            look.guard(was, cx);
        }
    }
}

/// A look a component marks the focus with in its own paint.
#[doc(hidden)]
pub trait FocusMark {
    /// Takes `was`, the look before the adjustment, where it showed the focus and this one doesn't.
    fn restore(&mut self, was: &Self);
}

impl FocusMark for FocusLook {
    fn restore(&mut self, was: &Self) {
        if !shows(self.stroke) && shows(was.stroke) {
            *self = *was;
        }
    }
}

impl FocusMark for Option<FocusLook> {
    fn restore(&mut self, was: &Self) {
        if let Some(was) = was {
            self.get_or_insert(FocusLook::new(Stroke::NONE, 0.0)).restore(was);
        }
    }
}

impl FocusMark for StyleColor {
    fn restore(&mut self, was: &Self) {
        if self.0.a() == 0 {
            *self = *was;
        }
    }
}

impl FocusMark for ResizeLineLook {
    fn restore(&mut self, was: &Self) {
        self.focus.restore(&was.focus);
        if !wide(self.focus_width) {
            self.focus_width = was.focus_width;
        }
    }
}

/// A colour by state tells the focus by the difference it makes at rest. Where an adjustment took that away, the focus shows
/// in its old colour, or in the old resting colour where the app's look rests in that one. It takes the place of a focus
/// colour of the app's own, else comes after every other flag, so the flags before it keep their colour. While the focus shows,
/// it lies over the app's hover, pressed and `on` colours, as the colour of any flag does; without it the app's look is unchanged.
impl FocusMark for Stateful<StyleColor> {
    fn restore(&mut self, was: &Self) {
        let at = |ink: &Self, flags| StateSet::new(State::Rest, flags, StateMix::REST).resolve(ink);
        let tells = |ink: &Self| {
            let (with, without) = (at(ink, KEYS).0, at(ink, Flags::empty()).0);
            with != without && (with.a() > 0 || without.a() > 0)
        };
        if tells(self) || !tells(was) {
            return;
        }
        let (focus, rest) = (at(was, KEYS), at(was, Flags::empty()));
        let mark = if at(self, Flags::empty()) == focus { rest } else { focus };
        let own = self.when.iter().position(|(mask, _)| !mask.0.is_empty() && KEYS.contains(mask.0));
        self.when.insert(own.unwrap_or(self.when.len()), (Flags::FOCUS_VISIBLE.into(), mark));
    }
}

impl FocusLook {
    /// Whether an adjustment took away what this ring showed.
    pub(crate) fn lost(&self) -> bool {
        self.guarded && !shows(self.stroke)
    }
}

/// Whether an adjustment changed the style of a component that showed the focus in its ring or its surface, and the surface
/// doesn't tell the focus beside `flags` on a ground of the colour `ground`.
pub(crate) fn lacks_focus(ring: Option<&FocusLook>, surface: Option<&SurfaceLook>, tokens: &UiTokens, flags: Flags, ground: Color32) -> bool {
    let guarded = ring.is_some_and(|ring| ring.guarded) || surface.is_some_and(|surface| surface.guarded);
    guarded && !surface.is_some_and(|surface| surface.tells_focus(tokens, flags, Some(ground)))
}

impl SurfaceLook {
    /// Whether this look has other lines, from the outside in, with the keyboard focus than without it, beside `flags`, or
    /// another fill: one that is `FILL_STEP` apart over `ground`, any other where the ground isn't known. What the surface kind
    /// draws is the same in both. The pointer is left out: a surface whose focus fill is its hover fill tells the focus while
    /// it is hovered too.
    fn tells_focus(&self, tokens: &UiTokens, flags: Flags, ground: Option<Color32>) -> bool {
        let on = f32::from(u8::from(flags.intersects(Flags::ON)));
        let painted = |flags| {
            let state = StateSet::new(State::Rest, flags, StateMix::new(0.0, 0.0, on));
            let (_, ring, border_width) = self.edges(tokens, &state, 1.0);
            let line = |color: Option<StyleColor>, width| color.map(|color| Stroke::new(width, color.egui())).filter(|line| shows(*line));
            let border = |ink: &Option<Stateful<StyleColor>>| line(ink.as_ref().map(|ink| state.resolve(ink)), border_width);
            let lines = [line(ring, self.ring_width), border(&self.border), border(&self.inner)];
            (lines.into_iter().flatten().collect::<Vec<_>>(), state.resolve(&self.fill).egui())
        };
        let ((lines, fill), (rest_lines, rest)) = (painted(flags | KEYS), painted(flags - KEYS));
        lines != rest_lines
            || ground.map_or(fill != rest, |ground| {
                let (fill, rest) = (ground.blend(fill).to_array(), ground.blend(rest).to_array());
                fill.iter().zip(rest).any(|(with, without)| with.abs_diff(without) >= FILL_STEP)
            })
    }
}
