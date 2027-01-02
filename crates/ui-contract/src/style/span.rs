//! `Span`: one styled stretch of a text run.

use craft_theme::TypeRole;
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
    /// The monospace face.
    pub mono: bool,
    /// A mono span set at its run's role size instead of the theme's mono size.
    pub role_size: bool,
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
    /// The type role that gives the span its size and its face instead of the run's. The letter case stays the run's.
    pub role: Option<TypeRole>,
    /// Drawn in the ink of this tone; `muted`, `shortcut` and `link` go before it.
    pub tone: Option<Tone>,
    /// Drawn in the accent itself, for a sign and not for words; before `tone`.
    pub accent: bool,
}

impl<'a> Span<'a> {
    /// A plain span.
    pub fn new(text: impl Into<Cow<'a, str>>) -> Self {
        Span {
            text: text.into(),
            italic: false,
            tabular: false,
            mono: false,
            role_size: false,
            muted: false,
            shortcut: false,
            highlight: false,
            underline: false,
            strikethrough: false,
            strong: false,
            link: false,
            flag: None,
            role: None,
            tone: None,
            accent: false,
        }
    }

    /// Sets the span at the size and in the face of `role`: a smaller note in a line of body text.
    pub fn role(mut self, role: TypeRole) -> Self {
        self.role = Some(role);
        self
    }

    /// Draws the span in the ink of `tone`.
    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = Some(tone);
        self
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

    /// The monospace face, at the theme's mono size.
    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }

    /// Sets a mono span at its run's role size instead of the theme's mono size: a readout that grows through the type
    /// roles. A span that is not mono keeps its role's size anyway.
    pub fn at_role_size(mut self) -> Self {
        self.role_size = true;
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
