//! What a save writes over the file a theme was read from.

use super::ThemeFile;
use crate::ThemeDef;

impl ThemeFile {
    /// `theme` as a file with this file's unknown keys and the sets it carries, a carried set kept only while `theme`
    /// still names it.
    pub fn with_theme(&self, theme: ThemeDef) -> ThemeFile {
        let mut file = self.clone();
        file.theme = theme;
        if file.embedded.icon_pack.as_ref().map(|pack| &pack.pack.id) != file.theme.icon_pack.as_ref() {
            file.embedded.icon_pack = None;
        }
        if file.embedded.app_icons.as_ref().map(|set| &set.set.id) != file.theme.app_icons.as_ref() {
            file.embedded.app_icons = None;
        }
        file
    }

    /// What Save writes for `draft`, an edit of this file's theme: `draft` with the version after this file's,
    /// through [`with_theme`](Self::with_theme).
    pub fn next_save(&self, mut draft: ThemeDef) -> ThemeFile {
        draft.version = self.theme.version.saturating_add(1);
        self.with_theme(draft)
    }
}
