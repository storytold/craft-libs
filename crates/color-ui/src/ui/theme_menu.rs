//! A colour menu over a DrawingML scheme.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use craft_drawingml::color::{ColorScheme, ColorTransform, Rgba, SchemeSlot};
use craft_ui::contract::{BodyCx, NoValue, Outcome, Pattern};
use craft_ui::runtime::env::Label;
use craft_ui::runtime::requests::{EyedropperRequest, HostAnswer};
use egui::{Response, Ui};

/// A menu body of scheme and standard colours, an optional none row, hex entry and an eyedropper.
#[derive(Pattern)]
pub struct ThemeColorMenu<'a> {
    _scheme: &'a ColorScheme,
}

impl<'a> ThemeColorMenu<'a> {
    /// A colour menu over the scheme, named by the label.
    pub fn new(label: impl Into<Label>, scheme: &'a ColorScheme) -> Self {
        let _ = (label, scheme);
        todo!("wg.F8")
    }

    /// Adds a row for choosing no colour.
    pub fn none(self, label: impl Into<Label>) -> Self {
        let _ = label;
        todo!("wg.F8")
    }

    /// Names the eyedropper request; the label's text is the default key.
    pub fn key(self, key: impl Into<String>) -> Self {
        let _ = key;
        todo!("wg.F8")
    }

    /// Shows the menu body and requests closing after a pick or an eyedropper request.
    pub fn show(self, ui: &mut Ui, cx: &mut BodyCx<'_>) -> ThemeColorMenuOutput {
        let _ = (ui, cx);
        todo!("wg.F8")
    }

    /// Removes the first eyedropper answer for the key and returns its colour as a pick.
    pub fn take_answer(answers: &mut Vec<HostAnswer>, key: &str) -> Option<ColorPick> {
        let _ = (answers, key);
        todo!("wg.F10")
    }
}

/// The menu's one pick or eyedropper request of this pass.
#[non_exhaustive]
pub struct ThemeColorMenuOutput {
    /// The menu's response.
    pub response: Response,
    /// The colour chosen in this pass.
    pub pick: Option<ColorPick>,
    /// The eyedropper request made in this pass.
    pub eyedropper: Option<EyedropperRequest>,
}

impl Outcome for ThemeColorMenuOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        todo!("wg.F9")
    }
}

/// A scheme colour with transforms, an explicit colour, or no colour.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ColorPick {
    /// A style-alias scheme slot and the chosen tint or shade transforms.
    Scheme {
        /// The scheme slot's style alias.
        slot: SchemeSlot,
        /// The selected variant's transforms; empty for the base colour.
        mods: Vec<ColorTransform>,
    },
    /// A standard, hex or eyedropper colour.
    Rgb(Rgba),
    /// No colour.
    None,
}
