use std::{fmt, sync::Arc};

/// The id of the theme that stands for each app's own palette.
pub const APP_DEFAULT: &str = "craft.app-default";
/// The suite's default theme: the id apps normally put in their [`crate::AppDefaults`].
pub const SUITE_DEFAULT: &str = "craft.artcraft";
/// Ids with this prefix belong to the built-in themes and [`APP_DEFAULT`].
pub const RESERVED_PREFIX: &str = "craft.";

const MAX_LEN: usize = 64;

/// The form [`check_form`] accepts, as a regular expression: the one every id type shares.
pub(crate) fn form_pattern() -> String {
    format!("^[a-z0-9][a-z0-9._-]{{1,{}}}$", MAX_LEN - 1)
}

/// A theme's stable identity: `[a-z0-9][a-z0-9._-]{1,63}`.
///
/// Renaming a theme keeps its id. Selections and per-app choices refer to themes only by id.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, craft_ui_macros::PlainData)]
pub struct ThemeId(Arc<str>);

/// Why an id is not valid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, craft_ui_macros::PlainData)]
pub enum IdError {
    /// Shorter than 2 or longer than 64 bytes.
    Length,
    /// The first character is not `a-z` or `0-9`.
    Start,
    /// A character outside `a-z 0-9 . _ -`.
    Char(char),
    /// `craft.` ids are the built-ins'; a user or imported theme can't take one.
    Reserved,
    /// The first dot-separated segment is a Windows device name (`con`, `nul`, `aux`, `prn`,
    /// `com1`-`com9`, `lpt1`-`lpt9`), which can't be a file name there.
    DeviceName,
}

/// Windows refuses these as file names, with any extension.
const DEVICE_NAMES: [&str; 22] = [
    "con", "nul", "aux", "prn", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5",
    "lpt6", "lpt7", "lpt8", "lpt9",
];

/// The form shared by theme and app ids.
fn check_form(s: &str) -> Result<(), IdError> {
    if !(2..=MAX_LEN).contains(&s.len()) {
        return Err(IdError::Length);
    }
    let mut chars = s.chars();
    if !chars.next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit()) {
        return Err(IdError::Start);
    }
    if let Some(c) = chars.find(|&c| !(c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))) {
        return Err(IdError::Char(c));
    }
    Ok(())
}

/// The form, then the rules for ids users create, which become file names: no reserved `craft.` prefix and no Windows
/// device name as the first dot-separated part.
fn check_user(s: &str) -> Result<(), IdError> {
    check_form(s)?;
    let first = s.split('.').next().unwrap_or_default();
    if s.starts_with(RESERVED_PREFIX) {
        Err(IdError::Reserved)
    } else if DEVICE_NAMES.iter().any(|d| first.eq_ignore_ascii_case(d)) {
        Err(IdError::DeviceName)
    } else {
        Ok(())
    }
}

/// An id type for a set a theme names by id (an icon pack, an app-icon set): the same form as a [`ThemeId`], with
/// `craft.` ids reserved for built-in sets and other ids naming files in the suite library.
macro_rules! set_id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, craft_ui_macros::PlainData)]
        pub struct $name(Arc<str>);

        impl $name {
            /// Checks the form only, as a theme file does: a well-formed id that names no installed set falls back to
            /// the default drawings.
            pub fn parse(s: &str) -> Result<Self, IdError> {
                check_form(s)?;
                Ok($name(Arc::from(s)))
            }

            /// [`parse`](Self::parse), refusing the reserved `craft.` prefix and Windows device names: for sets users
            /// create or import, whose ids become file names.
            pub fn parse_user(s: &str) -> Result<Self, IdError> {
                check_user(s)?;
                Ok($name(Arc::from(s)))
            }

            /// The id as text.
            pub fn as_str(&self) -> &str {
                &self.0
            }

            /// True for ids in the reserved `craft.` namespace.
            pub fn is_builtin(&self) -> bool {
                self.0.starts_with(RESERVED_PREFIX)
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Debug::fmt(&*self.0, f)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

set_id!(
    /// The id of an icon pack a theme names. `craft.` ids are the built-in sets (`craft.lucide`, `craft.phosphor`,
    /// `craft.carbon`, `craft.tabler`); other ids name packs in the suite library.
    IconPackId
);

set_id!(
    /// The id of an app-icon set a theme names: app icons keyed by app id, apart from the in-app icon pack. No
    /// built-in set exists, so a `craft.` id names nothing and every app shows its shipped icon.
    AppIconSetId
);

/// An app's stable identity, the key of a theme's per-app overrides: the same form as a
/// [`ThemeId`], `[a-z0-9][a-z0-9._-]{1,63}`, without the reserved prefix or device-name rules.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, craft_ui_macros::PlainData)]
pub struct AppId(Arc<str>);

impl AppId {
    /// Checks the form.
    pub fn parse(s: &str) -> Result<Self, IdError> {
        check_form(s)?;
        Ok(AppId(Arc::from(s)))
    }

    /// The id as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The app's display name when it is a suite app, else its id.
    pub fn display_name(&self) -> String {
        suite_app_name(self).map_or_else(|| self.0.to_string(), str::to_owned)
    }
}

/// The suite's apps: the public Craft apps that have or will have a framework UI, as `(id, display name)`. The one
/// list every app picker, scope list and app-icon list reads.
pub const SUITE_APPS: [(&str, &str); 17] = [
    ("photocraft", "PhotoCraft"),
    ("filmcraft", "FilmCraft"),
    ("pdfcraft", "PDFCraft"),
    ("deckcraft", "DeckCraft"),
    ("lightcraft", "LightCraft"),
    ("materialcraft", "MaterialCraft"),
    ("vectorcraft", "VectorCraft"),
    ("wordcraft", "WordCraft"),
    ("designcraft", "DesignCraft"),
    ("cadcraft", "CADCraft"),
    ("effectcraft", "EffectCraft"),
    ("figcraft", "FigCraft"),
    ("gridcraft", "GridCraft"),
    ("soundcraft", "SoundCraft"),
    ("texturecraft", "TextureCraft"),
    ("themecraft", "ThemeCraft"),
    ("fontcraft", "FontCraft"),
];

/// The suite's apps with their display names, in [`SUITE_APPS`] order.
pub fn suite_apps() -> Vec<(AppId, &'static str)> {
    // `suite_apps_parse_and_are_unique` checks the ids' form.
    SUITE_APPS.iter().map(|(id, name)| (AppId(Arc::from(*id)), *name)).collect()
}

/// The display name of the suite app `id`, if it is one.
pub fn suite_app_name(id: &AppId) -> Option<&'static str> {
    SUITE_APPS.iter().find(|(app, _)| *app == id.as_str()).map(|(_, name)| *name)
}

impl fmt::Debug for AppId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&*self.0, f)
    }
}

