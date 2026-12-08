//! The Appearance menu: the mode radios, the favourite themes, a Light Theme and a Dark Theme submenu
//! (Built-in and Installed rows), a row that steps to the next mode, and Import Theme and Appearance Settings.
//!
//! The Mac layout puts the submenu in the app menu ([`crate::ItemRole::Appearance`]); Windows and
//! Linux keep it where the app puts it. Choosing a row reports [`THEME_COMMAND`] with the choice.
//!
//! An app that follows the suite builds the menu with [`ThemeMenu::of`] from its follow's themes and selection
//! (`SuiteFollow::themes`, `SuiteFollow::selection`) and writes a pick with
//! `follow.choose(choice.change(follow.selection()))`: the app's own choice, so a pick changes only that app.

use craft_keymap::CommandRef;
use craft_theme::{ModeChoice, Selection, ThemeDef, ThemeId, Variants};
use craft_theme_store::SelectionChange;

use crate::model::{Item, ItemRole, Node, tidy};

/// The command every Appearance row runs: `{"mode":"system"|"light"|"dark"|"next"}`,
/// `{"theme": "<id>", "dark": <bool>}` or `{"action":"import"|"settings"}`.
pub const THEME_COMMAND: &str = "app.theme";

/// What an Appearance row chose.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ThemeChoice {
    /// The mode: follow the system, or fixed light or dark.
    Mode(ModeChoice),
    /// A theme in its light (`dark: false`) or dark mode.
    #[non_exhaustive]
    Theme {
        /// The theme.
        id: ThemeId,
        /// Whether its dark mode is chosen.
        dark: bool,
    },
    /// Step to the next mode.
    NextMode,
    /// Import a theme file; the app runs its import.
    Import,
    /// Open the app's Appearance settings.
    Settings,
}

impl ThemeChoice {
    /// The theme `id` in its dark mode when `dark`, else its light mode.
    pub fn theme(id: ThemeId, dark: bool) -> Self {
        ThemeChoice::Theme { id, dark }
    }

    /// The choice a command made, `None` for any other command or an unknown parameter.
    pub fn from_command(command: &CommandRef) -> Option<ThemeChoice> {
        if command.id != THEME_COMMAND {
            return None;
        }
        if let Some(mode) = command.params.get("mode") {
            return match mode.as_str()? {
                "system" => Some(ThemeChoice::Mode(ModeChoice::System)),
                "light" => Some(ThemeChoice::Mode(ModeChoice::Light)),
                "dark" => Some(ThemeChoice::Mode(ModeChoice::Dark)),
                "next" => Some(ThemeChoice::NextMode),
                _ => None,
            };
        }
        if let Some(action) = command.params.get("action") {
            return match action.as_str()? {
                "import" => Some(ThemeChoice::Import),
                "settings" => Some(ThemeChoice::Settings),
                _ => None,
            };
        }
        let id = ThemeId::parse(command.params.get("theme")?.as_str()?).ok()?;
        let dark = command.params.get("dark")?.as_bool()?;
        Some(ThemeChoice::Theme { id, dark })
    }

    /// The change of the app's own choice this row makes, from what the app shows, or `None` for Import and
    /// Settings, which the app runs itself. A mode row sets the mode; Next Mode steps System, Light, Dark, System; a
    /// theme row puts the theme in its mode's slot and switches the mode only when it is fixed to the other mode,
    /// so under Sync with System the mode stays.
    pub fn change(&self, shown: &Selection) -> Option<SelectionChange> {
        Some(match self {
            ThemeChoice::Mode(mode) => SelectionChange::mode(*mode),
            ThemeChoice::Theme { id, dark } => {
                let (slot, other) = if *dark {
                    (SelectionChange::theme_dark(id.clone()), ModeChoice::Light)
                } else {
                    (SelectionChange::theme_light(id.clone()), ModeChoice::Dark)
                };
                if shown.mode == other { slot.then(SelectionChange::mode(if *dark { ModeChoice::Dark } else { ModeChoice::Light })) } else { slot }
            }
            ThemeChoice::NextMode => SelectionChange::mode(match shown.mode {
                ModeChoice::System => ModeChoice::Light,
                ModeChoice::Light => ModeChoice::Dark,
                ModeChoice::Dark => ModeChoice::System,
            }),
            ThemeChoice::Import | ThemeChoice::Settings => return None,
        })
    }

    /// The command that makes this choice.
    pub fn command(&self) -> CommandRef {
        let params = match self {
            ThemeChoice::Mode(mode) => serde_json::json!({ "mode": match mode {
                ModeChoice::System => "system",
                ModeChoice::Light => "light",
                ModeChoice::Dark => "dark",
            } }),
            ThemeChoice::NextMode => serde_json::json!({ "mode": "next" }),
            ThemeChoice::Import => serde_json::json!({ "action": "import" }),
            ThemeChoice::Settings => serde_json::json!({ "action": "settings" }),
            ThemeChoice::Theme { id, dark } => serde_json::json!({ "theme": id.as_str(), "dark": dark }),
        };
        CommandRef::with_params(THEME_COMMAND, params)
    }
}

/// One theme row: the theme, its mode and its shown name.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ThemeRow {
    /// The theme.
    pub id: ThemeId,
    /// Whether the row is the theme's dark mode.
    pub dark: bool,
    /// The name shown.
    pub name: String,
    /// Whether the theme is built in (else installed).
    pub builtin: bool,
}

impl ThemeRow {
    /// A row for `id` in its light or dark mode, shown as `name`.
    pub fn new(id: ThemeId, dark: bool, name: impl Into<String>) -> ThemeRow {
        ThemeRow { builtin: id.is_builtin(), id, dark, name: name.into() }
    }
}

