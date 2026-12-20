//! `HexField`: a text field over a colour's hex digits, the `#` side label its row shows before it, and `HexCodec`,
//! the codec behind it.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use super::TextField;
use crate::contract::{Bind, GlyphLabel, LabelKind, SideLabel};
use crate::runtime::env::{Env, EnvView, Label};
use craft_behavior::{Caret, Codec, NotAValue, ParseNote};
use craft_i18n::Word;
use craft_theme::Rgba;
use egui::Ui;
use std::borrow::Cow;

/// Where a hex field's `#` stands. An app sets it once at its root (`RootEnv::values`); every hex field in the scope
/// reads it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum HexPrefix {
    /// The digits alone ("2F6BDF"), the `#` before the field as its row's side label ([`HexField::hash_label`]).
    #[default]
    None,
    /// The `#` written in the field's text ("#2F6BDF"), and no side label before the field.
    Hash,
}

/// Whether a hex field reads one digit a channel (`F80`) as a colour. An app sets it once at its root
/// (`RootEnv::values`); every hex field in the scope reads it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum HexShorthand {
    /// The shorthand reads, each digit doubled (`F80` is #FF8800).
    #[default]
    Read,
    /// Only the full digits are a colour: three digits are no colour yet, as FilmCraft's colour editor asked for six.
    Refused,
}

/// A colour's hexadecimal digits, uppercase: `RRGGBB`, or `RGB` with one digit per channel, each channel on its
/// nearest doubled digit (a web colour). With `alpha` the alpha digits follow (`RRGGBBAA`, `RGBA`). Under
/// [`HexPrefix::Hash`] a `#` comes first; under [`HexPrefix::None`] the field's row shows it before the field.
///
/// Typed text reads with or without a leading `#`, in either case: three digits per channel count (`F80` is #FF8800
/// with one digit), and with `alpha` four. A colour typed without alpha digits keeps the alpha it had when editing
/// began. A draft applies as soon as it is a colour. With [`notations`](Self::notations) it also reads the other common
/// ways of writing a colour.
///
/// With [`short_input`](Self::short_input) a six-digit field also reads other counts, as the reference image editor's
/// Color Picker does: fewer digits pad on the left with zeros (`12` is `000012`), and more read as the closest value,
/// `FFFFFF`, with the parse's note saying the typed number was held ([`ParseNote::held`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct HexCodec {
    /// Digits per channel: 1 or 2.
    digits: usize,
    /// Whether the alpha digits are shown and read.
    alpha: bool,
    /// Whether text may also be `0x` digits, `rgb(r, g, b)` or three channel values.
    notations: bool,
    /// Whether the text starts with the `#`.
    prefix: HexPrefix,
    /// Whether the one-digit shorthand of a two-digit codec reads.
    shorthand: HexShorthand,
    /// Whether a six-digit field pads short input and holds long input to `FFFFFF`.
    short_input: bool,
    /// Whether the digits show in lower case.
    lower_case: bool,
}

impl Default for HexCodec {
    fn default() -> Self {
        HexCodec {
            digits: 2,
            alpha: false,
            notations: false,
            prefix: HexPrefix::None,
            shorthand: HexShorthand::Read,
            short_input: false,
            lower_case: false,
        }
    }
}

impl HexCodec {
    /// Where the `#` stands: [`HexPrefix::None`] (the default) or in the text.
    pub fn prefix(mut self, prefix: HexPrefix) -> Self {
        self.prefix = prefix;
        self
    }

    /// Whether one digit a channel reads as a colour ([`HexShorthand`]).
    pub fn shorthand(mut self, shorthand: HexShorthand) -> Self {
        self.shorthand = shorthand;
        self
    }

