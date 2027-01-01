//! `PanelMenu`: the rows of a dock panel's menu (the button at the end of a group's tab strip and a tab's context
//! menu): the host's rows, then the dock's rows.

use super::MenuItem;
use super::level::MenuLevel;
use super::popup::{Menu, entry_rows};
use super::words::MenuWords;
use crate::contract::{Entry, Props as _, Show as _};
use crate::display::Divider;
use crate::runtime::access::part_key;
use crate::runtime::commands::CommandRef;
use crate::runtime::env::{Env, Label};
use crate::runtime::measure;
use crate::runtime::memory::with_shown;
use crate::runtime::overlay;
use craft_theme::Rgba;
use egui::{Context, Id, Ui};
use std::sync::Arc;

/// The key part of a level's Show All Menu Items row, under the level's menu key.
const SHOW_ALL_PART: &str = "showAllMenuItems";

/// The slot, under a menu's owner, of [`KeptShown`].
const HIDDEN_ROWS: &str = "menu_hidden_rows";

/// A dock row of a panel or column menu that a command cannot name: it goes back to the dock as the pick. The panel
/// commands themselves are `PanelRow::Command` rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GroupItem {
    /// A target of the Move Panel To submenu, by its index in the dock's move targets.
    MoveTo(usize),
    /// A tab of the Tab Group submenu, by its index in the panel's group: picking it makes that tab the active one.
    ShowTab(usize),
    /// Collapse to Icons, or Expand Panels on an iconic column.
    CollapseToIcons,
    /// Auto-Collapse Iconic Panels.
    AutoCollapse,
    /// Close, in a menu that is not the shown panel's (a collapsed column's icon menu, a tab behind the shown one).
    ClosePanel,
    /// Close Tab Group, in the same menus.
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
    /// A submenu row with its enabled state: with it false the row keeps its submenu arrow and menu-popup role but
    /// draws disabled and does not open (a submenu none of whose rows can run now), as
    /// [`Menu::submenu_row_enabled`] does. With it true the row is a [`PanelRow::Submenu`].
    SubmenuEnabled(Label, bool, Vec<PanelRow>),
    /// A command row that runs its alternate's command while the alternate's modifiers are held, as the bar's rows do.
    Alternated(CommandRef, super::Alternate),
    /// A command row that shows the caller's shortcut text in place of its command's chord: a row that runs one
    /// command and shows the key of another that does the same, such as a dialog row showing the key of the command
    /// it stands for. The text binds no key, and a context menu whose shortcuts the app hides does not draw it.
    Shortcut(CommandRef, Label),
    /// A command row under its own label that shows the caller's shortcut text in place of its command's chord: the
    /// label, the command, then the shortcut text. Check and enabled state still come from the command. The text binds
    /// no key, and a context menu whose shortcuts the app hides does not draw it.
    LabelledShortcut(Label, CommandRef, Label),
    /// A separator.
    Separator,
    /// A row keyed `<menu key>.<part>` under the key of the menu that shows it ([`PanelRow::keyed`]).
    Keyed(Arc<str>, Box<PanelRow>),
    /// A row with a user label colour behind it, as a customized menu colours its rows: a command row (plain,
    /// labelled, alternated or with its own shortcut text) takes the tint, other rows show as they are.
    Tinted(Rgba, Box<PanelRow>),
    /// A row the user hid. The menu leaves it out, with the separators that would then stand at an end or twice in a
    /// row, and ends that level with a separator and Show All Menu Items, which shows every hidden row of the menu
    /// ([`PanelMenu::show_hidden`]). The dock's, the drawer's and the task bar's menus do so until the menu closes.
    Hidden(Box<PanelRow>),
}

impl PanelRow {
    /// `row`, its node keyed `<menu key>.<part>` under the key of the menu that shows it (the dock's group menu takes
    /// the group's menu key); with no menu key the row takes none, as an unkeyed row does. A separator takes no key.
    pub fn keyed(part: impl Into<Arc<str>>, row: PanelRow) -> PanelRow {
        PanelRow::Keyed(part.into(), Box::new(row))
    }

    /// `row` with the user label colour `tint` behind it ([`PanelRow::Tinted`]).
    pub fn tinted(tint: impl Into<Rgba>, row: PanelRow) -> PanelRow {
        PanelRow::Tinted(tint.into(), Box::new(row))
    }

    /// `row`, hidden by the user ([`PanelRow::Hidden`]).
    pub fn hidden(row: PanelRow) -> PanelRow {
        PanelRow::Hidden(Box::new(row))
    }

    /// Whether the user hid the row: it is [`PanelRow::Hidden`], also under a key or a tint.
    pub fn is_hidden(&self) -> bool {
        match self {
            PanelRow::Hidden(_) => true,
            PanelRow::Keyed(_, row) | PanelRow::Tinted(_, row) => row.is_hidden(),
            _ => false,
        }
    }

    /// Whether the row is a separator, also under a key, a tint or a hiding.
    fn is_separator(&self) -> bool {
        match self {
            Self::Separator => true,
            Self::Item(entry) => entry.is_separator(),
            Self::Keyed(_, row) | Self::Tinted(_, row) => row.is_separator(),
            Self::Hidden(row) => row.is_separator(),
            _ => false,
        }
    }
}

