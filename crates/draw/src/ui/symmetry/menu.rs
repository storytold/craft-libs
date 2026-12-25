//! `SymmetryMenu`: the brush options bar's painting symmetry button and its menu.

use super::model::SymmetryMode;
use craft_behavior::IconId;
use craft_ui::buttons::IconButton;
use craft_ui::contract::{Entry, Outcome, PopupKind, Props as _, Show as _, Trigger};
use craft_ui::menu::Menu;
use craft_ui::runtime::env::{Env, Label};
use egui::{Response, Ui};

craft_ui::words! {
    /// The words of painting symmetry: the menu, the transform's bar and its accessible names.
    pub struct SymmetryWords {
        button: "symmetry.button" = "Set painting symmetry options";
        off: "symmetry.off" = "Symmetry Off";
        last_used: "symmetry.lastUsed" = "Last Used Symmetry";
        vertical: "symmetry.vertical" = "Vertical";
        horizontal: "symmetry.horizontal" = "Horizontal";
        dual: "symmetry.dual" = "Dual Axis";
        diagonal: "symmetry.diagonal" = "Diagonal";
        radial: "symmetry.radial" = "Radial...";
        mandala: "symmetry.mandala" = "Mandala...";
        radial_name: "symmetry.radialName" = "Radial";
        mandala_name: "symmetry.mandalaName" = "Mandala";
        work_path: "symmetry.workPath" = "Work Path";
        selected_path: "symmetry.selectedPath" = "Selected Path";
        transform: "symmetry.transform" = "Transform Symmetry";
        hide: "symmetry.hide" = "Hide Symmetry";
        show: "symmetry.show" = "Show Symmetry";
        commit: "symmetry.commit" = "Commit transform";
        cancel: "symmetry.cancel" = "Cancel transform";
        group: "symmetry.group" = "Symmetry";
        center: "symmetry.center" = "Center";
        rotation_handle: "symmetry.rotationHandle" = "Rotation handle";
    }
}

/// The symmetry in force, as the menu marks it.
#[derive(Clone, Debug, PartialEq, craft_ui::contract::MemoProps)]
#[non_exhaustive]
pub enum SymmetryChoice {
    /// No symmetry.
    Off,
    /// A straight symmetry of this mode.
    Mode(SymmetryMode),
    /// Symmetry from the path keyed as [`SymmetryPathRow::key`].
    Path(String),
}

/// A path the symmetry can come from (the saved paths, the Work Path, the layer's path), in the app's order.
#[derive(Clone, Debug, PartialEq, Eq, craft_ui::contract::MemoProps)]
#[non_exhaustive]
pub struct SymmetryPathRow {
    /// The app's key ("work", "layer", or the saved path's name).
    pub key: String,
    /// The row's text: the path's name, or [`SymmetryWords`]' Work Path.
    pub label: String,
}

impl SymmetryPathRow {
    /// A path keyed `key` and shown as `label`.
    pub fn new(key: impl Into<String>, label: impl Into<String>) -> Self {
        Self { key: key.into(), label: label.into() }
    }
}

/// What the user picked in the menu.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SymmetryCommand {
    /// Symmetry Off.
    Off,
    /// A mode at the document's centre (the app's command sets it). For Radial and Mandala, whose rows end in "...",
    /// the app first asks for the segment count.
    Mode(SymmetryMode),
    /// Symmetry from the path keyed so.
    FromPath(String),
    /// Use the path currently targeted by the app, rather than a path chosen from individual rows.
    SelectedPath,
    /// Transform Symmetry: the app opens a [`SymmetryTransform`](super::SymmetryTransform).
    Transform,
    /// Last Used Symmetry: the app turns the symmetry Symmetry Off last turned off back on.
    LastUsed,
    /// Hide Symmetry or Show Symmetry: the app hides or shows the guides; the symmetry stays on.
    ToggleHidden,
}

/// What [`SymmetryMenu`] reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct SymmetryMenuOutput {
    /// The button's response.
    pub response: Response,
    /// The row picked this pass.
    pub command: Option<SymmetryCommand>,
}