    /// The text before the digits: the `#` under [`HexPrefix::Hash`].
    fn lead(&self) -> &'static str {
        match self.prefix {
            HexPrefix::None => "",
            HexPrefix::Hash => HexField::HASH,
        }
    }

    /// Digits per channel: 2 (`RRGGBB`, the default) or 1 (`RGB`); other counts take the nearer of those.
    pub fn digits(mut self, per_channel: usize) -> Self {
        self.digits = per_channel.clamp(1, 2);
        self
    }

    /// Whether the alpha digits are shown and read; off by default.
    pub fn alpha(mut self, on: bool) -> Self {
        self.alpha = on;
        self
    }

    /// Whether typed text may also be a colour written another common way: hex digits after `0x`, `rgb(r, g, b)`, or three
    /// channel values 0 to 255 separated by commas or spaces (`12, 34, 56`). Off by default. A colour written with channel
    /// values keeps the alpha it had and applies on commit, as a shorthand does.
    pub fn notations(mut self, on: bool) -> Self {
        self.notations = on;
        self
    }

    /// Whether a six-digit field (two digits per channel, no alpha) reads any count of digits: fewer than six pad on
    /// the left with zeros, three still read as the shorthand, and more than six read as `FFFFFF`, the closest value,
    /// with the typed number noted as held. Such input applies on commit only. Off by default; other forms ignore it.
    pub fn short_input(mut self, on: bool) -> Self {
        self.short_input = on;
        self
    }

    /// Whether the digits show in lower case (`ff8000`, the reference image editor's Color Picker); upper case by
    /// default. Typed digits read in either case.
    pub fn lower_case(mut self, on: bool) -> Self {
        self.lower_case = on;
        self
    }

    /// Whether the short-input reading applies: on, and a six-digit field.
    fn reads_short(&self) -> bool {
        self.short_input && self.digits == 2 && !self.alpha
    }

    /// The channels the text has: three, or four with the alpha.
    fn channels(&self) -> usize {
        if self.alpha { 4 } else { 3 }
    }

    /// The digits of `text`: trimmed and less one `#`, and with `notations` less one `0x`.
    fn digits_of<'t>(&self, text: &'t str) -> &'t str {
        let text = text.trim();
        let text = text.strip_prefix('#').unwrap_or(text);
        match self.notations {
            true => text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")).unwrap_or(text),
            false => text,
        }
    }

    /// With `notations`, the channels of a colour written as `rgb(r, g, b)` or as three values 0 to 255 separated by
    /// commas or spaces.
    fn written(&self, text: &str) -> Option<[u8; 3]> {
        if !self.notations {
            return None;
        }
        let lower = text.trim().to_ascii_lowercase();
        let inner = lower.strip_prefix("rgb").map_or(lower.as_str(), |rest| rest.trim().trim_start_matches('(').trim_end_matches(')'));
        let parts: Vec<&str> = inner.split(|c: char| c == ',' || c.is_whitespace()).filter(|part| !part.is_empty()).collect();
        let [r, g, b] = parts.as_slice() else { return None };
        Some([r.parse().ok()?, g.parse().ok()?, b.parse().ok()?])
    }

    /// Whether `digits` are the shorthand of a two-digit codec: one digit a channel, each read doubled.
    fn is_shorthand(&self, digits: &str) -> bool {
        self.digits == 2 && self.shorthand == HexShorthand::Read && digits.len() == self.channels()
    }
}

impl Codec for HexCodec {
    type Value = Rgba;

    fn format(&self, v: &Rgba) -> String {
        let channels = &v.0[..self.channels()];
        let digits: String = match self.digits {
            1 => channels.iter().map(|value| format!("{:X}", (u16::from(*value) + 8) / 17)).collect(),
            _ => channels.iter().map(|value| format!("{value:02X}")).collect(),
        };
        let digits = if self.lower_case { digits.to_ascii_lowercase() } else { digits };
        format!("{}{digits}", self.lead())
    }

    fn parse(&self, text: &str, start: &Rgba) -> Result<Rgba, NotAValue> {
        self.parse_tagged(text, start).map(|(value, _)| value)
    }

    /// The colour of `text`; with short input, a number longer than six digits is held to `FFFFFF` and the note
    /// carries the number typed.
    fn parse_tagged(&self, text: &str, start: &Rgba) -> Result<(Rgba, ParseNote), NotAValue> {
        let digits = self.digits_of(text);
        if !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            let [.., alpha] = start.0;
            return self.written(text).map(|[r, g, b]| (Rgba([r, g, b, alpha]), ParseNote::default())).ok_or(NotAValue);
        }
        let [.., alpha] = start.0;
        let full = 3 * self.digits;
        if self.reads_short() && digits.len() > full {
            // The number typed, for the note: each digit's value, saturating to infinity for absurd lengths.
            let typed = digits.chars().filter_map(|digit| digit.to_digit(16)).fold(0.0, |number: f64, digit| number * 16.0 + f64::from(digit));
            let mut note = ParseNote::default();
            note.held = Some(typed);
            return Ok((Rgba([255, 255, 255, alpha]), note));
        }
        let doubled: String;
        let padded: String;
        let digits = if self.is_shorthand(digits) {
            doubled = digits.chars().flat_map(|digit| [digit, digit]).collect();
            doubled.as_str()
        } else if self.reads_short() && !digits.is_empty() && digits.len() < full {
            padded = format!("{digits:0>full$}");
            padded.as_str()
        } else {
            digits
        };
        let width = self.digits;
        let channel = |at: usize| {
            let value = u8::from_str_radix(digits.get(at * width..(at + 1) * width)?, 16).ok()?;
            Some(if width == 1 { value * 17 } else { value })
        };
        let [r, g, b, a] = match digits.len() {
            n if n == 3 * width => [channel(0), channel(1), channel(2), Some(alpha)],
            n if self.alpha && n == 4 * width => [channel(0), channel(1), channel(2), channel(3)],
            _ => return Err(NotAValue),
        };
        match (r, g, b, a) {
            (Some(r), Some(g), Some(b), Some(a)) => Ok((Rgba([r, g, b, a]), ParseNote::default())),
            _ => Err(NotAValue),
        }
    }

    /// A shorthand's digits are the start of a full colour (`336` of `336699`): they apply on commit only, as channel
    /// values do (`12, 34, 5` of `12, 34, 56`). With short input, so does every count but six.
    fn applies_as_typed(&self, text: &str) -> bool {
        let digits = self.digits_of(text);
        if !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return false;
        }
        if self.reads_short() {
            return digits.len() == 3 * self.digits;
        }
        !self.is_shorthand(digits)
    }

    fn is_blank(&self, text: &str) -> bool {
        self.digits_of(text).is_empty()
    }

    fn filter(&self, c: char) -> bool {
        // Parse written colours intact: dropping characters can turn a triple into hex or `50%` into the byte 50.
        self.notations || c == '#' || c.is_ascii_hexdigit()
    }

    fn caret_on_focus(&self, _text: &str) -> Caret {
        Caret::All
    }

    fn sample(&self, _current: &Rgba) -> Cow<'_, str> {
        Cow::Owned(format!("{}{}", self.lead(), "0".repeat(self.digits * self.channels())))
    }

    fn whole_paste(&self, pasted: &str) -> bool {
        self.parse(pasted, &Rgba([0, 0, 0, 255])).is_ok()
    }
}

