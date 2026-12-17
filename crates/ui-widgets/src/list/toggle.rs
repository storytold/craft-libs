//! `ToggleCell`: what a row draws in the cell of a toggle column.
//!
//! The column itself is the collection's (`ColumnKind::Toggle`): it flips a cell on a press, sweeps one value over
//! the cells a drag crosses and reports `CollectionEvent::Toggle`. The row only shows the state, so a cell carries
//! the state the source reports for it (`ItemSource::toggled`) and how to draw it.

use super::words::ListWords;
use crate::runtime::env::Label;
use crate::style::DataColor;
use craft_behavior::{ColumnKey, IconId};
use craft_theme::variant::Tone;

/// The state a toggle cell shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ToggleState {
    /// Off.
    #[default]
    Off,
    /// On.
    On,
    /// Some of what the row stands for is on and some off. A press makes it on.
    Mixed,
}

impl ToggleState {
    /// `On` for `true`, `Off` for `false`.
    pub const fn of(on: bool) -> Self {
        if on { ToggleState::On } else { ToggleState::Off }
    }
}

/// How a toggle cell draws its state.
#[derive(Clone, Debug, PartialEq, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum ToggleFace {
    /// An icon while on; the off icon shows under the pointer, or always with `always_visible`.
    #[non_exhaustive]
    Icons {
        /// Drawn while on (and while mixed).
        on: IconId,
        /// Drawn while off.
        off: IconId,
    },
    /// A check box: the box while off, the check while on, the dash while mixed.
    Check,
}

impl ToggleFace {
    /// The icon pair: `on` while on (and mixed), `off` while off.
    pub const fn icons(on: IconId, off: IconId) -> Self {
        ToggleFace::Icons { on, off }
    }
}

/// Where a cell's accessible name comes from.
#[derive(Clone, Debug)]
enum CellName {
    /// The name the cell's caller gave.
    Given(Label),
    /// The list words' visibility name.
    Visibility,
    /// The list words' lock name.
    Lock,
}

/// One toggle cell of a row, in the column `column`.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct ToggleCell {
    /// The column the cell belongs to.
    pub column: ColumnKey,
    /// How the cell draws.
    pub face: ToggleFace,
    /// The state it shows.
    pub state: ToggleState,
    name: CellName,
    row_icon_size: bool,
    /// The tooltip, the same in every row.
    pub tooltip: Option<Label>,
    /// A fill under the icon (a layer's label colour).
    pub fill: Option<DataColor>,
    /// The tone the on icon reads in: `Neutral` (the default) draws it in the row's glyph ink; a status tone marks an
    /// on cell in that tone's ink (a favourite's star in `Warn`). No effect on a check face or a filled cell.
    pub on_tone: Tone,
    /// The off icon shows in every row, not only under the pointer. No effect on a check face.
    pub always_visible: bool,
    /// The off icon never shows, also under the pointer. Wins over `always_visible`. No effect on a check face.
    pub empty_off: bool,
    pub(super) outlined_off: bool,
    /// An off cell draws an empty square box, also under the pointer, so it still reads as a control (a hidden
    /// layer's eye box). Implies `empty_off`. No effect on a check face.
    pub off_box: bool,
    /// A screen reader announces a check box instead of a toggle button: for a setting the row carries rather than
    /// an action on the row.
    pub check_box: bool,
    /// A press on the row's own area shows on the cell: the row's click acts on what the cell shows.
    pub row_press: bool,
    /// The cell's whole key, which [`key`](Self::key) sets.
    pub(super) key: Option<std::sync::Arc<str>>,
}

impl ToggleCell {
    /// A cell of `column` showing `state` with `face`, named `name`: a whole pattern with `{row}` for the row's label
    /// ("Keep {row}").
    pub fn new(column: ColumnKey, face: ToggleFace, state: ToggleState, name: impl Into<Label>) -> Self {
        ToggleCell {
            column,
            face,
            state,
            name: CellName::Given(name.into()),
            row_icon_size: false,
            tooltip: None,
            fill: None,
            on_tone: Tone::Neutral,
            always_visible: false,
            empty_off: false,
            outlined_off: false,
            off_box: false,
            check_box: false,
            row_press: false,
            key: None,
        }
    }

