//! The user's data about fonts, as stored in `config.toml`.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::PathBuf;

use craft_settings::{MergeRule, Settings};
use serde::{Deserialize, Serialize};

use crate::{FaceId, MarkId};

/// The settings id of the library data. [`crate::library_dir`] is the folder it is kept in.
pub const LIBRARY_ID: &str = "fontcraft-library";

/// Unix seconds.
pub type Time = u64;

/// A folder the library scans. The list's order is the user's preference order for choosing
/// which copy of a duplicated face is preferred.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FolderEntry {
    /// The entry's identity.
    pub id: MarkId,
    /// The folder.
    pub path: PathBuf,
    /// When the user added it.
    pub added: Time,
}

impl Default for FolderEntry {
    fn default() -> Self {
        Self { id: MarkId(0), path: PathBuf::new(), added: 0 }
    }
}

/// A named group of faces with a color from the theme's palette.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Collection {
    /// The entry's identity.
    pub id: MarkId,
    /// The name the user gave it.
    pub name: String,
    /// An index into the theme's palette, so every theme picks its own color. The file can hold a
    /// number past [`PALETTE`]; take the remainder.
    pub colour: u8,
    /// Its faces in order. Stored in [`LibraryData`]'s own `members` list.
    #[serde(skip)]
    pub members: Vec<FaceId>,
    /// When it was made.
    pub created: Time,
    /// When it last changed.
    pub modified: Time,
}

impl Default for Collection {
    fn default() -> Self {
        Self { id: MarkId(0), name: String::new(), colour: 0, members: Vec::new(), created: 0, modified: 0 }
    }
}

/// A named label on faces.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tag {
    /// The entry's identity.
    pub id: MarkId,
    /// The name the user gave it.
    pub name: String,
    /// An index into the theme's palette, as a collection's color is. A tag stored without one is
    /// given one when the data is loaded.
    #[serde(default = "no_colour")]
    pub colour: u8,
    /// Its faces in order. Stored in [`LibraryData`]'s own `members` list.
    #[serde(skip)]
    pub members: Vec<FaceId>,
    /// When it was made.
    pub created: Time,
    /// When it last changed.
    pub modified: Time,
}

/// The colors a collection or tag can have: the theme's categorical series.
pub const PALETTE: u8 = 8;

/// What a tag's `colour` reads as when its file has none.
const NO_COLOUR: u8 = u8::MAX;

fn no_colour() -> u8 {
    NO_COLOUR
}

impl Default for Tag {
    fn default() -> Self {
        Self { id: MarkId(0), name: String::new(), colour: 0, members: Vec::new(), created: 0, modified: 0 }
    }
}

/// What a smart-filter rule looks at. A name this build doesn't know reads as `Other` with the
/// name as written, which matches nothing and is written back unchanged.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
#[non_exhaustive]
pub enum Field {
    /// The family's name.
    Name,
    /// The designer.
    Designer,
    /// The foundry.
    Foundry,
    /// The kind of design (serif, sans serif, ...).
    Class,
    /// A tag the library gave the face itself.
    AutoTag,
    /// A tag of the user's.
    Tag,
    /// A collection.
    Collection,
    /// A library folder.
    Folder,
    /// Any script the family covers, by ISO 15924 code.
    Script,
    /// The file format.
    Format,
    /// Whether the font is variable.
    Variable,
    /// Whether the user marked it as a favorite.
    Favourite,
    /// How many styles the family has.
    Styles,
    /// When the library first saw it.
    Added,
    /// Whether it is active.
    Activation,
    /// The family's category.
    Category,
    /// The family's main script, by ISO 15924 code. [`Field::Script`] is any script it covers.
    PrimaryScript,
    /// The step of the family's weight.
    Weight,
    /// The step of the family's width.
    Width,
    /// The step of the family's x-height.
    XHeight,
    /// The step of the family's contrast.
    Contrast,
    /// A name this build doesn't know.
    Other(String),
}

/// How a rule compares. `Before` and `After` apply to `Added` and to `Styles` counts. A name this
/// build doesn't know reads as `Other`, as [`Field`] does.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
#[non_exhaustive]
pub enum Op {
    /// Equal to the value.
    #[default]
    Is,
    /// Not equal to the value.
    IsNot,
    /// Has the value in it.
    Contains,
    /// Doesn't have the value in it.
    NotContains,
    /// Earlier, or fewer, than the value.
    Before,
    /// Later, or more, than the value.
    After,
    /// A name this build doesn't know.
    Other(String),
}

/// The names the file uses for the known variants of a rule's field or comparison.
macro_rules! named {
    ($ty:ident { $($variant:ident = $name:literal,)* }) => {
        impl $ty {
            /// The name the file uses.
            pub fn name(&self) -> &str {
                match self {
                    $($ty::$variant => $name,)*
                    $ty::Other(name) => name,
                }
            }
        }

        impl From<String> for $ty {
            fn from(name: String) -> Self {
                match name.as_str() {
                    $($name => $ty::$variant,)*
                    _ => $ty::Other(name),
                }
            }
        }

        impl From<$ty> for String {
            fn from(value: $ty) -> String {
                match value {
                    $ty::Other(name) => name,
                    known => known.name().to_owned(),
                }
            }
        }
    };
}

