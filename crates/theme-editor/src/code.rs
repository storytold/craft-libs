//! The marks before a code (catalog icons with their words) and coded labels: what the panels show around a source's
//! code. The codes themselves are [`craft_theme::code`]'s.

use craft_behavior::IconId;
use craft_theme::edit::{Modes, Scope};
use craft_theme::{Contrast, Mode};
use craft_ui::contract::{Gap, Props as _, Show as _, ShowContainer as _};
use craft_ui::display::Icon;
use craft_ui::layout_components::Row;
use craft_ui::list::ListRow;
use craft_ui::runtime::env::Label;

/// A mark before a code: what the code is about, as a catalog icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Mark {
    /// The light mode.
    Light,
    /// The dark mode.
    Dark,
    /// The high-contrast layer.
    HighContrast,
    /// The theme a theme is based on.
    Base,
    /// A value changed since saved.
    Changed,
    /// A contrast issue.
    Issue,
    /// A role the contrast pass moved.
    Moved,
    /// The places of a role in the preview.
    Seen,
    /// A role a seed or the picked part drives.
    Driven,
    /// An app icon replaced by the set.
    Replaced,
    /// An app icon generated from a master.
    Generated,
    /// A contrast pair that passes.
    Passes,
    /// A contrast pair that fails.
    Fails,
}

impl Mark {
    /// The catalog icon of the mark.
    pub fn icon(self) -> IconId {
        IconId::new(self.icon_name())
    }

    /// The catalog name of the mark's icon.
    pub fn icon_name(self) -> &'static str {
        match self {
            Mark::Light => "sun",
            Mark::Dark => "moon",
            Mark::HighContrast => "contrast",
            Mark::Base => "layers",
            Mark::Changed | Mark::Replaced => "circle_filled",
            Mark::Issue => "warning",
            Mark::Moved => "wand",
            Mark::Seen => "eye",
            Mark::Driven => "diamond",
            Mark::Generated => "settings",
            Mark::Passes => "check",
            Mark::Fails => "x_circle",
        }
    }

    /// The mark's name: its tooltip and accessible name.
    pub fn word(self) -> &'static str {
        match self {
            Mark::Light => "light",
            Mark::Dark => "dark",
            Mark::HighContrast => "high contrast",
            Mark::Base => "based on",
            Mark::Changed => "changed",
            Mark::Issue => "contrast issue",
            Mark::Moved => "moved by the contrast pass",
            Mark::Seen => "places in the preview",
            Mark::Driven => "driven",
            Mark::Replaced => "replaced",
            Mark::Generated => "generated",
            Mark::Passes => "passes",
            Mark::Fails => "fails",
        }
    }

    /// The mark of `mode`.
    pub fn of_mode(mode: Mode) -> Mark {
        if mode == Mode::Light { Mark::Light } else { Mark::Dark }
    }

    /// Shows the icon of the mark with its name as the tooltip.
    pub fn show(self, ui: &mut egui::Ui) {
        Icon::new(self.icon().into()).tooltip(self.word()).show(ui);
    }
}

/// The marks of the modes a [`Modes`] value writes: both for linked modes.
pub fn modes_marks(modes: Modes) -> Vec<Mark> {
    match modes {
        Modes::Linked => vec![Mark::Light, Mark::Dark],
        Modes::One(mode) => vec![Mark::of_mode(mode)],
    }
}

/// A code with the marks before it: `sun accent`, `layers artcraft`. Panels show a code through it, so no glyph a font
/// may lack stands in a label.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Coded {
    /// The marks, in order.
    pub marks: Vec<Mark>,
    /// The code.
    pub text: String,
}

impl Coded {
    /// `text` with `marks` before it.
    pub fn new(marks: impl IntoIterator<Item = Mark>, text: impl Into<String>) -> Self {
        Coded { marks: marks.into_iter().collect(), text: text.into() }
    }

    /// Shows the marks and the code in a row.
    pub fn show(&self, ui: &mut egui::Ui) {
        Row::new().gap(Gap::Tight).show(ui, |ui, _| {
            for mark in &self.marks {
                mark.show(ui);
            }
            craft_ui::display::Text::new(self.text.clone()).show(ui);
        });
    }

    /// `row` with the marks as trailing icons.
    pub fn on_row(&self, mut row: ListRow<'static>) -> ListRow<'static> {
        for mark in &self.marks {
            row = row.trailing_icon(mark.icon(), Label::from(mark.word()));
        }
        row
    }

    /// The code in words, marks first: `light accent`. Names, labels of undo steps and tests read it.
    pub fn words(&self) -> String {
        self.marks.iter().map(|mark| mark.word()).chain(std::iter::once(self.text.as_str())).collect::<Vec<_>>().join(" ")
    }
}

/// The scope as a code: `all apps` or the app's id, marked high contrast in high contrast.
pub fn scope_code(scope: &Scope) -> Coded {
    let text = scope.app.as_ref().map_or_else(|| "all apps".to_owned(), |app| app.as_str().to_owned());
    Coded::new((scope.contrast == Contrast::High).then_some(Mark::HighContrast), text)
}