impl Outcome for SymmetryMenuOutput {
    type Value = craft_ui::contract::NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The painting symmetry button: an icon button named "Set painting symmetry options", pressed while a symmetry is
/// on, with the current mode's or path's name as its description. A press opens a [`Menu`]: Symmetry Off (checked
/// while off, disabled then), a separator, Vertical, Horizontal, Dual Axis and Diagonal with their glyphs, Radial... and
/// Mandala... (no glyph; their ellipsis says a dialog follows), a separator
/// and one row per path (checked when it is the source) when there are paths, a separator, then Transform Symmetry
/// (enabled only with [`can_transform`](Self::can_transform)). Every row but Transform Symmetry is disabled without
/// [`can_set`](Self::can_set) (no document, or a job running on it).
/// [`selection_marks(false)`](Self::selection_marks) opts out of value marks. Calling
/// [`selected_path`](Self::selected_path) replaces the per-path rows with one app-targeted command.
/// [`last_used`](Self::last_used) adds Last Used Symmetry after Symmetry Off, and [`hidden`](Self::hidden) adds Hide
/// Symmetry (Show Symmetry while hidden) after Transform Symmetry.
#[must_use = "show the button with `show`"]
#[derive(craft_ui::contract::Pattern)]
pub struct SymmetryMenu<'a> {
    label: Label,
    current: &'a SymmetryChoice,
    paths: &'a [SymmetryPathRow],
    can_transform: bool,
    can_set: bool,
    selection_marks: bool,
    selected_path: Option<bool>,
    last_used: Option<bool>,
    hidden: Option<bool>,
}

impl<'a> SymmetryMenu<'a> {
    /// The button named `label` for the symmetry `current`.
    pub fn new(label: impl Into<Label>, current: &'a SymmetryChoice) -> Self {
        Self {
            label: label.into(),
            current,
            paths: &[],
            can_transform: false,
            can_set: true,
            selection_marks: true,
            selected_path: None,
            last_used: None,
            hidden: None,
        }
    }

    /// Whether Off, the mode rows and the path rows are enabled: false with no document or while an
    /// engine job runs. The app decides.
    pub fn can_set(mut self, can: bool) -> Self {
        self.can_set = can;
        self
    }

    /// The paths a symmetry can come from. The button names the path the current symmetry comes from by its row here,
    /// so pass them even with [`selected_path`](Self::selected_path); without a matching row it shows the path's key.
    pub fn paths(mut self, rows: &'a [SymmetryPathRow]) -> Self {
        self.paths = rows;
        self
    }

    /// Whether entries carry radio/check marks. True retains the existing value-menu behavior.
    pub fn selection_marks(mut self, show: bool) -> Self {
        self.selection_marks = show;
        self
    }

    /// Replace individual path rows with one Selected Path command. `available` means a path is targeted;
    /// the row also requires an active symmetry and `can_set`. Omit this option to retain individual rows.
    /// [`paths`](Self::paths) is still needed for the button's description of a path symmetry.
    pub fn selected_path(mut self, available: bool) -> Self {
        self.selected_path = Some(available);
        self
    }

    /// Add Last Used Symmetry after Symmetry Off, enabled when `available` (the app has a symmetry to bring back)
    /// and with [`can_set`](Self::can_set). Omit this option to leave the row out.
    pub fn last_used(mut self, available: bool) -> Self {
        self.last_used = Some(available);
        self
    }

    /// Add Hide Symmetry as the last row, named Show Symmetry while `hidden`. It requires an active symmetry and
    /// [`can_set`](Self::can_set). Omit this option to leave the row out.
    pub fn hidden(mut self, hidden: bool) -> Self {
        self.hidden = Some(hidden);
        self
    }

    /// Whether Transform Symmetry is enabled: a straight symmetry is on and a painting tool is picked with nothing
    /// else being edited. The app decides.
    pub fn can_transform(mut self, can: bool) -> Self {
        self.can_transform = can;
        self
    }