/// The rows of one menu level as shown, and whether any row was left out. With `show_hidden`, or with no hidden row,
/// the rows as the host gave them; else without the hidden rows and without the separators that hiding left at an end
/// of the level or next to another separator. Where rows stand above the level (`follows`), its start is no end.
fn shown_rows(rows: &[&PanelRow], show_hidden: bool, follows: bool) -> (Vec<PanelRow>, bool) {
    if show_hidden || !rows.iter().any(|row| row.is_hidden()) {
        return (rows.iter().map(|row| (*row).clone()).collect(), false);
    }
    let mut shown: Vec<PanelRow> = Vec::with_capacity(rows.len());
    for row in rows.iter().filter(|row| !row.is_hidden()) {
        if row.is_separator() && shown.last().map_or(!follows, PanelRow::is_separator) {
            continue;
        }
        shown.push((*row).clone());
    }
    while shown.last().is_some_and(PanelRow::is_separator) {
        shown.pop();
    }
    (shown, true)
}

/// `item` with `tint` behind it, when there is one.
fn with_tint(item: MenuItem<'_>, tint: Option<Rgba>) -> MenuItem<'_> {
    match tint {
        Some(color) => item.tint(color),
        None => item,
    }
}

/// What a [`PanelMenu`] reports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct PanelMenuOutput {
    /// The dock row that ran in this pass.
    pub picked: Option<GroupItem>,
    /// Show All Menu Items ran in this pass: the caller shows the menu's hidden rows from the next pass
    /// ([`PanelMenu::show_hidden`]). The menu stays open.
    pub show_all: bool,
}

/// Whether the open menu under a [`PanelMenu::keep_hidden_rows`] owner shows its hidden rows.
#[derive(Clone, Copy, Default)]
struct KeptShown(bool);

/// Hides the rows again in a menu that keeps them under `owner` ([`PanelMenu::keep_hidden_rows`]), for a request that
/// opens it anew while it is still open. Call before the menu shows in that pass.
#[doc(hidden)]
pub fn forget_hidden_rows(ctx: &Context, owner: Id) {
    if !measure::active(ctx) {
        with_shown(ctx, owner, owner.with(HIDDEN_ROWS), |kept: &mut KeptShown| kept.0 = false);
    }
}

/// What a level's rows report while they are shown.
#[derive(Default)]
struct Ran {
    picked: Option<GroupItem>,
    show_all: bool,
}

/// The rows of one panel's menu: the host's rows, a separator, then the dock's rows. Menu-body content: show it in
/// the body of a `Menu`. Rows the user hid ([`PanelRow::Hidden`]) are left out, and each level that had one ends with
/// Show All Menu Items, unless the menu shows its hidden rows.
#[derive(crate::contract::Pattern)]
pub struct PanelMenu {
    host: Vec<PanelRow>,
    group: Vec<PanelRow>,
    show_hidden: bool,
    kept: Option<Id>,
    follows: bool,
}

impl PanelMenu {
    /// A menu of the host's `host` rows followed by the dock's `group` rows.
    pub fn new(host: Vec<PanelRow>, group: Vec<PanelRow>) -> Self {
        PanelMenu { host, group, show_hidden: false, kept: None, follows: false }
    }

    /// Show the rows the user hid as ordinary rows, without Show All Menu Items: the menu after its Show All Menu
    /// Items ran.
    #[must_use]
    pub fn show_hidden(mut self, on: bool) -> Self {
        self.show_hidden = on;
        self
    }

    /// Keeps the rows that Show All Menu Items showed until the menu closes, for a caller with no state of its own for
    /// [`show_hidden`](Self::show_hidden). The state is kept under `owner`, a component shown while the menu is open;
    /// each opening of the menu's layer starts with the hidden rows left out.
    #[doc(hidden)]
    #[must_use]
    pub fn keep_hidden_rows(mut self, owner: Id) -> Self {
        self.kept = Some(owner);
        self
    }

    /// The caller shows rows of its own above these in the same menu body, so a separator at the start of these shows,
    /// between the caller's rows and these.
    #[must_use]
    pub fn follows_rows(mut self, on: bool) -> Self {
        self.follows = on;
        self
    }

    /// Shows the rows in the menu body `ui` and reports the dock row that ran.
    pub fn show(self, ui: &mut Ui) -> PanelMenuOutput {
        let mut ran = Ran::default();
        let ctx = ui.ctx().clone();
        let mut show_hidden = self.show_hidden;
        if let Some(owner) = self.kept {
            if overlay::drawing_parent(&ctx).is_some_and(|layer| overlay::opening(&ctx, layer)) {
                forget_hidden_rows(&ctx, owner);
            }
            show_hidden |= with_shown(&ctx, owner, owner.with(HIDDEN_ROWS), |kept: &mut KeptShown| kept.0);
        }
        // The host's rows and the dock's are one level, a separator between them; the level drops a separator at an
        // end, so hiding every host row, or a side with no rows, leaves no divider before the dock's.
        let mut level: Vec<&PanelRow> = self.host.iter().collect();
        level.push(&PanelRow::Separator);
        level.extend(self.group.iter());
        Self::level(ui, &level, show_hidden, self.follows, &mut ran);
        if let Some(owner) = self.kept.filter(|_| ran.show_all && !measure::active(&ctx)) {
            with_shown(&ctx, owner, owner.with(HIDDEN_ROWS), |kept: &mut KeptShown| kept.0 = true);
            ctx.request_repaint();
        }
        PanelMenuOutput { picked: ran.picked, show_all: ran.show_all }
    }