impl fmt::Display for AppId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl ThemeId {
    /// Checks the form only; [`IdError::Reserved`] comes from [`ThemeId::parse_user`].
    pub fn parse(s: &str) -> Result<Self, IdError> {
        check_form(s)?;
        Ok(ThemeId(Arc::from(s)))
    }

    /// [`ThemeId::parse`], refusing the reserved `craft.` prefix and Windows device names: for
    /// themes users create or import, whose ids become file names.
    pub fn parse_user(s: &str) -> Result<Self, IdError> {
        check_user(s)?;
        Ok(ThemeId(Arc::from(s)))
    }

    /// For the crate's own constants, which are valid by construction (a test checks each).
    pub(crate) fn from_static(s: &'static str) -> Self {
        ThemeId(Arc::from(s))
    }

    /// The id of a theme named `name`: lowercase ASCII letters and digits, every other run one `-`, at most 64 bytes.
    /// It has no `.`, so it is never a built-in's `craft.` id; a name the id rules refuse as it stands (a Windows device
    /// name) gets `-theme`. `None` when the name has no letter or digit.
    pub fn slug(name: &str) -> Option<ThemeId> {
        const MAX_ID: usize = 64;
        let mut slug = String::new();
        for c in name.chars().flat_map(char::to_lowercase) {
            if c.is_ascii_alphanumeric() {
                slug.push(c);
            } else if !slug.is_empty() && !slug.ends_with('-') {
                slug.push('-');
            }
        }
        slug.truncate(MAX_ID);
        let slug = slug.trim_end_matches('-');
        if slug.is_empty() {
            return None;
        }
        ThemeId::parse_user(slug).or_else(|_| ThemeId::parse_user(&format!("{slug}-theme"))).ok()
    }

    /// The id of the suite's default theme ([`SUITE_DEFAULT`]).
    pub fn suite_default() -> Self {
        Self::from_static(SUITE_DEFAULT)
    }

    /// The id as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// True for every id in the reserved `craft.` namespace, including [`APP_DEFAULT`].
    pub fn is_builtin(&self) -> bool {
        self.0.starts_with(RESERVED_PREFIX)
    }

    /// Whether this is [`APP_DEFAULT`].
    pub fn is_app_default(&self) -> bool {
        &*self.0 == APP_DEFAULT
    }
}

impl fmt::Debug for ThemeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&*self.0, f)
    }
}

impl fmt::Display for ThemeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Display for IdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IdError::Length => write!(f, "a theme id has 2 to {MAX_LEN} characters"),
            IdError::Start => f.write_str("a theme id starts with a-z or 0-9"),
            IdError::Char(c) => write!(f, "a theme id can't contain {c:?}; use a-z, 0-9, '.', '_' or '-'"),
            IdError::Reserved => write!(f, "theme ids starting with {RESERVED_PREFIX:?} are reserved for built-in themes"),
            IdError::DeviceName => f.write_str("a theme id can't start with a Windows device name such as \"con\" or \"lpt1\""),
        }
    }
}

impl std::error::Error for IdError {}

impl serde::Serialize for ThemeId {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.0)
    }
}

impl<'de> serde::Deserialize<'de> for ThemeId {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = <std::borrow::Cow<'de, str>>::deserialize(d)?;
        ThemeId::parse(&s).map_err(serde::de::Error::custom)
    }
}

impl serde::Serialize for AppId {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.0)
    }
}

impl<'de> serde::Deserialize<'de> for AppId {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = <std::borrow::Cow<'de, str>>::deserialize(d)?;
        AppId::parse(&s).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suite_apps_parse_and_are_unique() {
        let apps = suite_apps();
        for (id, _) in &apps {
            assert_eq!(AppId::parse(id.as_str()).as_ref(), Ok(id));
        }
        let ids: std::collections::BTreeSet<_> = apps.iter().map(|(id, _)| id.clone()).collect();
        assert_eq!(ids.len(), SUITE_APPS.len());
        assert_eq!(suite_app_name(&AppId::parse("pdfcraft").unwrap()), Some("PDFCraft"));
    }

    #[test]
    fn windows_device_names_are_refused_for_user_ids() {
        for bad in ["con", "nul", "aux", "prn", "com1", "com9", "lpt1", "lpt9", "con.dark", "nul.x", "aux.my-theme"] {
            assert_eq!(ThemeId::parse_user(bad), Err(IdError::DeviceName), "{bad}");
            assert!(ThemeId::parse(bad).is_ok(), "{bad}");
        }
        for ok in ["console", "con-dark", "com0", "com10", "lpt", "my.con", "nullish", "auxiliary"] {
            assert!(ThemeId::parse_user(ok).is_ok(), "{ok}");
        }
    }
}
