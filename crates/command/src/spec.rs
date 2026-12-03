//! Static command rows and the allocation-free view used by enumeration.

/// One built-in command. The nine fields match the per-app `CommandSpec` row.
///
/// `enabled` is `fn(&S)`. FilmCraft and EffectCraft already apply named params
/// in `enabled_for` / `execute` by standing the named targets in for the
/// selection. Putting `&Value` on this function pointer would change every
/// enablement function in both apps.
pub struct CommandSpec<S, E> {
    pub id: &'static str,
    pub label: &'static str,
    pub menu: &'static [&'static str],
    pub shortcut: Option<&'static str>,
    /// Further default shortcuts. Menus and tooltips show `shortcut` only.
    pub alt_shortcuts: &'static [&'static str],
    pub params: &'static str,
    pub enabled: fn(&S) -> Result<(), String>,
    pub run: fn(&mut S, &serde_json::Value) -> Result<serde_json::Value, E>,
    pub journal: bool,
}

/// Menu path borrowed from a static row or from a dynamic command's `Arc`s.
///
/// `for_each` builds this view without allocating.
pub enum Menu<'a> {
    Static(&'a [&'static str]),
    Shared(&'a [std::sync::Arc<str>]),
}

/// Borrowed command metadata. `dynamic` is false for built-in rows.
pub struct CommandView<'a> {
    pub id: &'a str,
    pub label: &'a str,
    pub shortcut: Option<&'a str>,
    /// Empty for a dynamic command.
    pub alt_shortcuts: &'a [&'static str],
    pub params: &'a str,
    pub journal: bool,
    pub dynamic: bool,
    pub menu: Menu<'a>,
}

/// A shortcut string of a row that is not a keymap binding.
#[cfg(feature = "keymap")]
#[derive(Clone, Debug, PartialEq)]
pub struct ShortcutError {
    /// The command whose row holds the text.
    pub id: String,
    /// The text that did not parse.
    pub text: String,
    pub why: craft_keymap::BindingError,
}

#[cfg(feature = "keymap")]
impl std::fmt::Display for ShortcutError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "command {}: shortcut {:?}: {}", self.id, self.text, self.why)
    }
}

#[cfg(feature = "keymap")]
impl std::error::Error for ShortcutError {}

/// The keymap's description of a command: the label, the menu path ending in the label, and the
/// shortcuts parsed into bindings (`shortcut` first, then `alt_shortcuts`).
#[cfg(feature = "keymap")]
fn keymap_def<'a>(
    id: &str,
    label: &str,
    menu: impl Iterator<Item = &'a str>,
    shortcuts: impl Iterator<Item = &'a str>,
    scope: craft_keymap::Scope,
) -> Result<craft_keymap::CommandDef, ShortcutError> {
    let mut def = craft_keymap::CommandDef::new(id, label, scope);
    let mut path: Vec<String> = menu.map(str::to_owned).collect();
    if !path.is_empty() {
        path.push(label.to_owned());
        def.paths.push(path);
    }
    for text in shortcuts {
        let binding = craft_keymap::Binding::parse(text).map_err(|why| ShortcutError { id: id.to_owned(), text: text.to_owned(), why })?;
        def.defaults.push(binding);
    }
    Ok(def)
}

#[cfg(feature = "keymap")]
impl<S, E> CommandSpec<S, E> {
    /// This row as the keymap describes a command, with `scope` as its home scope. The row keeps
    /// the fields only the registry uses (`params`, `enabled`, `run`, `journal`); label, menu path
    /// and shortcuts come from the returned `CommandDef`, so the keymap, the menus and the command
    /// palette read one description. Fails when a shortcut string is not a binding.
    pub fn def(&self, scope: craft_keymap::Scope) -> Result<craft_keymap::CommandDef, ShortcutError> {
        keymap_def(self.id, self.label, self.menu.iter().copied(), self.shortcut.into_iter().chain(self.alt_shortcuts.iter().copied()), scope)
    }
}

#[cfg(feature = "keymap")]
impl CommandView<'_> {
    /// The same description for a row seen through the view, a dynamic command included.
    pub fn def(&self, scope: craft_keymap::Scope) -> Result<craft_keymap::CommandDef, ShortcutError> {
        let menu: Vec<&str> = match &self.menu {
            Menu::Static(path) => path.to_vec(),
            Menu::Shared(path) => path.iter().map(|part| &**part).collect(),
        };
        keymap_def(self.id, self.label, menu.into_iter(), self.shortcut.into_iter().chain(self.alt_shortcuts.iter().copied()), scope)
    }
}
