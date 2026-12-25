//! The user's menu customization: rows they hid and colours they gave rows.

use std::collections::{BTreeMap, BTreeSet};

use craft_theme::Srgba;

#[cfg(doc)]
use crate::model::ItemRole;
use crate::model::{MenuBar, Node, Row};

/// Edit › Menus: the command ids the user hid and the colour each coloured command has, and the
/// submenus they hid or coloured as a whole, each named by its path of English titles from the
/// top-level menu (`["Edit", "Paste Special"]`).
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Customization {
    /// The ids of the commands hidden from the menus.
    pub hidden: BTreeSet<String>,
    /// The colour of each coloured command, by id.
    pub colors: BTreeMap<String, Srgba>,
    /// The paths of the submenus hidden from the menus, with everything in them. A path of one
    /// title names a top-level menu, which is never hidden.
    pub hidden_submenus: BTreeSet<Vec<String>>,
    /// The colour of each coloured submenu's own row, by path.
    pub submenu_colors: BTreeMap<Vec<String>, Srgba>,
}

impl Customization {
    /// A customization hiding the `hidden` ids and colouring each `colors` id.
    pub fn new(hidden: impl IntoIterator<Item = String>, colors: impl IntoIterator<Item = (String, Srgba)>) -> Self {
        Customization { hidden: hidden.into_iter().collect(), colors: colors.into_iter().collect(), ..Default::default() }
    }

    /// The same customization, also hiding the submenus at the `hidden` paths and colouring the
    /// row of each submenu in `colors`.
    pub fn with_submenus(mut self, hidden: impl IntoIterator<Item = Vec<String>>, colors: impl IntoIterator<Item = (Vec<String>, Srgba)>) -> Self {
        self.hidden_submenus = hidden.into_iter().collect();
        self.submenu_colors = colors.into_iter().collect();
        self
    }

    /// Drops the rows whose command id is hidden and the rows inside a hidden submenu, and sets
    /// the tint of the rows whose id has a colour. Separators stay; `from_items` tidies them and
    /// drops a submenu left with no rows.
    pub fn apply(&self, rows: &mut Vec<Row>) {
        self.hide(rows, None);
        self.tint(rows);
    }

    /// [`apply`](Self::apply), with every row of the top-level menu `full` shown (the hidden ones too), and each other
    /// menu that lost a row ending with a separator and the row `show_all` makes for its path: a "Show All Menu Items"
    /// row that shows the hidden rows again. A menu whose every row is hidden is gone, so its row goes to the nearest
    /// menu around it that keeps a row; a top-level menu always keeps its row. A menu that lost nothing gets none.
    /// Tag each such row of the built bar with [`ItemRole::ShowAllMenuItems`] ([`MenuBar::tag_item`]), so the
    /// layouts keep it last after the items they move to a menu's end.
    pub fn apply_showing(&self, rows: &mut Vec<Row>, full: Option<&str>, show_all: impl Fn(&[String]) -> Row) {
        let lost = self.hide(rows, full);
        let mut ends: Vec<Vec<String>> = Vec::new();
        for mut path in lost {
            // A menu left with no row of its own is dropped by `from_items`: its parent lost it.
            while path.len() > 1 && !rows.iter().any(|row| row.label != "---" && row.path.starts_with(&path)) {
                path.pop();
            }
            if !ends.contains(&path) {
                ends.push(path);
            }
        }
        // A row after every other row of its menu ends that menu's level, after its submenus (`from_items`).
        for path in ends {
            let at: Vec<&str> = path.iter().map(String::as_str).collect();
            rows.push(Row::separator(&at));
            rows.push(show_all(&path));
        }
        self.tint(rows);
    }

    /// Drops the hidden rows outside the top-level menu `full` and returns the paths of the menus that lost one, in
    /// the order of their first loss.
    fn hide(&self, rows: &mut Vec<Row>, full: Option<&str>) -> Vec<Vec<String>> {
        let shown = |row: &Row| full.is_some_and(|top| row.path.first().is_some_and(|first| first == top));
        let hidden_submenu = |row: &Row| self.hidden_submenus.iter().find(|path| path.len() > 1 && row.path.starts_with(path));
        let mut lost: Vec<Vec<String>> = Vec::new();
        rows.retain(|row| {
            if shown(row) {
                return true;
            }
            // A hidden submenu is a row its parent lost.
            let menu = match hidden_submenu(row) {
                Some(path) => path[..path.len() - 1].to_vec(),
                None if self.hidden.contains(&row.command.id) => row.path.clone(),
                None => return true,
            };
            if !lost.contains(&menu) {
                lost.push(menu);
            }
            false
        });
        lost
    }

    fn tint(&self, rows: &mut [Row]) {
        for row in rows.iter_mut() {
            if let Some(color) = self.colors.get(&row.command.id) {
                row.tint = Some(*color);
            }
        }
    }

    /// Sets the tint of each coloured submenu's own row in `bar`, as `from_items` built it from the
    /// rows: its titles still the English ones the paths name. The rows inside a coloured submenu
    /// keep their own tints.
    pub fn tint_submenus(&self, bar: &mut MenuBar) {
        fn level(nodes: &mut [Node], path: &mut Vec<String>, colors: &BTreeMap<Vec<String>, Srgba>) {
            for node in nodes {
                if let Node::Submenu { label, children, tint, .. } = node {
                    path.push(label.clone());
                    if let Some(color) = colors.get(path.as_slice()) {
                        *tint = Some(*color);
                    }
                    level(children, path, colors);
                    path.pop();
                }
            }
        }
        if self.submenu_colors.is_empty() {
            return;
        }
        for menu in &mut bar.menus {
            let mut path = vec![menu.title.clone()];
            level(&mut menu.children, &mut path, &self.submenu_colors);
        }
    }
}
