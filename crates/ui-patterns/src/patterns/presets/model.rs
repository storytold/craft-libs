//! The data the host supplies to a preset browser: its flat display list of groups and items, the shape of a
//! cell, and what the thumbnail painter is told.

mod apply;
mod library;

pub use library::{GroupPath, PresetChange, PresetError, PresetGroup, PresetId, PresetItem, PresetKey, PresetLibrary, PresetNames};

use crate::contract::{MemoKey, MemoProps};
use crate::list::ThumbAspect;
use crate::primitives::{FacePaint, IconSpec};
use crate::tile_grid::TileBadge;
use craft_behavior::IconId;
use std::fmt;
use std::sync::Arc;

/// The shape of a grid cell's thumbnail.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum CellShape {
    /// As wide as high.
    #[default]
    Square,
    /// `wide` parts of width to `high` parts of height: 32:18 for gradients.
    #[non_exhaustive]
    Ratio {
        /// Parts of width.
        wide: u16,
        /// Parts of height.
        high: u16,
    },
}

impl CellShape {
    /// A thumbnail `wide` parts wide to `high` parts high.
    pub const fn ratio(wide: u16, high: u16) -> Self {
        CellShape::Ratio { wide, high }
    }

    /// The thumbnail's aspect.
    pub fn aspect(self) -> ThumbAspect {
        match self {
            CellShape::Square => ThumbAspect::SQUARE,
            CellShape::Ratio { wide, high } => ThumbAspect::new(wide, high),
        }
    }
}

/// How large the grid view's tiles are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum PresetTiles {
    /// Thumbnails at the browser's zoom, with captions when the rows have them, under control-high group headers: a
    /// library panel.
    #[default]
    Thumbnails,
    /// Framed cards at the card thumbnail and the browser's zoom, each name (in the body type) and caption under its
    /// picture at the reading start (`CardText::Library`): a library whose pictures show what the presets hold
    /// (graphics templates).
    Cards,
    /// Small bare chips, as a palette in a popover shows them: each picture a small thumbnail on its short edge, no
    /// captions (the name stays the tooltip and the accessible name), group headers a text row high, and no zoom.
    Chips,
}

/// How the list view shows its rows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum PresetListStyle {
    /// Size list thumbnails from the browser zoom, under folder rows that open and close: a library panel.
    #[default]
    Zoom,
    /// Show names without thumbnail slots.
    TextOnly,
    /// Keep thumbnails and set the list row height in whole points.
    /// The existing thumbnail size limits clamp the height.
    ThumbnailRows(u16),
    /// The presets' names alone, with no room for a thumbnail, each group always open under its title in the caption
    /// role and the muted ink, which takes no focus: a list of settings presets with no pictures (an export preset
    /// menu).
    Names,
}

/// What the thumbnail painter is told about the cell it paints.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct ThumbInfo<'a, K> {
    /// The preset's key.
    pub key: &'a K,
    /// Whether the preset is the selected one.
    pub selected: bool,
    /// Whether the pointer is over the cell.
    pub hovered: bool,
}

impl<'a, K> ThumbInfo<'a, K> {
    /// The facts about the cell of `key`.
    pub const fn new(key: &'a K, selected: bool, hovered: bool) -> Self {
        ThumbInfo { key, selected, hovered }
    }
}

/// A second band of a list row, in list view only: the brush's stroke preview.
#[derive(Clone)]
#[non_exhaustive]
pub struct Preview {
    /// Width over height of the band.
    pub aspect: ThumbAspect,
    /// Paints the band into the rect, clipped to it.
    pub paint: FacePaint,
}

impl fmt::Debug for Preview {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Preview").field("aspect", &self.aspect).finish_non_exhaustive()
    }
}

/// Whether a row is a group (or a folder inside one) or a preset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PresetKind {
    /// A group or folder: a header row with children.
    Group,
    /// A preset: a thumbnail cell or list row.
    Item,
}

