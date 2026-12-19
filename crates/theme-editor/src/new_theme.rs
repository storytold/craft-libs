//! File › New Theme: what New Theme creates. The dialog over it is the panels' (`new_theme_dialog`).

use craft_theme::ThemeId;

/// What New Theme creates: the name typed and the id of the theme it copies.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct NewTheme {
    /// The new theme's name; its id is the name's [`ThemeId::slug`].
    pub name: String,
    /// The id of the theme the new one copies and is based on.
    pub base: String,
}

impl NewTheme {
    /// A new theme named `name`, copying the theme `base`.
    pub fn new(name: impl Into<String>, base: &ThemeId) -> Self {
        NewTheme { name: name.into(), base: base.as_str().to_owned() }
    }
}