    /// Keys the cell's node with `key` as it is, in place of the `<row key>.<column part>` its row gives it.
    #[must_use]
    pub fn key(mut self, key: impl Into<std::sync::Arc<str>>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// An eye cell, named "Visibility {row}" unless [`name`](Self::name) says otherwise.
    pub fn eye(column: ColumnKey, on: bool) -> Self {
        let mut cell = Self::new(column, ToggleFace::Icons { on: IconId::new("eye"), off: IconId::new("eye_off") }, ToggleState::of(on), "");
        cell.name = CellName::Visibility;
        cell
    }

    /// A lock cell, named "Lock {row}" unless [`name`](Self::name) says otherwise.
    pub fn lock(column: ColumnKey, on: bool) -> Self {
        let mut cell = Self::new(column, ToggleFace::Icons { on: IconId::new("lock"), off: IconId::new("lock_open") }, ToggleState::of(on), "");
        cell.name = CellName::Lock;
        cell
    }

    /// A check box cell, announced as a check box.
    pub fn check(column: ColumnKey, state: ToggleState, name: impl Into<Label>) -> Self {
        let mut cell = Self::new(column, ToggleFace::Check, state, name);
        cell.check_box = true;
        cell
    }

    /// The cell's name for a screen reader in place of its default: a whole pattern with `{row}` for the row's label.
    #[must_use]
    pub fn name(mut self, name: impl Into<Label>) -> Self {
        self.name = CellName::Given(name.into());
        self
    }

    /// The name pattern the cell announces: the one given, else the list words' for its kind.
    pub(super) fn name_pattern<'a>(&'a self, words: &'a ListWords) -> &'a Label {
        match &self.name {
            CellName::Given(name) => name,
            CellName::Visibility => &words.toggle_visibility,
            CellName::Lock => &words.toggle_lock,
        }
    }

    /// The tooltip of the cell.
    #[must_use]
    pub fn tooltip(mut self, tooltip: impl Into<Label>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    /// Fills the cell under its icon.
    #[must_use]
    pub fn fill(mut self, color: DataColor) -> Self {
        self.fill = Some(color);
        self
    }

    /// Draws the on icon in `tone`'s ink: a status tone marks an on cell (a favourite's star in `Warn`).
    #[must_use]
    pub fn on_tone(mut self, tone: Tone) -> Self {
        self.on_tone = tone;
        self
    }

    /// The off icon shows in every row.
    #[must_use]
    pub fn always_visible(mut self) -> Self {
        self.always_visible = true;
        self
    }

    /// The off icon never shows, also under the pointer: an off cell stays an empty box.
    #[must_use]
    pub fn empty_off(mut self) -> Self {
        self.empty_off = true;
        self.outlined_off = false;
        self
    }

    /// An off icon cell shows an empty square outline, including under the pointer.
    #[must_use]
    pub fn outlined_off(mut self) -> Self {
        self.empty_off = true;
        self.outlined_off = true;
        self
    }

    /// An off cell draws an empty square box and never its off icon, also under the pointer.
    #[must_use]
    pub fn off_box(mut self) -> Self {
        self.empty_off = true;
        self.off_box = true;
        self
    }

    /// Draws the icon at the regular row size, including in a compact sub-row.
    #[must_use]
    pub fn row_icon_size(mut self) -> Self {
        self.row_icon_size = true;
        self
    }

    /// A press on the row's own area shows on the cell, for a row whose click turns on what the cell shows.
    #[must_use]
    pub fn row_press(mut self) -> Self {
        self.row_press = true;
        self
    }

    /// Whether an off cell draws its off icon, under the pointer when `hovered`.
    pub(super) fn shows_off(&self, hovered: bool) -> bool {
        // `off_box` implies `empty_off` also when a caller sets the field itself, not through the builder.
        !self.empty_off && !self.off_box && (self.always_visible || hovered)
    }

    pub(super) fn icon_side(&self, regular: f32, mark: f32) -> f32 {
        if self.row_icon_size { regular } else { mark }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sub_row_toggle_can_match_the_regular_row_icon() {
        let eye = ToggleCell::eye(ColumnKey::new("eye"), true);
        let regular = 16.0;
        let compact = 12.0;

        assert_eq!(eye.icon_side(regular, compact), compact);
        let regular_eye = eye.icon_side(regular, regular);
        assert_eq!(eye.row_icon_size().icon_side(regular, compact), regular_eye);
    }
}
