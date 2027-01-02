//! `EntryRows`: the entries of a picker as the rows of its option list.

use super::dress::{RowDress, SelectPicture};
use crate::contract::{Entry, Props as _, TooltipSpec};
use crate::list::{ChosenOption, HueTarget, ListRow, ThumbAspect, ThumbSize};
use crate::runtime::env::Label;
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
    /// The muted caption of [`Caption`](Self::Caption) in italics, so a group's title reads as an aside to its
    /// options. TextureCraft's.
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

/// How wide an open pick list (a select's, a combo box's) is beside its field. An app sets it once at its root
/// (`RootEnv::values`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum PickListWidth {
    /// At least as wide as its field.
    #[default]
    Field,
    /// As wide as its rows, from the field's start edge: a list of short options under a wide field stays narrow.
    /// LoopCraft's.
    Content,
}

impl PickListWidth {
    /// The overlay of a pick list, at this width.
    pub(crate) fn apply(self, overlay: crate::contract::Overlay) -> crate::contract::Overlay {
        match self {
            PickListWidth::Field => overlay,
            PickListWidth::Content => overlay.min_width(craft_behavior::overlay::MinWidth::None),
        }
    }
}

/// Each entry's shortcut as shown and as spoken, each passed through `resolve` (the scope's language), for
/// [`EntryRows::new`].
pub(super) fn shortcuts<T>(entries: &[Entry<T>], resolve: impl Fn(&Label) -> Label) -> Vec<Option<(Label, Label)>> {
    entries.iter().map(|entry| Some((resolve(entry.shortcut_text()?), resolve(entry.spoken_shortcut_text()?)))).collect()
}

/// The entries as a collection source, keyed by entry position: the entries are fixed while the list is open, and the
/// list's filter leaves out the ones that do not match.
pub(super) struct EntryRows<'e, 'l, T> {
    entries: &'e [Entry<T>],
    labels: &'l [Label],
    /// Each entry's shortcut as shown and as spoken, resolved like the labels.
    shortcuts: &'l [Option<(Label, Label)>],
    /// The options keep a mark column with a check on the chosen one: not under [`ChosenOption::Accent`], whose fill
    /// alone marks it.
    marked: bool,
    /// How a group's heading reads.
    heading: PickListHeading,
}

impl<'e, 'l, T> EntryRows<'e, 'l, T> {
    pub(super) fn new(
        entries: &'e [Entry<T>],
        labels: &'l [Label],
        shortcuts: &'l [Option<(Label, Label)>],
        chosen: ChosenOption,
        heading: PickListHeading,
    ) -> Self {
        EntryRows { entries, labels, shortcuts, marked: chosen != ChosenOption::Accent, heading }
    }

    /// The row of the entry at `at`: its label, in the entry's hue when it has one, and icon as an option, checked
    /// when it is the `chosen` entry, its shortcut text at the trailing end, the app's [`PickListHeading`] row for a
    /// heading, a separator row for a separator, the host's picture as the thumbnail at its aspect and its dress over
    /// the rest.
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
            return if entry.is_heading() { self.heading.row(self.labels[at].clone()) } else { ListRow::separator() };
        };
        let row = ListRow::new(self.labels[at].clone()).option().enabled(entry.is_enabled());
        let row = if self.marked { row.check(chosen == Some(at)) } else { row };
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
        // The shortcut reads after the label in the name: the trailing text alone has no node.
        let row = match self.shortcuts.get(at).and_then(Option::as_ref) {
            Some((shown, spoken)) => row.trailing(shown.clone()).accessible_name(format!("{}, {}", self.labels[at].as_str(), spoken.as_str())),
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
