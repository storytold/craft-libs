//! A theme file for sharing carries the library icon pack and app-icon set its theme names, so it opens with them on
//! another machine. Export › Theme File, the open window's `theme.exportTheme` and the headless export all build it
//! here: [`wanted`] names the sets to ask the library for, [`embed_pack`] and [`embed_app_icons`] put the copies the
//! library gave into the file, and [`Store::export_shared`] does both against a store at once.

use craft_theme::format::{self, ThemeFile};
use craft_theme::{AppIconSetId, IconPackId, ThemeId, app_icons, icon_pack};

use crate::{Store, StoreError};

/// The library sets a theme file names and does not carry yet: what an export asks the library for. Built-in sets
/// are never embedded.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Wanted {
    /// The icon pack to embed.
    pub pack: Option<IconPackId>,
    /// The app-icon set to embed.
    pub app_icons: Option<AppIconSetId>,
}

/// The sets `file` names that it does not carry and that are library files.
pub fn wanted(file: &ThemeFile) -> Wanted {
    Wanted {
        pack: file.theme.icon_pack.clone().filter(|id| !id.is_builtin() && file.embedded.icon_pack.is_none()),
        app_icons: file.theme.app_icons.clone().filter(|id| !id.is_builtin() && file.embedded.app_icons.is_none()),
    }
}

/// What came of putting one set's library copy into a theme file.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum Embedded {
    /// The file carries the set.
    Carried,
    /// The file goes without the set; the text says why, for the person.
    Left(String),
    /// The library could not give the set: the export stops.
    Failed(StoreError),
}

/// Puts the library's copy of the icon pack `id` (`copy`, as the library answered) into `file`.
pub fn embed_pack(file: &mut ThemeFile, id: &IconPackId, copy: Result<&[u8], &StoreError>) -> Embedded {
    match copy.map(icon_pack::parse) {
        Ok(Ok(set)) => {
            file.embedded.icon_pack = Some(set);
            Embedded::Carried
        }
        Ok(Err(error)) => Embedded::Left(format!("Icon pack {} cannot be embedded: {error}", id.as_str())),
        Err(StoreError::NotFound(_)) => Embedded::Left(missing(file, "icon pack", id.as_str())),
        Err(error) => Embedded::Failed(error.clone()),
    }
}

/// Puts the library's copy of the app-icon set `id` (`copy`, as the library answered) into `file`.
pub fn embed_app_icons(file: &mut ThemeFile, id: &AppIconSetId, copy: Result<&[u8], &StoreError>) -> Embedded {
    match copy.map(app_icons::parse) {
        Ok(Ok(set)) => {
            file.embedded.app_icons = Some(set);
            Embedded::Carried
        }
        Ok(Err(error)) => Embedded::Left(format!("App icons {} cannot be embedded: {error}", id.as_str())),
        Err(StoreError::NotFound(_)) => Embedded::Left(missing(file, "app-icon set", id.as_str())),
        Err(error) => Embedded::Failed(error.clone()),
    }
}

fn missing(file: &ThemeFile, kind: &str, id: &str) -> String {
    format!("{} names the {kind} {id}, which is not in the library; the file is saved without it", file.theme.name)
}

impl Store {
    /// The theme `id` as a file for sharing: its stored file (a built-in written out) with the library sets it names
    /// embedded. Also returns why a set was left out.
    pub fn export_shared(&self, id: &ThemeId) -> Result<(ThemeFile, Vec<String>), StoreError> {
        let mut file = format::parse(&self.export(id)?).map_err(StoreError::Format)?;
        let wanted = wanted(&file);
        let mut left = Vec::new();
        let mut take = |embedded: Embedded| match embedded {
            Embedded::Carried => Ok(()),
            Embedded::Left(why) => {
                left.push(why);
                Ok(())
            }
            Embedded::Failed(error) => Err(error),
        };
        if let Some(pack) = &wanted.pack {
            let copy = self.export_icon_pack(pack);
            take(embed_pack(&mut file, pack, copy.as_deref()))?;
        }
        if let Some(set) = &wanted.app_icons {
            let copy = self.export_app_icons(set);
            take(embed_app_icons(&mut file, set, copy.as_deref()))?;
        }
        Ok((file, left))
    }
}
