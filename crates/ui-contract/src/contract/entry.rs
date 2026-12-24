//! `Entry<T>` (11.4): one row of a value menu or a choice list. Split-button menus, segmented controls, number
//! presets and select options share it, so each shows the same label, icon, checked and disabled states.

use crate::primitives::IconSpec;
use crate::runtime::env::Label;
use crate::style::Hue;
use craft_theme::Srgba;

/// The label of a separator, which has none.
const NO_LABEL: Label = Label::Empty;

/// A row of entries: an item that reports its value when picked, a heading over a group of items, or a separator
/// between groups of items.
#[derive(Clone, Debug, PartialEq, crate::contract::MemoProps)]
pub struct Entry<T> {
    row: Row<T>,
}

#[derive(Clone, Debug, PartialEq, crate::contract::MemoProps)]
enum Row<T> {
    // Boxed: an item's labels make it far larger than a heading or a separator.
    Item(Box<Item<T>>),
    Heading(Label),
    Separator { emphasized: bool },
}

#[derive(Clone, Debug, PartialEq, crate::contract::MemoProps)]
struct Item<T> {
    value: T,
    label: Label,
    closed: Option<Label>,
    icon: Option<IconSpec<'static>>,
    enabled: bool,
    reason: Option<Label>,
    description: Option<Label>,
    checked: bool,
    stepped: bool,
    menu_only: bool,
    marked: bool,
    hue: Option<Hue>,
    key: Option<std::sync::Arc<str>>,
    full_key: Option<std::sync::Arc<str>>,
    shortcut: Option<Label>,
    spoken_shortcut: Option<Label>,
}

impl<T> Entry<T> {
    /// The entry's word reads in `hue` in every chooser. A heading or separator has none.
    #[must_use]
    pub fn hue(mut self, hue: impl Into<Hue>) -> Self {
        if let Row::Item(item) = &mut self.row {
            item.hue = Some(hue.into());
        }
        self
    }

    /// The hue the entry's word reads in, for the widgets that show the entry. A heading or separator has none.
    pub fn hue_of(&self) -> Option<Hue> {
        match &self.row {
            Row::Item(item) => item.hue,
            Row::Heading(_) | Row::Separator { .. } => None,
        }
    }

    /// An entry reporting `value` when picked, shown as `label`: enabled and unchecked, without an icon.
    pub fn new(value: T, label: impl Into<Label>) -> Self {
        Entry {
            row: Row::Item(Box::new(Item {
                value,
                label: label.into(),
                closed: None,
                icon: None,
                enabled: true,
                reason: None,
                description: None,
                checked: false,
                stepped: true,
                menu_only: false,
                marked: false,
                hue: None,
                key: None,
                full_key: None,
                shortcut: None,
                spoken_shortcut: None,
            })),
        }
    }

    /// A rule between groups of entries. It is not a row: it takes no pick and no lead.
    pub fn separator() -> Self {
        Entry { row: Row::Separator { emphasized: false } }
    }

    /// A separator that a menu draws with the theme's non-text contrast minimum.
    pub fn emphasized_separator() -> Self {
        Entry { row: Row::Separator { emphasized: true } }
    }

    /// A caption over the entries after it, up to the next heading or separator, that names their group for assistive
    /// technology too. Like a separator it takes no pick and no lead, and steps and type-ahead pass over it.
    pub fn heading(label: impl Into<Label>) -> Self {
        Entry { row: Row::Heading(label.into()) }
    }

    /// An icon before the label. A separator has none.
    #[must_use]
    pub fn icon(mut self, icon: impl Into<IconSpec<'static>>) -> Self {
        if let Row::Item(item) = &mut self.row {
            item.icon = Some(icon.into());
        }
        self
    }

    /// A stable key for the entry: the component that shows it names the entry's node `<owner key>.<key>`. A heading
    /// or separator takes none.
    #[must_use]
    pub fn key(mut self, key: impl Into<std::sync::Arc<str>>) -> Self {
        if let Row::Item(item) = &mut self.row {
            item.key = Some(key.into());
        }
        self
    }

