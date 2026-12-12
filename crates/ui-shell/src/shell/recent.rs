//! The start screen's data: recent files, templates, the view and sort the recent files show in, and the sort.

use craft_behavior::IconId;
use craft_i18n::Collator;
use std::cmp::Ordering;
use std::path::PathBuf;

/// The key a start screen's thumbnail has. The screen asks `Thumbnails::state` for the key at the painted cell, and
/// the app's `ThumbSource` answers its revision and renders the picture.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ThumbKey {
    /// The thumbnail of the recent file at this path.
    Recent(PathBuf),
    /// The preview of the template with this id.
    Template(String),
}

/// A recent file as the start screen lists it. The app keeps the list and passes it every pass.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct RecentFile {
    /// The file's full path; also the identity of the entry.
    pub path: PathBuf,
    /// The name shown: the file name without its folder.
    pub name: String,
    /// Last opened, in seconds since the Unix epoch, for sorting and the age line.
    pub opened: Option<i64>,
    /// Created, in seconds since the Unix epoch, for sorting by Created.
    pub created: Option<i64>,
    /// A note the app gives ("12 pages · 2.4 MB"), shown in place of the age line. The table of `RecentRows::Columns`
    /// has no age line and does not show it.
    pub note: Option<String>,
    /// The glyph of the file's kind on its row (FilmCraft's project glyph); the generic file glyph without it.
    pub icon: Option<IconId>,
    /// The file's format as the app names it ("TIFF"), for the Type column of `RecentRows::Columns`. Without it the
    /// column shows the extension in capitals.
    pub kind: Option<String>,
    /// The file's size in bytes, for the Size column of `RecentRows::Columns`.
    pub size: Option<u64>,
}

impl RecentFile {
    /// A recent file at `path` shown as `name`, with no dates.
    pub fn new(path: impl Into<PathBuf>, name: impl Into<String>) -> Self {
        RecentFile { path: path.into(), name: name.into(), opened: None, created: None, note: None, icon: None, kind: None, size: None }
    }

    /// This file's format as the app names it ("TIFF"), translated by the app.
    #[must_use]
    pub fn kind(mut self, kind: impl Into<String>) -> Self {
        self.kind = Some(kind.into());
        self
    }

    /// This file `size` bytes long.
    #[must_use]
    pub fn size(mut self, size: u64) -> Self {
        self.size = Some(size);
        self
    }

    /// The name without its extension, and the extension in capitals: "Poster" and "PSD" for "Poster.psd". A name
    /// with no extension, or one that is only an extension (".profile"), is all name. The text after the last dot is an
    /// extension when it is at most 16 ASCII letters and digits with a letter among them, so "Dr. Smith notes" and
    /// "Mockup v2.1" are all name.
    pub fn name_and_extension(&self) -> (&str, Option<String>) {
        match self.name.rsplit_once('.') {
            Some((stem, extension)) if !stem.is_empty() && is_extension(extension) => (stem, Some(extension.to_uppercase())),
            _ => (self.name.as_str(), None),
        }
    }

    /// This file last opened at `opened`, in seconds since the Unix epoch.
    #[must_use]
    pub fn opened(mut self, opened: i64) -> Self {
        self.opened = Some(opened);
        self
    }

    /// This file created at `created`, in seconds since the Unix epoch.
    #[must_use]
    pub fn created(mut self, created: i64) -> Self {
        self.created = Some(created);
        self
    }

    /// This file's row shows `icon`, the glyph of its kind, in place of the generic file glyph.
    #[must_use]
    pub fn icon(mut self, icon: IconId) -> Self {
        self.icon = Some(icon);
        self
    }

    /// This file with `note` shown in place of its age line.
    #[must_use]
    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }
}

/// Whether `tail`, the text after a name's last dot, reads as a file extension.
fn is_extension(tail: &str) -> bool {
    tail.len() <= 16 && tail.bytes().all(|byte| byte.is_ascii_alphanumeric()) && tail.bytes().any(|byte| byte.is_ascii_alphabetic())
}

/// A template card: a named document size or starter file.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Template {
    /// The app's identifier, returned in [`StartAction::UseTemplate`](super::StartAction::UseTemplate).
    pub id: String,
    /// The card's name, translated by the app.
    pub name: String,
    /// The line under the name: "1920 × 1080 px".
    pub detail: String,
    /// The width and height of the page the template makes, in any one unit: its card shows the page
    /// (`Tile::page`), as New Document's presets do, in place of the template's thumbnail.
    pub page: Option<(f64, f64)>,
    /// What the template makes, shown as its card's tooltip and part of its accessible name. Empty for none.
    pub description: String,
}

impl Template {
    /// A template `id` named `name`, with `detail` under the name.
    pub fn new(id: impl Into<String>, name: impl Into<String>, detail: impl Into<String>) -> Self {
        Template { id: id.into(), name: name.into(), detail: detail.into(), page: None, description: String::new() }
    }

    /// This template's card carries `text` as its description: a tooltip and part of its accessible name.
    #[must_use]
    pub fn description(mut self, text: impl Into<String>) -> Self {
        self.description = text.into();
        self
    }

    /// This template makes a `width` by `height` page, which its card shows.
    #[must_use]
    pub fn page(mut self, width: f64, height: f64) -> Self {
        self.page = Some((width, height));
        self
    }
}

/// How the recent files show. Saved as `"grid"` or `"list"`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum RecentView {
    /// Cards with thumbnails, as many columns as fit.
    #[default]
    Grid,
    /// One row per file, drawn as [`RecentRows`](super::RecentRows) says.
    List,
}

/// The recent files' order. Saved as `"opened"`, `"name"` or `"created"`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum RecentSort {
    /// Most recently opened first.
    #[default]
    Opened,
    /// By file name, runs of digits by value.
    Name,
    /// Most recently created first.
    Created,
}

/// Newest first; an entry with no date comes after every dated one.
fn newest_first(a: Option<i64>, b: Option<i64>) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => b.cmp(&a),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

/// The recent files in `sort` order. Opened and Created put the newest first; Name follows `collator`, with a path
/// breaking ties so the order does not depend on the input's.
pub fn sort_recent(files: &mut [RecentFile], sort: RecentSort, collator: &Collator) {
    match sort {
        RecentSort::Opened => files.sort_by(|a, b| newest_first(a.opened, b.opened)),
        RecentSort::Created => files.sort_by(|a, b| newest_first(a.created, b.created)),
        RecentSort::Name => files.sort_by(|a, b| collator.compare(&a.name, &b.name).then_with(|| a.path.cmp(&b.path))),
    }
}

/// Name order for a view that shows each name without its extension (`RecentRows::Columns`, a grid with
/// `recent_type_badges`): by that name as `collator` orders it, then by the extension, then by the path.
pub(super) fn sort_by_shown_name(files: &mut [RecentFile], collator: &Collator) {
    files.sort_by(|a, b| {
        let ((a_name, a_extension), (b_name, b_extension)) = (a.name_and_extension(), b.name_and_extension());
        collator
            .compare(a_name, b_name)
            .then_with(|| collator.compare(&a_extension.unwrap_or_default(), &b_extension.unwrap_or_default()))
            .then_with(|| a.path.cmp(&b.path))
    });
}
