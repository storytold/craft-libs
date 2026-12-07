//! `HexField`: a text field over a colour's hex digits, the `#` side label its row shows before it, and `HexCodec`,
//! the codec behind it.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use super::TextField;
use crate::contract::{Bind, GlyphLabel, LabelKind, SideLabel};
use crate::runtime::env::{Env, EnvView, Label};
use craft_behavior::{Caret, Codec, NotAValue};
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
/// began. A draft applies as soon as it is a colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct HexCodec {
    /// Digits per channel: 1 or 2.
    digits: usize,
    /// Whether the alpha digits are shown and read.
    alpha: bool,
    /// Whether the text starts with the `#`.
    prefix: HexPrefix,
    /// Whether the one-digit shorthand of a two-digit codec reads.
    shorthand: HexShorthand,
}

impl Default for HexCodec {
    fn default() -> Self {
        HexCodec { digits: 2, alpha: false, prefix: HexPrefix::None, shorthand: HexShorthand::Read }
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

    /// The channels the text has: three, or four with the alpha.
    fn channels(&self) -> usize {
        if self.alpha { 4 } else { 3 }
    }

    /// The digits of `text`: trimmed and less one `#`.
    fn digits_of(text: &str) -> &str {
        let text = text.trim();
        text.strip_prefix('#').unwrap_or(text)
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
        format!("{}{digits}", self.lead())
    }

    fn parse(&self, text: &str, start: &Rgba) -> Result<Rgba, NotAValue> {
        let digits = Self::digits_of(text);
        if !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(NotAValue);
        }
        let doubled: String;
        let digits = if self.is_shorthand(digits) {
            doubled = digits.chars().flat_map(|digit| [digit, digit]).collect();
            doubled.as_str()
        } else {
            digits
        };
        let width = self.digits;
        let channel = |at: usize| {
            let value = u8::from_str_radix(digits.get(at * width..(at + 1) * width)?, 16).ok()?;
            Some(if width == 1 { value * 17 } else { value })
        };
        let [.., alpha] = start.0;
        let [r, g, b, a] = match digits.len() {
            n if n == 3 * width => [channel(0), channel(1), channel(2), Some(alpha)],
            n if self.alpha && n == 4 * width => [channel(0), channel(1), channel(2), channel(3)],
            _ => return Err(NotAValue),
        };
        match (r, g, b, a) {
            (Some(r), Some(g), Some(b), Some(a)) => Ok(Rgba([r, g, b, a])),
            _ => Err(NotAValue),
        }
    }

    /// A shorthand's digits are the start of a full colour (`336` of `336699`): they apply on commit only.
    fn applies_as_typed(&self, text: &str) -> bool {
        !self.is_shorthand(Self::digits_of(text))
    }

    fn filter(&self, c: char) -> bool {
        c == '#' || c.is_ascii_hexdigit()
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
}
