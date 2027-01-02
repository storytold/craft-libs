//! Shortcuts and checked states from the app's craft-keymap [`Keymap`], and the per-frame
//! enabled and checked update.

use craft_keymap::{CommandKind, CommandRef, Keymap};
use craft_ui::contract::Tracked;

use crate::model::{Builtin, Item, ItemKind, MenuBar};

/// Give each item the shortcut its command has in `keymap`, the user's overrides included, and
/// make the items of toggle commands (kind [`CommandKind::Toggle`]) check items.
///
/// The shortcut is [`Keymap::shown_chord`]: the first single-press binding that runs the command,
/// one in its home scope first, so a chord another command wins is not shown. A command with no
/// such binding loses its shortcut, and an item whose command the keymap doesn't know keeps its
/// own. A toggle's check item keeps its checked state; radio items stay radio items. Call it on
/// the app's bar, before the layout. The bar is written, and its revision moves, only when an item changes.
pub fn apply_keymap(bar: &mut Tracked<MenuBar>, keymap: &Keymap) {
    let wanted = |it: &Item| {
        let bindable = keymap.bindable(&it.command)?;
        let kind = if bindable.kind == CommandKind::Toggle && it.kind == ItemKind::Plain { ItemKind::Check(false) } else { it.kind };
        Some((keymap.shown_chord(&it.command), kind))
    };
    if !bar.items().into_iter().any(|it| wanted(it).is_some_and(|(shortcut, kind)| shortcut != it.shortcut || kind != it.kind)) {
        return;
    }
    bar.edit(|bar| {
        bar.for_each_item_mut(|it| {
            if let Some((shortcut, kind)) = wanted(it) {
                it.shortcut = shortcut;
                it.kind = kind;
            }
        });
    });
}

/// An item's state for the frame.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ItemState {
    /// Whether the item can be chosen.
    pub enabled: bool,
    /// Checked or selected; `None` leaves the item's [`ItemKind`] as it is.
    pub checked: Option<bool>,
    /// The text shown instead of the item's label while the state holds ("Remove photocraft Values"); `None` shows the
    /// label the model gives.
    pub title: Option<String>,
}

impl ItemState {
    /// Set whether the item can be chosen.
    pub fn enabled(mut self, enabled: bool) -> ItemState {
        self.enabled = enabled;
        self
    }

    /// Set the title shown instead of the label.
    pub fn title(mut self, title: Option<String>) -> ItemState {
        self.title = title;
        self
    }

    /// Set the checked state.
    pub fn checked(mut self, checked: Option<bool>) -> ItemState {
        self.checked = checked;
        self
    }
}

impl ItemState {
    /// The kind an item of `kind` shows with this state: `checked: Some(..)` makes a plain item a check item and
    /// selects or clears a radio item; `None` leaves the kind as it is.
    pub(crate) fn kind_of(&self, kind: ItemKind) -> ItemKind {
        match (self.checked, kind) {
            (None, kind) => kind,
            (Some(on), ItemKind::Radio(_)) => ItemKind::Radio(on),
            // A frame's bool state cannot say mixed: the item keeps the dash the app gave it.
            (Some(_), ItemKind::Mixed) => ItemKind::Mixed,
            (Some(on), ItemKind::Plain | ItemKind::Check(_)) => ItemKind::Check(on),
        }
    }
}

impl Default for ItemState {
    /// Enabled, the kind left as it is.
    fn default() -> ItemState {
        ItemState { enabled: true, checked: None, title: None }
    }
}

/// Set every item's enabled and checked state and title from `state`, called once per item of the app's
/// commands. `checked: Some(..)` makes a plain item a check item and sets a radio item's
/// selection. A title replaces the label while it is given, and the model's label comes back when it goes. The
/// built-in items and the open documents are left alone. The bar is written, and its revision moves, only when an
/// item changes.
///
/// The in-window menus can ask the state of only the rows they draw instead ([`crate::MenuBarUi::state`],
/// [`crate::context::rows_with_state`]).
pub fn apply_state(bar: &mut Tracked<MenuBar>, mut state: impl FnMut(&CommandRef) -> ItemState) {
    let skipped = |it: &Item| Builtin::of(&it.command).is_some() || bar.is_document(&it.command);
    // One entry per item, depth first, as `for_each_item_mut` walks them: enabled, kind and the label to show.
    let wanted: Vec<Option<(bool, ItemKind, String)>> = bar
        .items()
        .into_iter()
        .map(|it| {
            if skipped(it) {
                return None;
            }
            let s = state(&it.command);
            let kind = s.kind_of(it.kind);
            let label = s.title.or_else(|| it.base_label.clone()).unwrap_or_else(|| it.label.clone());
            Some((s.enabled, kind, label))
        })
        .collect();
    let differs = bar
        .items()
        .into_iter()
        .zip(&wanted)
        .any(|(it, want)| want.as_ref().is_some_and(|(enabled, kind, label)| *enabled != it.enabled || *kind != it.kind || *label != it.label));
    if !differs {
        return;
    }
    bar.edit(|bar| {
        let mut wanted = wanted.into_iter();
        bar.for_each_item_mut(|it| {
            if let Some((enabled, kind, label)) = wanted.next().flatten() {
                it.enabled = enabled;
                it.kind = kind;
                if label != it.label {
                    // The model's label is kept while a title shows, and cleared when it is back.
                    let base = it.base_label.take().unwrap_or_else(|| std::mem::take(&mut it.label));
                    it.base_label = (label != base).then_some(base);
                    it.label = label;
                }
            }
        });
    });
}
