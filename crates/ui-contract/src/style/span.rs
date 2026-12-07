//! `Span`: one styled stretch of a text run.

use craft_theme::variant::Tone;
use std::borrow::Cow;

/// One styled stretch of a run.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Span<'a> {
    /// The text.
    pub text: Cow<'a, str>,
    /// Italic.
    pub italic: bool,
    /// Tabular figures.
    pub tabular: bool,
    /// Shape the span without the font's contextual alternates.
    pub no_contextual_alternates: bool,
    /// The monospace face.
    pub mono: bool,
    /// The muted text colour.
    pub muted: bool,
    /// A shortcut hint: muted.
    pub shortcut: bool,
    /// A search match highlight.
    pub highlight: bool,
    /// Underlined in the span's colour, `stroke.thin` wide, along the bottom of the line box.
    pub underline: bool,
    /// Struck through in the span's colour, `stroke.thin` wide, as `underline` draws its line.
    pub strikethrough: bool,
    /// The role's semibold face, at the role's size.
    pub strong: bool,
    /// A link in a paragraph: drawn in the run's link colour, and the only part of the paragraph that takes the pointer.
    pub link: bool,
    /// Underlined in the ink of this tone.
    pub flag: Option<Tone>,
}

impl<'a> Span<'a> {
    /// A plain span.
    pub fn new(text: impl Into<Cow<'a, str>>) -> Self {
        Span {
            text: text.into(),
            italic: false,
            tabular: false,
            no_contextual_alternates: false,
            mono: false,
            muted: false,
            shortcut: false,
            highlight: false,
            underline: false,
            strikethrough: false,
            strong: false,
            link: false,
            flag: None,
        }
    }

    /// Makes the span a link: it takes the run's link colour and the pointer.
    pub fn link(mut self) -> Self {
        self.link = true;
        self
    }

    /// Underlines the span in the ink of `tone` (spelling `Bad`, grammar `Info`).
    pub fn flag(mut self, tone: Tone) -> Self {
        self.flag = Some(tone);
        self
    }

    /// Italic.
    pub fn italic(mut self) -> Self {
        self.italic = true;
        self
    }

    /// Tabular figures.
    pub fn tabular(mut self) -> Self {
        self.tabular = true;
        self
    }

    /// Disable contextual alternates while shaping this span.
    pub fn without_contextual_alternates(mut self) -> Self {
        self.no_contextual_alternates = true;
        self
    }

    /// The monospace face.
    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }

    /// The muted colour.
    pub fn muted(mut self) -> Self {
        self.muted = true;
        self
    }

    /// A shortcut hint.
    pub fn shortcut(mut self) -> Self {
        self.shortcut = true;
        self
    }

    /// A match highlight.
    pub fn highlight(mut self) -> Self {
        self.highlight = true;
        self
    }

    /// Underlined: a link, or the mnemonic letter of a menu title.
    pub fn underline(mut self) -> Self {
        self.underline = true;
        self
    }

    /// Struck through: text that stands for something removed or done.
    pub fn strikethrough(mut self) -> Self {
        self.strikethrough = true;
        self
    }

    /// The role's semibold face: a short mark that stands out among the row's other text, such as a layer's `fx`.
    pub fn strong(mut self) -> Self {
        self.strong = true;
        self
    }
}
