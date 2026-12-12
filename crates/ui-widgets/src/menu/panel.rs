//! `PanelMenu`: the rows of a dock panel's menu (the button at the end of a group's tab strip and a tab's context
//! menu): the host's rows, then the dock's rows.

use super::MenuItem;
use super::level::MenuLevel;
use super::popup::{Menu, entry_rows};
use crate::contract::{Entry, Props as _, Show as _};
use crate::display::Divider;
use crate::runtime::access::part_key;
use crate::runtime::commands::CommandRef;
use crate::runtime::env::{Env, Label};
use egui::Ui;
use std::sync::Arc;

/// A dock row of a panel or column menu that a command cannot name: it goes back to the dock as the pick. The panel
/// commands themselves are `PanelRow::Command` rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GroupItem {
    /// A target of the Move Panel To submenu, by its index in the dock's move targets.
    MoveTo(usize),
    /// Collapse to Icons, or Expand Panels on an iconic column.
    CollapseToIcons,
    /// Auto-Collapse Iconic Panels.
    AutoCollapse,
    /// Close, in a menu outside the group's command scope (a collapsed column's icon menu).
    ClosePanel,
    /// Close Tab Group, in a menu outside the group's command scope (a collapsed column's icon menu).
    CloseGroup,
    /// Maximize Frame, or Restore Frame while the group's panel is the maximized one.
    Maximize,
}

/// One row of a panel menu.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum PanelRow {
    /// A command row: its label, chord, check and enabled state come from the command, and it runs by itself.
    Command(CommandRef),
    /// A command row under its own label, where the panel names the command more fully than its title does elsewhere
    /// (File > New > "Bin", a bin panel's "New Bin"): chord, check and enabled state still come from the command.
    Labelled(Label, CommandRef),
    /// A dock row a command cannot name, reported through `PanelMenuOutput::picked`. The entry can be disabled or
    /// checked.
    Item(Entry<GroupItem>),
    /// A row that opens a submenu.
    Submenu(Label, Vec<PanelRow>),
    /// An unavailable submenu. The row keeps its submenu arrow and is exposed as disabled.
    DisabledSubmenu(Label),
    /// A command row that runs its alternate's command while the alternate's modifiers are held, as the bar's rows do.
    Alternated(CommandRef, super::Alternate),
    /// A command row that shows the caller's shortcut text in place of its command's chord: a row that runs one
    /// command and shows the key of another that does the same, such as a dialog row showing the key of the command
    /// it stands for.
    Shortcut(CommandRef, Label),
    /// A separator.
    Separator,
    /// A row keyed `<menu key>.<part>` under the key of the menu that shows it ([`PanelRow::keyed`]).
    Keyed(Arc<str>, Box<PanelRow>),
}

impl PanelRow {
    /// `row`, its node keyed `<menu key>.<part>` under the key of the menu that shows it (the dock's group menu takes
    /// the group's menu key); with no menu key the row takes none, as an unkeyed row does. A separator takes no key.
    pub fn keyed(part: impl Into<Arc<str>>, row: PanelRow) -> PanelRow {
        PanelRow::Keyed(part.into(), Box::new(row))
    }
}

/// What a [`PanelMenu`] reports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct PanelMenuOutput {
    /// The dock row that ran in this pass.
    pub picked: Option<GroupItem>,
}

/// The rows of one panel's menu: the host's rows, a separator, then the dock's rows. Menu-body content: show it in
/// the body of a `Menu`.
#[derive(crate::contract::Pattern)]
pub struct PanelMenu {
    host: Vec<PanelRow>,
    group: Vec<PanelRow>,
}

impl PanelMenu {
    /// A menu of the host's `host` rows followed by the dock's `group` rows.
    pub fn new(host: Vec<PanelRow>, group: Vec<PanelRow>) -> Self {
        PanelMenu { host, group }
    }

    /// Shows the rows in the menu body `ui` and reports the dock row that ran.
    pub fn show(self, ui: &mut Ui) -> PanelMenuOutput {
        let mut picked = None;
        Self::rows(ui, &self.host, &mut picked);
        if !self.host.is_empty() && !self.group.is_empty() {
            Divider::horizontal().show(ui);
        }
        Self::rows(ui, &self.group, &mut picked);
        PanelMenuOutput { picked }
    }

    fn rows(ui: &mut Ui, rows: &[PanelRow], picked: &mut Option<GroupItem>) {
        for row in rows {
            Self::row(ui, row, None, picked);
        }
    }

    /// One row, its node keyed `key` when given.
    fn row(ui: &mut Ui, row: &PanelRow, key: Option<Arc<str>>, picked: &mut Option<GroupItem>) {
        match row {
            PanelRow::Command(command) => {
                let mut item = MenuItem::command(command.clone());
                if let Some(key) = key {
                    item = item.automation_key(key);
                }
                item.show(ui);
            }
            PanelRow::Labelled(label, command) => {
                let mut item = MenuItem::command(command.clone()).label(label.clone());
                if let Some(key) = key {
                    item = item.automation_key(key);
                }
                item.show(ui);
            }
            PanelRow::Item(entry) => {
                let entry = match key {
                    Some(key) => entry.clone().full_key(key),
                    None => entry.clone(),
                };
                if entry_rows(ui, std::slice::from_ref(&entry)).is_some() {
                    *picked = entry.value().copied();
                }
            }
            PanelRow::Submenu(label, rows) => match key {
                Some(key) => {
                    Menu::submenu_row_keyed(ui, label.clone(), key, true, None, |ui, _| Self::rows(ui, rows, picked));
                }
                None => {
                    Menu::submenu_row(ui, label.clone(), |ui, _| Self::rows(ui, rows, picked));
                }
            },
            PanelRow::DisabledSubmenu(label) => {
                let mut item = MenuItem::submenu(label.clone()).enabled(false);
                if let Some(key) = key {
                    item = item.automation_key(key);
                }
                let head = item.show(ui);
                if head.submenu_open && crate::runtime::measure::effect(ui.ctx(), "menu::note_submenu") {
                    head.note_submenu(false, head.frame);
                    crate::runtime::frame::request_repaint(ui.ctx());
                }
            }
            PanelRow::Alternated(command, alternate) => {
                // The alternate swaps the command only; the salt is the row's own command, so hover and focus stay
                // on the row through the swap.
                let held = crate::runtime::pointer::frame(ui.ctx()).mods;
                let shown = if alternate.selected_by(held) { &alternate.command } else { command };
                let mut item = MenuItem::command(shown.clone()).id_salt(command.key());
                if let Some(key) = key {
                    item = item.automation_key(key);
                }
                item.show(ui);
            }
            PanelRow::Shortcut(command, keys) => {
                let mut item = MenuItem::command(command.clone()).shortcut(keys.clone());
                if let Some(key) = key {
                    item = item.automation_key(key);
                }
                item.show(ui);
            }
            PanelRow::Separator => {
                Divider::horizontal().show(ui);
            }
            PanelRow::Keyed(part, row) => {
                let owner = Env::of(ui).get::<MenuLevel>().owner_key();
                let key = owner.map(|owner| part_key(&owner, part));
                Self::row(ui, row, key, picked);
            }
        }
    }
}