/// One entry of the host's flat display list: a group (or folder) or a preset. `K` is one type for both, so a
/// canvas that takes drops matches the variant it wants.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct PresetRow<K> {
    /// The key events name the row by.
    pub key: K,
    /// The name, shown on a header and in a list row, and read by a screen reader.
    pub label: String,
    /// The nesting level: 0 at the top. A row is inside the nearest row above it of lower depth.
    pub depth: usize,
    /// Group or item.
    pub kind: PresetKind,
    /// The number shown at the trailing end of a header.
    pub count: Option<usize>,
    /// A short text under a grid thumbnail and as the detail line of a list row.
    pub caption: Option<String>,
    /// An icon shown instead of a thumbnail.
    pub icon: Option<IconId>,
    /// The stroke preview band of a list row.
    pub preview: Option<Preview>,
    /// Drawn faded.
    pub dimmed: bool,
    /// A tooltip other than the label.
    pub tooltip: Option<String>,
    /// The name a screen reader reads, instead of the label (and caption): the label stays what a rename starts from.
    pub accessible_name: Option<String>,
    /// List view: icons after the label at the row's end, each with its accessible name; the grid ignores them.
    pub trailing: Vec<(IconSpec<'static>, String)>,
    /// The name the browser's Find also matches, beside the label: a library item's stored name beside its shown,
    /// translated name.
    pub search_name: Option<String>,
    /// Corner badges on a grid tile; the list shows them as glyph or text trailing marks.
    pub badges: Vec<TileBadge>,
    /// Extra texts the browser's search matches, never shown.
    pub keywords: Vec<String>,
    /// List view: the row's state in the mark column; `None` when the row has no mark.
    pub mark: Option<bool>,
    /// List view: a muted trailing text; the grid ignores it.
    pub tag: Option<String>,
    /// The row's script name: the browser writes it as the list row's automation key; a row without one has no key.
    pub automation_key: Option<Arc<str>>,
}

/// What the row menu of a browser or picker shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum PresetRowMenu {
    /// Rename, Move to, Delete, a divider, then the host's `row_items` and its `row_body`. The divider and the host's
    /// rows show only when one of those rows is an item or a `row_body` is set.
    #[default]
    Standard,
    /// Only the host's `row_items` and `row_body`. A row whose host rows hold no item (none, or only separators and
    /// headings) and that has no `row_body` opens no menu.
    Host,
    /// No row menu.
    Off,
}

/// By everything a row shows or is found by: its key, name, depth, kind, count, caption, icon, picture (by its key
/// and aspect), faded look, tooltip, accessible name, search name, keywords, mark, tag, automation key, trailing icons
/// and badges.
impl<K: MemoProps> MemoProps for PresetRow<K> {
    fn key(&self, key: &mut MemoKey) {
        self.key.key(key);
        self.label.key(key);
        self.depth.key(key);
        (self.kind == PresetKind::Item).key(key);
        self.count.key(key);
        self.caption.key(key);
        self.icon.key(key);
        self.preview.as_ref().map(|preview| (preview.paint.key(), preview.aspect)).key(key);
        self.dimmed.key(key);
        self.tooltip.key(key);
        self.accessible_name.key(key);
        self.search_name.key(key);
        self.keywords.key(key);
        self.mark.key(key);
        self.tag.key(key);
        self.automation_key.as_deref().key(key);
        self.trailing.len().key(key);
        for (icon, name) in &self.trailing {
            icon.key(key);
            name.key(key);
        }
        self.badges.len().key(key);
        for badge in &self.badges {
            badge.key(key);
        }
    }
}

impl<K> PresetRow<K> {
    fn new(key: K, label: impl Into<String>, depth: usize, kind: PresetKind) -> Self {
        Self {
            key,
            label: label.into(),
            depth,
            kind,
            count: None,
            caption: None,
            icon: None,
            preview: None,
            dimmed: false,
            tooltip: None,
            accessible_name: None,
            trailing: Vec::new(),
            search_name: None,
            badges: Vec::new(),
            keywords: Vec::new(),
            mark: None,
            tag: None,
            automation_key: None,
        }
    }

    /// Adds a corner badge: on a grid tile, and as a glyph or text trailing mark in the list.
    #[must_use]
    pub fn badge(mut self, badge: TileBadge) -> Self {
        self.badges.push(badge);
        self
    }

    /// A group or folder at `depth`.
    pub fn group(key: K, label: impl Into<String>, depth: usize) -> Self {
        Self::new(key, label, depth, PresetKind::Group)
    }

    /// A preset at `depth`.
    pub fn item(key: K, label: impl Into<String>, depth: usize) -> Self {
        Self::new(key, label, depth, PresetKind::Item)
    }

    /// Shows `count` at the trailing end of the header.
    #[must_use]
    pub fn count(mut self, count: usize) -> Self {
        self.count = Some(count);
        self
    }