/// A text field over a colour's hexadecimal digits.
pub type HexField<'a> = TextField<'a, HexCodec>;

/// Why a hex field's draft is no colour.
const NOT_HEX: Word = Word::keyed("hexField.unparsed", "Not a hex color");

impl<'a> TextField<'a, HexCodec> {
    /// A hex field named `label` that shows and edits `value` as monospace digits, with the `#` where the scope's
    /// [`HexPrefix`] puts it; sized `Sizing::Content`, it is as wide as its text in that face. A draft that is no
    /// colour says so ("Not a hex color", `TextField::unparsed`). Its row names the digits with
    /// [`hash_label`](Self::hash_label).
    pub fn hex(label: impl Into<Label>, value: Bind<'a, Rgba>) -> Self {
        let mut field = TextField::with_codec(label, value, HexCodec::default()).mono().unparsed(NOT_HEX);
        field.empty = Some(Rgba::rgb(0, 0, 0));
        field.settle = Some(|codec: &mut HexCodec, env: &EnvView<'_>| *codec = codec.prefix(env.get()).shorthand(env.get()));
        field
    }

    /// The text before a hex field's digits.
    pub const HASH: &'static str = "#";

    /// The `#` before a hex field: the glyph side label of the `Field` that holds it, in every place a hex field shows.
    /// It is right under the default [`HexPrefix::None`]; a scope that may set [`HexPrefix::Hash`] takes
    /// [`hash_label_in`](Self::hash_label_in).
    pub fn hash_label() -> SideLabel {
        SideLabel::new().kind(LabelKind::Glyph(GlyphLabel::text(Self::HASH)))
    }

    /// The side label before a hex field in `ui`'s scope: [`hash_label`](Self::hash_label) while the scope's
    /// [`HexPrefix`] leaves the `#` out of the text; under [`HexPrefix::Hash`] the field writes it, and the row shows no
    /// label before the field.
    pub fn hash_label_in(ui: &Ui) -> SideLabel {
        match Env::of(ui).get::<HexPrefix>() {
            HexPrefix::None => Self::hash_label(),
            HexPrefix::Hash => SideLabel::new().kind(LabelKind::Hidden),
        }
    }

    /// Digits per channel: 2 (`RRGGBB`, the default) or 1 (`RGB`, a web colour).
    #[must_use]
    pub fn digits(mut self, per_channel: usize) -> Self {
        self.codec = self.codec.digits(per_channel);
        self
    }

    /// Whether the field also shows and takes the alpha digits; off by default.
    #[must_use]
    pub fn alpha(mut self, on: bool) -> Self {
        self.codec = self.codec.alpha(on);
        self
    }

    /// Whether the field also takes a colour written as `0x` digits, `rgb(r, g, b)` or three channel values; off by
    /// default ([`HexCodec::notations`]).
    #[must_use]
    pub fn notations(mut self, on: bool) -> Self {
        self.codec = self.codec.notations(on);
        self
    }

    /// Whether the digits show in lower case ([`HexCodec::lower_case`]); upper case by default.
    #[must_use]
    pub fn lower_case(mut self, on: bool) -> Self {
        self.codec = self.codec.lower_case(on);
        self
    }

    /// Whether a six-digit field pads short input with zeros and reads input past six digits as `FFFFFF`
    /// ([`HexCodec::short_input`]); off by default. The committed number a field held is reported through
    /// [`held_into`](TextField::held_into).
    #[must_use]
    pub fn short_input(mut self, on: bool) -> Self {
        self.codec = self.codec.short_input(on);
        self
    }
}