    /// A whole key for the entry: the component that shows it names the entry's node `key` as it is, with no owner
    /// key before it. A heading or separator takes none.
    #[must_use]
    pub fn full_key(mut self, key: impl Into<std::sync::Arc<str>>) -> Self {
        if let Row::Item(item) = &mut self.row {
            item.full_key = Some(key.into());
        }
        self
    }

    /// A swatch of `color` before the label, in the icon's place (a guide colour, a matte colour). A separator has none.
    #[must_use]
    pub fn swatch(self, color: Srgba) -> Self {
        self.icon(IconSpec::swatch(color))
    }

    /// The empty swatch of a colour the theme decides, in the icon's place, so the label lines up with the labels of
    /// entries that have swatches. A separator has none.
    #[must_use]
    pub fn empty_swatch(self) -> Self {
        self.icon(IconSpec::empty_swatch())
    }

    /// The text a closed control shows for the entry in place of its label (a tab leader's fill without its number).
    /// The list, type-ahead and the accessible value keep the label. A heading or separator has none.
    #[must_use]
    pub fn closed_label(mut self, text: impl Into<Label>) -> Self {
        if let Row::Item(item) = &mut self.row {
            item.closed = Some(text.into());
        }
        self
    }

    /// Whether the entry can be picked; a disabled entry shows dimmed and never takes the lead.
    #[must_use]
    pub fn enabled(mut self, on: bool) -> Self {
        if let Row::Item(item) = &mut self.row {
            item.enabled = on;
        }
        self
    }

    /// Disables the entry and says why: the row shows `reason` as its tooltip and its accessible description while the
    /// entry is disabled. A separator has none.
    #[must_use]
    pub fn disabled_reason(mut self, reason: impl Into<Label>) -> Self {
        if let Row::Item(item) = &mut self.row {
            item.enabled = false;
            item.reason = Some(reason.into());
        }
        self
    }

    /// Whether a step over the closed control (an arrow, Home, End, the wheel, an AccessKit step) stops on the entry.
    /// A row only the open list offers is not stepped: an action such as "Load…", or a choice that is costly to reach in
    /// passing (a file read from disk at each step).
    #[must_use]
    pub fn stepped(mut self, on: bool) -> Self {
        if let Row::Item(item) = &mut self.row {
            item.stepped = on;
        }
        self
    }

    /// Whether the entry shows only in a menu of the entries: a strip that lays its entries out side by side (a
    /// `Segmented` row) leaves it out and gives it no room, and a strip that folds lists it in its folded menu only (a
    /// type that is not offered yet, after the types a narrow shelf folds away). A heading or separator has none.
    #[must_use]
    pub fn menu_only(mut self, on: bool) -> Self {
        if let Row::Item(item) = &mut self.row {
            item.menu_only = on;
        }
        self
    }

    /// Marks the entry as modified (default off): a chooser that shows the mark puts a small dot in the entry's ink after
    /// its label and adds ", modified" to its accessible name. A heading or separator takes none.
    #[must_use]
    pub fn marked(mut self, on: bool) -> Self {
        if let Row::Item(item) = &mut self.row {
            item.marked = on;
        }
        self
    }

    /// Whether the entry shows as the current choice.
    #[must_use]
    pub fn checked(mut self, on: bool) -> Self {
        if let Row::Item(item) = &mut self.row {
            item.checked = on;
        }
        self
    }

    /// The text of the key that picks the entry, as the caller writes it ("Alt+3"): an open pick list (a select's, a
    /// combo box's) shows it at the end of the entry's row in the muted text colour and reads it after the label in the
    /// row's accessible name. It is text only: it binds no key, and the closed control, type-ahead and the list's search
    /// keep the label. A heading or separator takes none.
    #[must_use]
    pub fn shortcut(mut self, text: impl Into<Label>) -> Self {
        if let Row::Item(item) = &mut self.row {
            item.shortcut = Some(text.into());
        }
        self
    }