    /// One level's rows, then, when some of them are hidden, a separator and Show All Menu Items. A separator shows
    /// only between two rows, once however many stand there; where rows stand above the level (`follows`), one at its
    /// start is between two rows too.
    fn level(ui: &mut Ui, rows: &[&PanelRow], show_hidden: bool, follows: bool, ran: &mut Ran) {
        let (shown, hid) = shown_rows(rows, show_hidden, follows);
        let mut has_row = follows;
        let mut separator = false;
        for row in &shown {
            if row.is_separator() {
                separator = has_row;
                continue;
            }
            if separator {
                Divider::horizontal().show(ui);
                separator = false;
            }
            Self::row(ui, row, None, None, show_hidden, ran);
            has_row = true;
        }
        if hid {
            Divider::horizontal().show(ui);
            let words = Env::of(ui).words::<MenuWords>();
            let mut item = MenuItem::new(words.panel_show_all.clone()).keep_open(true);
            if let Some(owner) = Env::of(ui).get::<MenuLevel>().owner_key() {
                item = item.automation_key(part_key(&owner, SHOW_ALL_PART));
            }
            if item.show(ui).ran {
                ran.show_all = true;
            }
        }
    }

    /// One row, its node keyed `key` and its command row tinted `tint` when given.
    fn row(ui: &mut Ui, row: &PanelRow, key: Option<Arc<str>>, tint: Option<Rgba>, show_hidden: bool, ran: &mut Ran) {
        match row {
            PanelRow::Command(command) => {
                let mut item = with_tint(MenuItem::command(command.clone()), tint);
                if let Some(key) = key {
                    item = item.automation_key(key);
                }
                item.show(ui);
            }
            PanelRow::Labelled(label, command) => {
                let mut item = with_tint(MenuItem::command(command.clone()).label(label.clone()), tint);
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
                    ran.picked = entry.value().copied();
                }
            }
            PanelRow::Submenu(label, rows) => Self::submenu(ui, label, true, rows, key, show_hidden, ran),
            PanelRow::SubmenuEnabled(label, enabled, rows) => Self::submenu(ui, label, *enabled, rows, key, show_hidden, ran),
            PanelRow::Alternated(command, alternate) => {
                // The alternate swaps the command only; the salt is the row's own command, so hover and focus stay
                // on the row through the swap.
                let held = crate::runtime::pointer::frame(ui.ctx()).mods;
                let shown = if alternate.selected_by(held) { &alternate.command } else { command };
                let mut item = with_tint(MenuItem::command(shown.clone()).id_salt(command.key()), tint);
                if let Some(key) = key {
                    item = item.automation_key(key);
                }
                item.show(ui);
            }
            PanelRow::Shortcut(command, keys) => {
                let mut item = with_tint(MenuItem::command(command.clone()).shortcut(keys.clone()), tint);
                if let Some(key) = key {
                    item = item.automation_key(key);
                }
                item.show(ui);
            }
            PanelRow::LabelledShortcut(label, command, keys) => {
                let mut item = with_tint(MenuItem::command(command.clone()).label(label.clone()).shortcut(keys.clone()), tint);
                if let Some(key) = key {
                    item = item.automation_key(key);
                }
                item.show(ui);
            }
            PanelRow::Separator => {}
            PanelRow::Keyed(part, row) => {
                let owner = Env::of(ui).get::<MenuLevel>().owner_key();
                let key = owner.map(|owner| part_key(&owner, part));
                Self::row(ui, row, key, tint, show_hidden, ran);
            }
            PanelRow::Tinted(color, row) => Self::row(ui, row, key, Some(*color), show_hidden, ran),
            // Shown only while the menu shows its hidden rows: `shown_rows` left it out otherwise.
            PanelRow::Hidden(row) => Self::row(ui, row, key, tint, show_hidden, ran),
        }
    }

    /// A submenu row of `rows` as one level, enabled or not, its node keyed `key` when given.
    fn submenu(ui: &mut Ui, label: &Label, enabled: bool, rows: &[PanelRow], key: Option<Arc<str>>, show_hidden: bool, ran: &mut Ran) {
        let level: Vec<&PanelRow> = rows.iter().collect();
        match key {
            Some(key) => {
                Menu::submenu_row_keyed(ui, label.clone(), key, enabled, None, |ui, _| Self::level(ui, &level, show_hidden, false, ran));
            }
            None => {
                Menu::submenu_row_enabled(ui, label.clone(), enabled, |ui, _| Self::level(ui, &level, show_hidden, false, ran));
            }
        }
    }
}
