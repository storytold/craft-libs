//! The user's menu customization: rows they hid and colours they gave rows.

use std::collections::{BTreeMap, BTreeSet};

use craft_theme::Srgba;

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
        let in_hidden = |row: &Row| self.hidden_submenus.iter().any(|path| path.len() > 1 && row.path.starts_with(path));
        rows.retain(|row| !self.hidden.contains(&row.command.id) && !in_hidden(row));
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