    /// The shortcut as a screen reader says it ("Option+3" where the list shows "⌥3"): it replaces the
    /// [`Entry::shortcut`] text in the row's accessible name, and the list keeps showing that text. Without it the name
    /// reads the shown text. A heading or separator takes none.
    #[must_use]
    pub fn spoken_shortcut(mut self, text: impl Into<Label>) -> Self {
        if let Row::Item(item) = &mut self.row {
            item.spoken_shortcut = Some(text.into());
        }
        self
    }

    /// The same entry reporting `f(value)`: its label, icon, states, reason and description carry over, and a heading
    /// or separator stays one.
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Entry<U> {
        let row = match self.row {
            Row::Item(item) => {
                let Item {
                    value,
                    label,
                    closed,
                    icon,
                    enabled,
                    reason,
                    description,
                    checked,
                    stepped,
                    menu_only,
                    marked,
                    hue,
                    key,
                    full_key,
                    shortcut,
                    spoken_shortcut,
                } = *item;
                Row::Item(Box::new(Item {
                    value: f(value),
                    label,
                    closed,
                    icon,
                    enabled,
                    reason,
                    description,
                    checked,
                    stepped,
                    menu_only,
                    marked,
                    hue,
                    key,
                    full_key,
                    shortcut,
                    spoken_shortcut,
                }))
            }
            Row::Heading(label) => Row::Heading(label),
            Row::Separator { emphasized } => Row::Separator { emphasized },
        };
        Entry { row }
    }

    /// The same entry shown as `label`; everything else carries over. A heading takes it as its caption; a separator
    /// has none.
    #[must_use]
    pub fn relabel(mut self, label: impl Into<Label>) -> Self {
        match &mut self.row {
            Row::Item(item) => item.label = label.into(),
            Row::Heading(caption) => *caption = label.into(),
            Row::Separator { .. } => {}
        }
        self
    }

    /// The value a pick reports; `None` for a heading or a separator.
    pub fn value(&self) -> Option<&T> {
        match &self.row {
            Row::Item(item) => Some(&item.value),
            Row::Heading(_) | Row::Separator { .. } => None,
        }
    }

    /// The label: a heading's caption; empty for a separator.
    pub fn label(&self) -> &Label {
        match &self.row {
            Row::Item(item) => &item.label,
            Row::Heading(label) => label,
            Row::Separator { .. } => &NO_LABEL,
        }
    }

    /// The text a closed control shows for the entry: its closed label, else its label.
    pub fn face_label(&self) -> &Label {
        match &self.row {
            Row::Item(item) => item.closed.as_ref().unwrap_or(&item.label),
            _ => self.label(),
        }
    }