    /// The button, and the menu while it is open.
    pub fn show(self, ui: &mut Ui) -> SymmetryMenuOutput {
        let words = Env::of(ui).words::<SymmetryWords>();
        let current = self.current;
        let is_off = matches!(current, SymmetryChoice::Off);

        let mut entries: Vec<Entry<SymmetryCommand>> =
            vec![Entry::new(SymmetryCommand::Off, words.off.clone()).checked(self.selection_marks && is_off).enabled(!is_off && self.can_set)];
        if let Some(available) = self.last_used {
            entries.push(Entry::new(SymmetryCommand::LastUsed, words.last_used.clone()).enabled(available && self.can_set));
        }
        entries.push(Entry::separator());
        for mode in SymmetryMode::ALL {
            let (label, icon) = match mode {
                SymmetryMode::Vertical => (&words.vertical, Some("symmetry_vertical")),
                SymmetryMode::Horizontal => (&words.horizontal, Some("symmetry_horizontal")),
                SymmetryMode::Dual => (&words.dual, Some("symmetry_dual")),
                SymmetryMode::Diagonal => (&words.diagonal, Some("symmetry_diagonal")),
                SymmetryMode::Radial => (&words.radial, None),
                SymmetryMode::Mandala => (&words.mandala, None),
            };
            let chosen = *current == SymmetryChoice::Mode(mode);
            let mut entry = Entry::new(SymmetryCommand::Mode(mode), label.clone()).checked(self.selection_marks && chosen).enabled(self.can_set);
            if let Some(icon) = icon {
                entry = entry.icon(IconId::new(icon));
            }
            entries.push(entry);
        }
        if self.selected_path.is_none() && !self.paths.is_empty() {
            entries.push(Entry::separator());
        }
        for row in self.paths.iter().filter(|_| self.selected_path.is_none()) {
            let chosen = matches!(current, SymmetryChoice::Path(key) if *key == row.key);
            entries.push(
                Entry::new(SymmetryCommand::FromPath(row.key.clone()), Label::from(row.label.clone()))
                    .checked(self.selection_marks && chosen)
                    .enabled(self.can_set),
            );
        }
        entries.push(Entry::separator());
        if let Some(available) = self.selected_path {
            entries.push(Entry::new(SymmetryCommand::SelectedPath, words.selected_path.clone()).enabled(available && !is_off && self.can_set));
        }
        entries.push(Entry::new(SymmetryCommand::Transform, words.transform.clone()).enabled(self.can_transform));
        if let Some(hidden) = self.hidden {
            let label = if hidden { words.show.clone() } else { words.hide.clone() };
            entries.push(Entry::new(SymmetryCommand::ToggleHidden, label).enabled(!is_off && self.can_set));
        }

        let value = match current {
            SymmetryChoice::Off => None,
            SymmetryChoice::Mode(mode) => Some(match mode {
                SymmetryMode::Vertical => words.vertical.as_str().to_owned(),
                SymmetryMode::Horizontal => words.horizontal.as_str().to_owned(),
                SymmetryMode::Dual => words.dual.as_str().to_owned(),
                SymmetryMode::Diagonal => words.diagonal.as_str().to_owned(),
                SymmetryMode::Radial => words.radial_name.as_str().to_owned(),
                SymmetryMode::Mandala => words.mandala_name.as_str().to_owned(),
            }),
            SymmetryChoice::Path(key) => Some(self.paths.iter().find(|row| row.key == *key).map_or_else(|| key.clone(), |row| row.label.clone())),
        };
        let mut button = IconButton::new(IconId::new("painting_symmetry")).label(words.button.clone()).selected(!is_off).popup(PopupKind::Menu);
        if let Some(value) = value {
            button = button.description(value);
        }
        let button = button.id_salt("button").show(ui).response;
        let menu = Menu::new(self.label);
        let menu = if self.selection_marks { menu.values() } else { menu };
        let picked = menu.opened_by(&button, Trigger::Press).pick(ui, &entries);
        SymmetryMenuOutput { response: button, command: picked.picked }
    }
}