    /// Shows `caption` under the thumbnail.
    #[must_use]
    pub fn caption(mut self, caption: impl Into<String>) -> Self {
        self.caption = Some(caption.into());
        self
    }

    /// Shows `icon` instead of a thumbnail.
    #[must_use]
    pub fn icon(mut self, icon: IconId) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Adds a band of `aspect` in list view, painted by `face`, which the host keys by the picture's identity.
    #[must_use]
    pub fn preview_face(mut self, aspect: ThumbAspect, face: FacePaint) -> Self {
        self.preview = Some(Preview { aspect, paint: face });
        self
    }

    /// Draws the row faded.
    #[must_use]
    pub fn dimmed(mut self, dimmed: bool) -> Self {
        self.dimmed = dimmed;
        self
    }

    /// Sets the tooltip, instead of the label.
    #[must_use]
    pub fn tooltip(mut self, text: impl Into<String>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    /// Sets the name a screen reader reads, instead of the label.
    #[must_use]
    pub fn accessible_name(mut self, name: impl Into<String>) -> Self {
        self.accessible_name = Some(name.into());
        self
    }

    /// Adds texts the browser's search matches besides the label; they are never shown.
    #[must_use]
    pub fn keywords<S: Into<String>>(mut self, words: impl IntoIterator<Item = S>) -> Self {
        self.keywords = words.into_iter().map(Into::into).collect();
        self
    }

    /// Sets the row's state in the list view's mark column.
    #[must_use]
    pub fn mark(mut self, on: bool) -> Self {
        self.mark = Some(on);
        self
    }

    /// Sets a muted trailing text shown in list view.
    #[must_use]
    pub fn tag(mut self, tag: impl Into<String>) -> Self {
        self.tag = Some(tag.into());
        self
    }

    /// Sets the row's script name, which the browser gives the list row as its automation key.
    #[must_use]
    pub fn automation_key(mut self, key: impl Into<Arc<str>>) -> Self {
        self.automation_key = Some(key.into());
        self
    }

    /// This row under another `key`, with everything else kept: a host that shows the same preset more than once (a
    /// recent row's entries) keys each place on its own.
    pub fn with_key<J>(self, key: J) -> PresetRow<J> {
        PresetRow {
            key,
            label: self.label,
            depth: self.depth,
            kind: self.kind,
            count: self.count,
            caption: self.caption,
            icon: self.icon,
            preview: self.preview,
            dimmed: self.dimmed,
            tooltip: self.tooltip,
            accessible_name: self.accessible_name,
            trailing: self.trailing,
            search_name: self.search_name,
            badges: self.badges,
            keywords: self.keywords,
            mark: self.mark,
            tag: self.tag,
            automation_key: self.automation_key,
        }
    }

    /// Whether the row is a group or folder.
    pub fn is_group(&self) -> bool {
        self.kind == PresetKind::Group
    }
}

/// Whether any row has a caption, so that every grid cell makes room for one line.
pub fn has_captions<K>(rows: &[PresetRow<K>]) -> bool {
    rows.iter().any(|r| !r.is_group() && r.caption.is_some())
}

/// Whether a row's children are in the list after it: the rows below it that are deeper.
pub fn children_end<K>(rows: &[PresetRow<K>], at: usize) -> usize {
    let depth = rows.get(at).map_or(0, |r| r.depth);
    rows.iter().skip(at + 1).position(|r| r.depth <= depth).map_or(rows.len(), |n| at + 1 + n)
}

/// How many levels of groups the subtree at `at` has below its own row (0 for a group with no folder inside).
fn group_levels_below<K>(rows: &[PresetRow<K>], at: usize) -> usize {
    let base = rows.get(at).map_or(0, |r| r.depth);
    rows[at + 1..children_end(rows, at)].iter().filter(|r| r.is_group()).map(|r| r.depth - base).max().unwrap_or(0)
}

/// Whether the group at `dragged` may nest into the group at `target` when no group may sit deeper than `max_nest`
/// (0 lets no group into another), counting the folders the dragged group carries. Nothing nests into itself or its
/// own folders.
pub fn nest_allowed<K>(rows: &[PresetRow<K>], dragged: usize, target: usize, max_nest: usize) -> bool {
    let (Some(from), Some(into)) = (rows.get(dragged), rows.get(target)) else {
        return false;
    };
    if !from.is_group() || !into.is_group() || (dragged..children_end(rows, dragged)).contains(&target) {
        return false;
    }
    into.depth + 1 + group_levels_below(rows, dragged) <= max_nest
}
