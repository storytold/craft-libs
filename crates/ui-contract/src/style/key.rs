//! Keys: the instance inputs a style depends on (`StyleKey`), the environment it depends on (`EnvKey`), and the
//! ink text and icons read on a surface.

use crate::runtime::env::Scale;
use craft_host::target::Os;
use craft_i18n::Direction;
use craft_theme::variant::Tone;
use std::hash::{Hash, Hasher};

/// A `'static` key of the instance inputs a style depends on: unique per component type, so two components that
/// share a `Style` type have separate cache entries. A component with no inputs declares a unit struct.
pub trait StyleKey: Copy + Eq + Hash + Send + Sync + 'static {}

/// The text and icon colour that reads on a surface, resolved at step 12.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum Ink {
    /// On panels, raised and sunken surfaces: the normal text colour.
    #[default]
    OnPanel,
    /// Over pictures and scrims: `text.on_picture`, white in every theme.
    OnDark,
    /// On an accent fill (a brand rail): `text.on_accent_fill`.
    OnAccentFill,
    /// Accent-coloured text on panels and sunken surfaces: a prominent readout.
    Accent,
    /// The secondary text colour on panels and sunken surfaces: a glyph that marks its neighbour without drawing the
    /// eye, such as a sampler's eyedropper beside its swatch.
    Muted,
    /// The text colour of a status or accent tone on panels and sunken surfaces: a glyph that says what its row is in
    /// (a warning mark on an issues tab, an accent mark on a running job). The neutral tone reads as `OnPanel`.
    Tone(Tone),
}

impl Ink {
    /// A number for the style cache key: each ink, and each tone of `Tone`, keys apart.
    pub(crate) const fn key(self) -> u64 {
        match self {
            Ink::OnPanel => 0,
            Ink::OnDark => 1,
            Ink::Accent => 2,
            Ink::Muted => 3,
            Ink::OnAccentFill => 4,
            Ink::Tone(tone) => 16 + tone as u64,
        }
    }
}

impl Ink {
    /// Whether the ink reads on a fill of its own colour, an accent fill or a scrim, where `accent.indicator` would vanish.
    pub const fn on_fill(self) -> bool {
        matches!(self, Ink::OnDark | Ink::OnAccentFill)
    }
}

/// How strongly a control's text reads, on whatever surface ink it has: one idea for a list row's label and a
/// button's (a bypassed effect slot that stays on and enabled reads muted).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TextInk {
    /// `text.normal`.
    #[default]
    Normal,
    /// `text.muted`: a secondary item that is still on.
    Muted,
    /// `text.faint`: a hidden item.
    Dimmed,
    /// `text.disabled`, exempt from the text contrast minimum at standard contrast and 4.5:1 at high contrast: an item
    /// that is out of effect but still takes a press, read clearly apart from `Dimmed`'s faint (an undone history step
    /// under `RedoStepInk::Disabled`).
    Disabled,
    /// `accent.text` for a row's label, with its icon and text cells in `text.normal`: a row that reads as a link,
    /// such as a start page's recent file. Elsewhere it reads as `Normal`.
    Accent,
    /// The row's tone colour (`ListRow::tone`) for its label, as an event log line of a warning or an error; a
    /// neutral tone, and anywhere else, reads as `Normal`.
    Tone,
}

impl TextInk {
    /// The colour of this ink among the theme's `text` colours.
    pub fn color(self, text: &craft_theme::TextColors) -> craft_theme::Rgba {
        match self {
            TextInk::Normal | TextInk::Accent | TextInk::Tone => text.normal,
            TextInk::Muted => text.muted,
            TextInk::Dimmed => text.faint,
            TextInk::Disabled => text.disabled,
        }
    }
}

/// The key of everything a style depends on besides its own key: tokens, direction, scale, the OS, the window's
/// active state, the style-affecting app values, the language of the built-in words and the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct EnvKey(u64);

impl EnvKey {
    /// The key of these inputs. `tokens` is `UiTokens::key` and `values` the hash of the style-affecting app values.
    pub fn new(tokens: u64, direction: Direction, scale: Scale, os: Os, active: bool, values: u64) -> Self {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        tokens.hash(&mut hasher);
        direction.hash(&mut hasher);
        scale.0.to_bits().hash(&mut hasher);
        os.hash(&mut hasher);
        active.hash(&mut hasher);
        values.hash(&mut hasher);
        EnvKey(hasher.finish())
    }

    /// This key with the line height per point of the interface stack's leading face folded in: control heights follow it.
    pub(crate) fn with_line(self, line_ratio: f32) -> Self {
        self.folded(u64::from(line_ratio.to_bits()))
    }

    /// This key with the generations of the scope's built-in words (`Words::generation`) and of the host folded in: text,
    /// and with it sizes, follow the language of the words, and capitals the host's.
    pub(crate) fn with_words(self, words: u64, host: Option<&craft_host::Host>) -> Self {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (self.0, words, host.map(craft_host::Host::generation)).hash(&mut hasher);
        EnvKey(hasher.finish())
    }

    /// This key with the key of the scope `env` folded in, for a context that takes an input from that scope.
    pub(crate) fn with_env(self, env: EnvKey) -> Self {
        self.folded(env.0)
    }

    /// The key of what a context with this key makes from the tokens whose key is `tokens`, which a replaced style may
    /// have put in place of the scope's (`StyleCx::tokens`): each set of tokens gives a key of its own.
    pub(crate) fn with_tokens(self, tokens: u64) -> Self {
        EnvKey(self.0 ^ tokens)
    }

    /// This key with one more input folded in: a face's styles depend on the host's ink as well.
    pub(crate) fn folded(self, input: u64) -> Self {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.0.hash(&mut hasher);
        input.hash(&mut hasher);
        EnvKey(hasher.finish())
    }
}