/// The Appearance submenu.
///
/// Rows: the mode radios (Sync with System, Light, Dark); the Favorites heading and a row per favourite theme and
/// variant; the Light Theme and Dark Theme submenus, each with Built-in and Installed headings and radio rows; the
/// mode toggle; Import Theme and Appearance Settings. A heading or separator shows only over rows. The mode radio
/// and each slot's theme row are the selected ones (a check mark on macOS).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeMenu {
    rows: Vec<ThemeRow>,
    mode: ModeChoice,
    light: ThemeId,
    dark: ThemeId,
    favorites: Vec<ThemeId>,
}

impl ThemeMenu {
    /// The menu of `themes` (built-ins and the library themes shown in apps, as `SuiteFollow::themes` lists them) with
    /// what the app shows selected: a Light row for each theme with a light variant and a Dark row for each with a
    /// dark one, named by the theme.
    pub fn of(themes: &[ThemeDef], shown: &Selection) -> Self {
        let has = |theme: &ThemeDef, dark: bool| {
            matches!((theme.variants, dark), (Variants::Both, _) | (Variants::DarkOnly, true) | (Variants::LightOnly, false))
        };
        let rows = [false, true]
            .into_iter()
            .flat_map(|dark| {
                themes.iter().filter(move |theme| has(theme, dark)).map(move |theme| ThemeRow::new(theme.id.clone(), dark, theme.name.as_str()))
            })
            .collect();
        ThemeMenu { rows, mode: shown.mode, light: shown.theme.light.clone(), dark: shown.theme.dark.clone(), favorites: Vec::new() }
    }

    /// The favourite themes the Favorites rows list, in this order (the suite's favourites; the caller passes them).
    pub fn favorites(mut self, ids: &[ThemeId]) -> Self {
        self.favorites = ids.to_vec();
        self
    }

    fn row_item(&self, row: &ThemeRow, label: String) -> Node {
        let slot = if row.dark { &self.dark } else { &self.light };
        Node::Item(Item::new(ThemeChoice::Theme { id: row.id.clone(), dark: row.dark }.command(), label).radio(*slot == row.id))
    }

    /// The Light Theme or Dark Theme submenu.
    fn slot_menu(&self, dark: bool, labels: &ThemeLabels) -> Node {
        let rows = |builtin: bool| {
            self.rows.iter().filter(|r| r.dark == dark && r.builtin == builtin).map(|r| self.row_item(r, r.name.clone())).collect::<Vec<_>>()
        };
        let mut nodes = vec![Node::heading(labels.built_in.as_str())];
        nodes.extend(rows(true));
        nodes.push(Node::heading(labels.installed.as_str()));
        nodes.extend(rows(false));
        Node::submenu(if dark { labels.dark_theme.as_str() } else { labels.light_theme.as_str() }, nodes)
    }

    /// The rows as radio items running [`THEME_COMMAND`].
    pub fn items(&self, labels: &ThemeLabels) -> Vec<Node> {
        let mode = |mode: ModeChoice, label: &str| Node::Item(Item::new(ThemeChoice::Mode(mode).command(), label).radio(self.mode == mode));
        let mut nodes = vec![
            mode(ModeChoice::System, labels.system.as_str()),
            mode(ModeChoice::Light, labels.light.as_str()),
            mode(ModeChoice::Dark, labels.dark.as_str()),
            Node::Separator,
            Node::heading(labels.favorites.as_str()),
        ];
        for id in &self.favorites {
            for row in self.rows.iter().filter(|r| r.id == *id) {
                let template = if row.dark { labels.favorite_dark.as_str() } else { labels.favorite_light.as_str() };
                nodes.push(self.row_item(row, template.replace("{name}", &row.name)));
            }
        }
        nodes.push(Node::Separator);
        nodes.push(self.slot_menu(false, labels));
        nodes.push(self.slot_menu(true, labels));
        nodes.push(Node::Separator);
        nodes.push(Node::Item(Item::new(ThemeChoice::NextMode.command(), labels.toggle.as_str())));
        nodes.push(Node::Separator);
        nodes.push(Node::Item(Item::new(ThemeChoice::Import.command(), labels.import.as_str())));
        nodes.push(Node::Item(Item::new(ThemeChoice::Settings.command(), labels.settings.as_str())));
        tidy(&mut nodes);
        nodes
    }

    /// The "Appearance" submenu, tagged [`crate::ItemRole::Appearance`].
    pub fn submenu(&self, labels: &ThemeLabels) -> Node {
        Node::submenu(labels.theme.as_str(), self.items(labels)).role(ItemRole::Appearance)
    }
}

craft_ui::words! {
    /// The Appearance menu's labels, English by default.
    #[non_exhaustive]
    pub struct ThemeLabels {
        theme: "theme.menu" = "Appearance";
        system: "theme.system" = "Sync with System";
        light: "theme.light" = "Light";
        dark: "theme.dark" = "Dark";
        light_theme: "theme.lightTheme" = "Light Theme";
        dark_theme: "theme.darkTheme" = "Dark Theme";
        favorites: "theme.favorites" = "Favorites";
        built_in: "theme.builtIn" = "Built-in";
        installed: "theme.installed" = "Installed";
        favorite_light: "theme.favoriteLight" = "{name} — Light";
        favorite_dark: "theme.favoriteDark" = "{name} — Dark";
        import: "theme.import" = "Import Theme…";
        toggle: "theme.toggle" = "Next Mode";
        settings: "theme.settings" = "Appearance Settings…";
    }
}
