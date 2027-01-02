//! Text and number fields: `TextField<C>` and `NumberField` on the text part (18.3).

mod adorn;
pub(crate) mod alt_text;
pub(crate) mod chips;
mod completions;
pub(crate) mod detail_text;
pub(crate) mod hex;
pub(crate) mod linked;
pub(crate) mod number;
pub(crate) mod selectable_text;
pub(crate) mod text_block;
pub(crate) mod text_field;
pub(crate) mod word_run;
mod words;
pub(crate) mod zoom_field;

pub use adorn::{Adornment, Placed, adorned_height, place, reserve};
pub(crate) use adorn::{FieldLine, adorned_height_in, place_in, reserve_in};
pub use alt_text::{AltText, AltTextField, AltTextFieldStyle, AltTextWords};
pub use chips::{ChipCodec, ChipField, ChipFieldOutput, ChipFieldStyle, ChipWords, PartialChips};
pub use detail_text::{DetailText, DetailTextStyle};
pub use hex::{HexCodec, HexField, HexPrefix, HexShorthand};
pub use linked::{LinkMode, LinkedFields, LinkedFieldsStyle, LinkedLayout, LinkedOutput, LinkedWords, follow_equal, follow_ratio, link_toggle};
pub use number::{
    NamedOr, NumberEnter, NumberFace, NumberField, NumberFit, NumberFormat, NumberKeys, NumberLook, NumberName, NumberOutput, NumberPick,
    NumberPrecision, NumberStepper, NumberStyle, NumberValue, NumberWheelSteps, PopupSliderEscape, PopupSliderPlace, PresetClick, RangeAlert,
    StepArrows, UnitPlacement,
};
pub use selectable_text::{SelectableStyle, SelectableText};
pub use text_block::{TextBlock, TextBlockOutput};
pub use text_field::TextField;
pub use word_run::{RunWord, WordRange, WordRun, WordRunOutput, WordRunStyle, WordState};
pub use words::TextWords;
pub use zoom_field::{InvalidZoom, ZoomField, ZoomFieldOutput, ZoomScale};

use crate::contract::Bind;
use crate::primitives::TextKey;
use crate::style::{ComponentStyle, IconLook, Ink, StyleCx, SurfaceLook, TextLook, TypeRole};
use craft_behavior::{Insets, Metrics, PartKey};
use craft_theme::{ControlSize, Stateful, States};
use egui::Vec2;

pub use craft_ui_contract::style::FieldLook;

/// The style of a text field: padding and minimum size from the control metrics, and the sizes of the adornments
/// a field draws beside its text (`adorn::place`).
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct FieldStyle {
    /// The surface: fill, border and corners.
    #[style(surface)]
    pub surface: SurfaceLook,
    /// Padding, the gap between adornments and the text, a control high, and `size.length.field` at the control's size
    /// wide where the room allows; a row that lacks room narrows it to `size.length.short`.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The text the user edits, its placeholder and its fixed prefix. Its letter case sets the placeholder and the prefix;
    /// the value always shows as typed. A width counted in characters is counted at the role's own size, so an app that
    /// scales the text sets `metrics.ideal_width` too; a text wider than the field scrolls. It is no `#[style(text)]`: that
    /// is the ink of the faces a field paints, which read in the surface's.
    pub text: TextLook,
    /// A glyph adornment: its side and colour.
    #[style(icon)]
    pub glyph: IconLook,
    /// The side of a button adornment: the small control height, whatever the field's size.
    pub button: f32,
    /// The sides of a glyph and a button by the tokens.
    #[style(closed = "they are what `glyph` and `button` start from, which tells a part an adjustment enlarged")]
    own: [f32; 2],
    /// The padding at the start and the end by the tokens.
    #[style(closed = "it is what `metrics.padding` starts from, which tells a padding an adjustment enlarged")]
    own_pad: [f32; 2],
}

/// The space above the first and below the last of the lines of a multi-line text in a field of `metrics`, its lines
/// `line` high: that of a single line in its control, so a box of `n` lines shows them whole.
pub(crate) fn lines_inset(metrics: &Metrics, line: f32) -> f32 {
    ((metrics.min_size.y - line) / 2.0).max(0.0)
}

impl FieldStyle {
    /// The style a text-like field reads from the theme.
    pub fn at(cx: &StyleCx<'_>) -> FieldStyle {
        let control = cx.control();
        let metrics = Metrics::new()
            .padding(Insets::horizontal(control.pad_x))
            .gap(control.gap)
            .min_size(Vec2::new(cx.tokens.size.length.short, crate::buttons::row_height(cx, control.height)))
            .ideal_width(control.field)
            // Where a row shrinks it, a field narrows to its padding and one glyph; what it shows there (an
            // ellipsis, its adornments) its content measure adds.
            .least_width(2.0 * control.pad_x + control.icon);
        let ink = cx.ink(Ink::OnPanel);
        let off = cx.color(cx.tokens.color.text.disabled);
        let glyph = IconLook::new(control.icon, Stateful::new(ink).off(States::new(ink, ink, ink, off)));
        let button = cx.control_of(ControlSize::Sm).height;
        let surface = cx.field();
        let text = TextLook::new(TypeRole::Body, cx.text_on(&surface));
        FieldStyle { surface, metrics, text, glyph, button, own: [control.icon, button], own_pad: [control.pad_x; 2] }
    }

    /// The look a field sized by the texts it can hold measures them in: body text is measured in the label role, half a
    /// point smaller, and scrolls the rest; any other role is measured as it is drawn.
    #[doc(hidden)]
    pub fn sample_text(text: &TextLook) -> TextLook {
        // design: allow[style/text-role](picks the role the same look is measured in)
        if text.role == TypeRole::Body { text.in_role(TypeRole::Label) } else { text.clone() }
    }

