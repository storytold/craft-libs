//! `EntryRows`: the entries of a picker as the rows of its option list.

use super::dress::{RowDress, SelectPicture};
use crate::contract::{Entry, Props as _, TooltipSpec};
use crate::list::{ChosenOption, HueTarget, ListRow, ThumbAspect, ThumbSize};
use crate::runtime::env::Label;
use crate::style::TypeRole;
use craft_behavior::{DisplayOrder, ItemSource};
use std::borrow::Cow;

/// How an open pick list (a select's, a combo box's, a number field's presets) heads a group of its options. An app sets
/// it once at its root (`RootEnv::values`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum PickListHeading {
    /// A list heading row (`ListRow::heading`).
    #[default]
    Heading,
    /// A muted caption (`ListRow::caption_head`), as a menu heads its groups, so a heading does not read like an
    /// option. FilmCraft's.
    Caption,
    /// The muted title of [`Caption`](Self::Caption) in italics and in its options' size, so it reads as an aside to
    /// them. TextureCraft's.
    ItalicCaption,
}

impl PickListHeading {
    /// The row that heads a group labelled `label`.
    pub(crate) fn row<'r>(self, label: Label) -> ListRow<'r> {
        match self {
            PickListHeading::Heading => ListRow::new(label).heading(),
            PickListHeading::Caption => ListRow::new(label).caption_head(),
            PickListHeading::ItalicCaption => ListRow::new(label).caption_head().italic(true),
        }
    }
}

/// The entries as a collection source, keyed by entry position: the entries are fixed while the list is open, and the
/// list's filter leaves out the ones that do not match.
pub(super) struct EntryRows<'e, 'l, T> {
    entries: &'e [Entry<T>],
    labels: &'l [Label],
    /// The options keep a mark column with a check on the chosen one: not under a look whose fill
    /// alone marks it ([`ChosenOption::marks`]).
    marked: bool,
    /// How a group's heading reads.
    heading: PickListHeading,
    /// The options read in the large body type.
    large: bool,
    /// The options' labels stand close to the edge of their fills.
    snug: bool,
}

impl<'e, 'l, T> EntryRows<'e, 'l, T> {
    pub(super) fn new(entries: &'e [Entry<T>], labels: &'l [Label], chosen: ChosenOption, heading: PickListHeading) -> Self {
        EntryRows { entries, labels, marked: chosen.marks(), heading, large: false, snug: false }
    }

    /// The rows with their options in the large body type when `large`.
    pub(super) fn large(mut self, large: bool) -> Self {
        self.large = large;
        self
    }

    /// The rows with their labels close to the edge of their fills when `snug`.
    pub(super) fn snug(mut self, snug: bool) -> Self {
        self.snug = snug;
        self
    }

    /// The heading at `at`, an italic one in the options' own size.
    fn heading_row<'r>(&self, at: usize) -> ListRow<'r> {
        let row = self.heading.row(self.labels[at].clone());
        match self.heading {
            PickListHeading::ItalicCaption => row.role(if self.large { TypeRole::BodyLarge } else { TypeRole::Body }),
            _ => row,
        }
    }

    /// The row of the entry at `at`: its label, in the entry's hue when it has one, and icon as an option, checked
    /// when it is the `chosen` entry, the app's [`PickListHeading`] row for a heading, a separator row for a separator,
    /// the host's picture as the thumbnail at its aspect and its dress over the rest.
    pub(super) fn row<'r>(
        &self,
        at: usize,
        chosen: Option<usize>,
        dress: Option<&RowDress<'r, T>>,
        picture: Option<(&SelectPicture<'r, T>, ThumbAspect)>,
    ) -> ListRow<'r>
    where
        'e: 'r,
    {
        let entries: &'e [Entry<T>] = self.entries;
        let entry = &entries[at];
        let Some(value) = entry.value() else {
            return if entry.is_heading() { self.heading_row(at) } else { ListRow::separator() };
        };
        let row = ListRow::new(self.labels[at].clone()).option().snug(self.snug).enabled(entry.is_enabled());
        let row = if self.marked { row.check(chosen == Some(at)) } else { row };
        let row = if self.large { row.role(TypeRole::BodyLarge) } else { row };
        // The collection's member node puts the picker's key before the entry key.
        let row = match entry.key_text() {
            Some(key) => row.automation_key(key),
            None => row,
        };
        let row = match entry.hue_of() {
            Some(hue) => row.hue(hue, HueTarget::Label),
            None => row,
        };
        let row = match entry.icon_spec() {
            Some(icon) => row.icon(icon.clone()),
            None => row,
        };
        let row = match picture {
            Some((picture, aspect)) => {
                let picture = picture.clone();
                row.thumb_aspect(ThumbSize::Small, aspect, move |cx, rect| picture.paint(value, cx, rect))
            }
            None => row,
        };
        let row = match (entry.why_disabled(), entry.description_text()) {
            (Some(reason), _) => row.description(reason.as_str()).tooltip(TooltipSpec::new(reason.clone()).disabled_text(reason.clone())),
            (None, Some(text)) if entry.is_enabled() => row.description(text.as_str()).tooltip(TooltipSpec::new(text.clone())),
            _ => row,
        };
        match dress {
            Some(dress) => dress.apply(value, row),
            None => row,
        }
    }
}

impl<T> DisplayOrder<usize> for EntryRows<'_, '_, T> {
    fn len(&self) -> usize {
        self.entries.len()
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.entries.len()).then_some(*key)
    }

    fn is_section(&self, at: usize) -> bool {
        !self.entries[at].is_item()
    }

    fn enabled(&self, at: usize) -> bool {
        self.entries[at].is_enabled()
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        self.entries[at].is_item().then(|| Cow::Borrowed(self.labels[at].as_str()))
    }
}

impl<T> ItemSource<usize> for EntryRows<'_, '_, T> {}