named!(Field {
    Name = "name",
    Designer = "designer",
    Foundry = "foundry",
    Class = "class",
    AutoTag = "auto-tag",
    Tag = "tag",
    Collection = "collection",
    Folder = "folder",
    Script = "script",
    Format = "format",
    Variable = "variable",
    Favourite = "favourite",
    Styles = "styles",
    Added = "added",
    Activation = "activation",
    Category = "category",
    PrimaryScript = "primary-script",
    Weight = "weight",
    Width = "width",
    XHeight = "x-height",
    Contrast = "contrast",
});

named!(Op {
    Is = "is",
    IsNot = "is-not",
    Contains = "contains",
    NotContains = "not-contains",
    Before = "before",
    After = "after",
});

impl Default for Field {
    /// A rule written without a field: one this build doesn't know.
    fn default() -> Self {
        Field::Other(String::new())
    }
}

/// One condition of a smart filter. `value` is text, read by field.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rule {
    /// What the rule looks at.
    pub field: Field,
    /// How it compares.
    pub op: Op,
    /// What it compares with.
    pub value: String,
}

/// A saved query: faces matching all rules, or any rule.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SmartFilter {
    /// The entry's identity.
    pub id: MarkId,
    /// The name the user gave it.
    pub name: String,
    /// True: every rule must match. False: one is enough.
    pub all: bool,
    /// The conditions.
    pub rules: Vec<Rule>,
}

impl Default for SmartFilter {
    fn default() -> Self {
        Self { id: MarkId(0), name: String::new(), all: true, rules: Vec::new() }
    }
}

/// Everything the user keeps about their library. Faces appear only as [`FaceId`]s.
///
/// In `config.toml` the faces of every collection and tag are one `members` list of
/// `"<mark id>/<face id>"` entries, so two instances that add faces to the same collection
/// merge face by face.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "Stored", into = "Stored")]
pub struct LibraryData {
    /// The folders the library scans, in the user's order.
    pub folders: Vec<FolderEntry>,
    /// The user's collections.
    pub collections: Vec<Collection>,
    /// The user's tags.
    pub tags: Vec<Tag>,
    /// The faces marked as favorites.
    pub favourites: Vec<FaceId>,
    /// The user's saved queries.
    pub smart_filters: Vec<SmartFilter>,
}

/// [`LibraryData`] as `config.toml` holds it.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Stored {
    folders: Vec<FolderEntry>,
    collections: Vec<Collection>,
    tags: Vec<Tag>,
    favourites: Vec<FaceId>,
    smart_filters: Vec<SmartFilter>,
    /// Each collection's faces in order, then each tag's.
    members: Vec<Member>,
}

/// One face of one collection or tag.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Member {
    mark: MarkId,
    face: FaceId,
}

impl fmt::Display for Member {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.mark, self.face)
    }
}

impl Serialize for Member {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Member {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = <std::borrow::Cow<'de, str>>::deserialize(deserializer)?;
        let (mark, face) = text.split_once('/').ok_or_else(|| serde::de::Error::custom("a member is \"<mark id>/<face id>\""))?;
        Ok(Member { mark: mark.parse().map_err(serde::de::Error::custom)?, face: face.parse().map_err(serde::de::Error::custom)? })
    }
}

impl From<Stored> for LibraryData {
    fn from(stored: Stored) -> Self {
        let Stored { folders, mut collections, mut tags, favourites, smart_filters, members } = stored;
        // The faces of each id, each face once. The file can hold hundreds of thousands, so neither
        // the entry nor the repeat is searched for in a list.
        let mut seen = HashSet::with_capacity(members.len());
        let mut faces: HashMap<MarkId, Vec<FaceId>> = HashMap::new();
        for member in members {
            if seen.insert(member) {
                faces.entry(member.mark).or_default().push(member.face);
            }
        }
        // The first entry with an id takes its faces, collections before tags. Those of a
        // collection or tag that is gone (another instance deleted it) are dropped.
        let lists = collections.iter_mut().map(|c| (c.id, &mut c.members)).chain(tags.iter_mut().map(|t| (t.id, &mut t.members)));
        for (id, list) in lists {
            if let Some(faces) = faces.remove(&id) {
                *list = faces;
            }
        }
        // A tag from before tags had colors gets the color of its place once, so deleting a tag
        // before it doesn't change the colors of those after it.
        for (at, tag) in tags.iter_mut().enumerate() {
            if tag.colour == NO_COLOUR {
                tag.colour = (at % usize::from(PALETTE)) as u8;
            }
        }
        LibraryData { folders, collections, tags, favourites, smart_filters }
    }
}

impl From<LibraryData> for Stored {
    fn from(data: LibraryData) -> Self {
        let members = data
            .collections
            .iter()
            .map(|c| (c.id, &c.members))
            .chain(data.tags.iter().map(|t| (t.id, &t.members)))
            .flat_map(|(mark, faces)| faces.iter().map(move |&face| Member { mark, face }))
            .collect();
        let LibraryData { folders, collections, tags, favourites, smart_filters } = data;
        Stored { folders, collections, tags, favourites, smart_filters, members }
    }
}

impl Settings for LibraryData {
    const APP_ID: &'static str = LIBRARY_ID;
    const SCHEMA_VERSION: u32 = 1;

    fn merge_rule(path: &[&str]) -> MergeRule {
        match path {
            ["folders" | "collections" | "tags" | "smart_filters"] => {
                MergeRule::Entries { key: |v| v.as_inline_table()?.get("id")?.as_str().map(str::to_owned) }
            }
            ["favourites" | "members"] => MergeRule::Entries { key: |v| v.as_str().map(str::to_owned) },
            _ => MergeRule::ByKey,
        }
    }
}