    /// The style for `look`: `Inline` takes [`StyleCx::inline_field`]'s surface (its hover by the app's
    /// [`InlineHover`](crate::style::InlineHover)), and in a rack of dense rows ([`ControlPlace::Rack`]) it stands as
    /// its text does, a body line and `space.gap.tight` high and its text half that gap in from each side, as a rack's
    /// buttons stand a caption line high. `Quiet` uses the bar background and a quieter edge until focus.
    ///
    /// [`ControlPlace::Rack`]: crate::buttons::ControlPlace::Rack
    #[must_use]
    pub fn look(mut self, cx: &StyleCx<'_>, look: FieldLook) -> FieldStyle {
        if look == FieldLook::Quiet {
            self.surface = cx.quiet_field();
            self.text.color = cx.text_on(&self.surface);
        } else if look == FieldLook::Inline {
            self.surface = cx.inline_field();
            self.text.color = cx.text_on(&self.surface);
            if cx.env::<crate::buttons::ControlPlace>() == crate::buttons::ControlPlace::Rack {
                let tight = cx.tokens.space.gap.tight;
                self.metrics.min_size.y = cx.tokens.typography.get(TypeRole::Body).line_height + tight;
                // Its text stands half the tight gap in from each side too, so a rack's column of values is as narrow
                // as they are (a panner's fields beside its pad).
                self = self.padded(tight / 2.0);
            }
        }
        self
    }

    /// The style with the padding `side` at both ends, as its own: what an adjustment adds to it, every adornment keeps.
    pub(crate) fn padded(mut self, side: f32) -> FieldStyle {
        (self.metrics.padding.start, self.metrics.padding.end) = (side, side);
        self.own_pad = [side; 2];
        self
    }

    /// The style of a field whose `measure` gives its whole width (its widest value or time): the look, padding and
    /// height of a field, with no field length to widen it and no shortest width.
    #[must_use]
    pub fn sized_by_content(mut self) -> FieldStyle {
        self.metrics = self.metrics.min_size(Vec2::new(0.0, self.metrics.min_size.y)).ideal_width(0.0);
        self
    }

    /// The style of a field with no field length to widen it past its shortest width (`size.length.short`): a field
    /// that keeps that width whatever it shows.
    #[must_use]
    pub fn shortest(mut self) -> FieldStyle {
        self.metrics = self.metrics.ideal_width(self.metrics.min_size.x);
        self
    }

    /// The style of a field held at the length `width` (a `size.length` token), whatever value it shows: a ribbon's
    /// font box at the small field length, as wide as a word processor's whichever family it shows. A row that lacks
    /// room still narrows it to `size.length.short`.
    #[must_use]
    pub fn held_at(mut self, width: f32) -> FieldStyle {
        let width = if width.is_finite() { width.max(self.metrics.min_size.x) } else { self.metrics.min_size.x };
        self.metrics = self.metrics.ideal_width(width);
        self
    }

    /// The width of a field that holds `chars` characters: `chars` times the width of a `0` in the body face (CSS's
    /// `ch`), plus the field's padding on both sides. [`held_at`](Self::held_at) takes it as the field's length.
    pub fn chars_width(cx: &StyleCx<'_>, chars: u16) -> f32 {
        Self::chars_width_in(cx, TypeRole::Body, chars)
    }

    /// [`chars_width`](Self::chars_width) with the `0` set in the face of `role`: `TypeRole::Mono` for a field that
    /// draws its text in the monospace face.
    pub(crate) fn chars_width_in(cx: &StyleCx<'_>, role: TypeRole, chars: u16) -> f32 {
        f32::from(chars) * Self::digit_in(cx, role) + 2.0 * cx.control().pad_x
    }

    /// The width of a `0` in the face of `role`; zero where it cannot be measured.
    pub(crate) fn digit_in(cx: &StyleCx<'_>, role: TypeRole) -> f32 {
        let digit = cx.text_width(role, "0");
        if digit.is_finite() && digit > 0.0 { digit } else { 0.0 }
    }

    /// The field's padding, gap and minimum size.
    pub fn metrics(&self) -> Metrics {
        self.metrics
    }

    /// The look of a glyph adornment.
    pub fn glyph(&self) -> &IconLook {
        &self.glyph
    }
}

/// The part key of the one text part.
const TEXT: PartKey = PartKey::new("text");

fn text_part<V>() -> TextKey<V> {
    TextKey::new(TEXT)
}

/// The text field every collection's `rename_editor` and the canvas `Pasteboard`'s page-name rename show over a label:
/// it selects the name on focus, so typing replaces it. It caps nothing: the item's name is the app's, and a rename shows
/// and edits all of it. Every Enter in it is the rename's, also one that leaves the field open (a refused name,
/// Shift+Enter), so none presses the default button of a dialog around it.
pub fn rename_field<'a>(draft: Bind<'a, String>, name: &str) -> TextField<'a> {
    TextField::new(name.to_owned(), draft).select_on_focus().limit(None::<usize>).submits()
}

/// The [`rename_field`] of a collection's `rename_editor`, with what its `items` set for the rename: the part of the name
/// it selects, the length the text may grow to and whether text of several lines enters only its first.
pub(crate) fn collection_rename_field<'a>(draft: Bind<'a, String>, name: &str, items: &crate::contract::CollectionProps) -> TextField<'a> {
    let field = rename_field(draft, name);
    let field = if items.rename_selects_name { field.select_name_on_focus() } else { field };
    let field = if items.rename_first_line { field.line_breaks(crate::primitives::LineBreaks::FirstLine) } else { field };
    match items.rename_max_utf16_units {
        Some(units) => field.max_utf16_units(units),
        None => field,
    }
}