    /// The icon before the label.
    pub fn icon_spec(&self) -> Option<&IconSpec<'static>> {
        match &self.row {
            Row::Item(item) => item.icon.as_ref(),
            Row::Heading(_) | Row::Separator { .. } => None,
        }
    }

    /// The key set with `key`; `None` for an unkeyed entry, a heading or a separator.
    pub fn key_text(&self) -> Option<&str> {
        match &self.row {
            Row::Item(item) => item.key.as_deref(),
            Row::Heading(_) | Row::Separator { .. } => None,
        }
    }

    /// The whole key set with `full_key`; `None` for an entry without one, a heading or a separator.
    pub fn full_key_text(&self) -> Option<&str> {
        match &self.row {
            Row::Item(item) => item.full_key.as_deref(),
            Row::Heading(_) | Row::Separator { .. } => None,
        }
    }

    /// The shortcut text set with [`Entry::shortcut`]; `None` for an entry without one, a heading or a separator.
    pub fn shortcut_text(&self) -> Option<&Label> {
        match &self.row {
            Row::Item(item) => item.shortcut.as_ref(),
            Row::Heading(_) | Row::Separator { .. } => None,
        }
    }

    /// The shortcut as a screen reader says it: the text set with [`Entry::spoken_shortcut`], else the
    /// [`Entry::shortcut`] text; `None` for an entry without a shortcut, a heading or a separator.
    pub fn spoken_shortcut_text(&self) -> Option<&Label> {
        match &self.row {
            Row::Item(item) => item.shortcut.as_ref().map(|shown| item.spoken_shortcut.as_ref().unwrap_or(shown)),
            Row::Heading(_) | Row::Separator { .. } => None,
        }
    }

    /// Whether the entry can be picked; false for a separator.
    pub fn is_enabled(&self) -> bool {
        matches!(&self.row, Row::Item(item) if item.enabled)
    }

    /// Whether a step over the closed control stops on the entry: an enabled, stepped item.
    pub fn is_stepped(&self) -> bool {
        matches!(&self.row, Row::Item(item) if item.enabled && item.stepped)
    }

    /// An enabled entry's hover text and accessible description, beside the reason a disabled entry shows.
    #[must_use]
    pub fn description(mut self, text: impl Into<Label>) -> Self {
        if let Row::Item(item) = &mut self.row {
            item.description = Some(text.into());
        }
        self
    }

    /// The entry's description, when it has one, whether the entry is enabled or not: a disabled entry shows
    /// [`Entry::why_disabled`] first. A heading or separator has none.
    pub fn description_text(&self) -> Option<&Label> {
        match &self.row {
            Row::Item(item) => item.description.as_ref(),
            Row::Heading(_) | Row::Separator { .. } => None,
        }
    }

    /// Why the entry is disabled, while it is.
    pub fn why_disabled(&self) -> Option<&Label> {
        match &self.row {
            Row::Item(item) if !item.enabled => item.reason.as_ref(),
            _ => None,
        }
    }

    /// Whether the entry shows only in a menu of the entries ([`Entry::menu_only`]).
    pub fn is_menu_only(&self) -> bool {
        matches!(&self.row, Row::Item(item) if item.menu_only)
    }

    /// Whether the entry is marked as modified ([`Entry::marked`]).
    pub fn is_marked(&self) -> bool {
        matches!(&self.row, Row::Item(item) if item.marked)
    }

    /// Whether the entry shows as the current choice.
    pub fn is_checked(&self) -> bool {
        matches!(&self.row, Row::Item(item) if item.checked)
    }

    /// Whether the entry is a separator.
    pub fn is_separator(&self) -> bool {
        matches!(self.row, Row::Separator { .. })
    }

    /// Whether this separator requests stronger contrast when shown in a menu.
    pub fn is_emphasized_separator(&self) -> bool {
        matches!(self.row, Row::Separator { emphasized: true })
    }

    /// Whether the entry is a heading.
    pub fn is_heading(&self) -> bool {
        matches!(self.row, Row::Heading(_))
    }

    /// Whether the entry is an item, which reports a value: neither a heading nor a separator.
    pub fn is_item(&self) -> bool {
        matches!(self.row, Row::Item(_))
    }
}

/// The positions of the entries a step over a closed control stops on ([`Entry::is_stepped`]), in order.
pub fn step_stops<T>(entries: &[Entry<T>]) -> Vec<usize> {
    (0..entries.len()).filter(|&at| entries[at].is_stepped()).collect()
}

/// The stop one step from the entry at `from` (a position in the entries), toward the end when `forward`. A step holds
/// at the first and last stop. A value that is none of the stops (mixed, or an entry that is not stepped) has no
/// place: a step forward lands on the first stop and a step back on the last. Every control that steps over entries
/// steps with this, and reports such a value without a number, so both steps are offered.
pub fn step_stop(stops: &[usize], from: Option<usize>, forward: bool) -> Option<usize> {
    let last = stops.len().checked_sub(1)?;
    let to = match (from.and_then(|from| stops.iter().position(|&stop| stop == from)), forward) {
        (Some(at), true) => (at + 1).min(last),
        (Some(at), false) => at.saturating_sub(1),
        (None, true) => 0,
        (None, false) => last,
    };
    Some(stops[to])
}
