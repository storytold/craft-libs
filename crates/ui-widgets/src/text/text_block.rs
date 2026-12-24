//! `TextBlock`: a long read-only text in a box of its own, with a scroll and a Copy button.

pub(crate) mod scrolled;
#[cfg(feature = "suite")]
pub(crate) mod stories;

use self::scrolled::ScrolledText;
use super::words::TextWords;
use crate::buttons::IconButton;
use crate::contract::{NoValue, Outcome, Pad, Props as _, Show as _, ShowContainer as _, clicked};
use crate::layout_components::Stack;
use crate::runtime::commands::{ClipItem, ClipboardHandle};
use crate::runtime::env::{Env, Label};
use crate::style::SurfaceKind;
use craft_behavior::IconId;
use egui::{Response, Ui};

/// The most lines a block shows unless `lines` sets them.
const LINES: usize = 12;

/// How high the box is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BoxHeight {
    /// As its text, up to this many lines.
    Lines(usize),
    /// All the room it is given.
    Fills,
}

/// A long read-only monospace text: a log, a licence, a list of commands. It scrolls in a box of its own, where Tab
/// reaches it and the arrows, Page Up, Page Down, Home and End move it. A press selects in it, and its Copy button
/// copies it all.
///
/// The box is as high as its text, up to twelve [`lines`](Self::lines). Lines too long for it wrap.
#[derive(crate::contract::Pattern)]
#[must_use = "show the block with `show`"]
pub struct TextBlock<'a> {
    label: Label,
    text: &'a str,
    wrap: bool,
    height: BoxHeight,
    follows_end: bool,
}

impl<'a> TextBlock<'a> {
    /// A block named `label` that shows `text`.
    pub fn new(label: impl Into<Label>, text: &'a str) -> Self {
        TextBlock { label: label.into(), text, wrap: true, height: BoxHeight::Lines(LINES), follows_end: false }
    }

    /// Whether lines too long for the box wrap (the default); off, the box scrolls sideways too.
    pub fn wrap(mut self, on: bool) -> Self {
        self.wrap = on;
        self
    }

    /// The most lines the box shows before it scrolls, at least one.
    pub fn lines(mut self, lines: usize) -> Self {
        self.height = BoxHeight::Lines(lines.max(1));
        self
    }

    /// The box takes all the height it is given, in place of a number of lines: a log that fills its window. A page
    /// that scrolls gives it none, so a block there keeps its lines.
    pub fn fills(mut self) -> Self {
        self.height = BoxHeight::Fills;
        self
    }

    /// The box opens at the end of the text and stays there as the text grows, until the user scrolls up: a live log.
    pub fn follows_end(mut self) -> Self {
        self.follows_end = true;
        self
    }

    /// Shows the block.
    pub fn show(self, ui: &mut Ui) -> TextBlockOutput {
        let copy = Env::of(ui).words::<TextWords>().copy.clone();
        let mut copied = false;
        let sized = if self.height == BoxHeight::Fills { Stack::new().fill() } else { Stack::new().fill_width() };
        let response = sized
            .label(self.label.clone())
            .surface(SurfaceKind::Sunken)
            .pad(Pad::Control)
            .footer(|ui, _| copied = clicked(&IconButton::new(IconId::new("copy")).label(copy.clone()).show(ui).response))
            .footer_beside()
            .show(ui, |ui, _| {
                ScrolledText::new(self.label.clone(), self.text, self.wrap, self.height, self.follows_end).show(ui);
            })
            .output;
        if copied {
            let _ = ClipboardHandle::of(ui.ctx()).offer(&[ClipItem::Text(self.text.into())]);
        }
        TextBlockOutput { response, copied }
    }
}

/// What a text block reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct TextBlockOutput {
    /// The box's response.
    pub response: Response,
    /// Whether the Copy button copied the text in this pass.
    pub copied: bool,
}

impl Outcome for TextBlockOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}
