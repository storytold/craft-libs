//! The tile grid family: the `Tile` item of a tile grid and the `ThumbnailSlider` that sizes the tiles.
//!
//! The data types of a tile (badges, status, marks, the caption's place) live here; `TileGrid` shows tiles in
//! rows and columns and reads the tile size from the value a `ThumbnailSlider` edits.

mod fit;
pub(crate) mod grid;
mod headers;
mod layout;
pub(crate) mod slider;
#[cfg(feature = "suite")]
pub(crate) mod stories;
pub(crate) mod tile;
mod words;

use crate::runtime::env::Label;
use craft_behavior::IconId;
use craft_theme::Variant;
use craft_theme::variant::{Emphasis, Tone};
use std::sync::Arc;

pub use fit::fit_columns;
pub use grid::{ColumnRule, GridEvent, GridZoom, GroupHeads, RatingKeys, TileGrid, TileGridOutput, TileGridStyle, card_picture_side};
pub use layout::{Around, ArrangeSpacing, GridLayout, HeaderScroll, TailRow, TileArrangement, TileGroup, TileRow, Tiling, arrange, aspects_of};
pub use slider::{ThumbnailSlider, ThumbnailSliderStyle, TileZoom, ZoomStep};
pub use tile::{BadgeLook, CardMark, GlyphLayout, PictureEdge, StackLook, Tile, TileActionPlace, TileOutput, TilePartEvent, TileStyle};
pub use words::TileWords;

/// Where a tile's caption goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CaptionPlace {
    /// Under the picture.
    #[default]
    Below,
    /// Under the picture on one line (a media bin's clip cards): the colour label's swatch and the name at the reading
    /// start, the detail at the reading end. The name gives way to the detail and is cut at its end. The label shows
    /// as the swatch, not on the badge bar.
    BelowInline,
    /// Under the picture, centred on up to two lines: a long name wraps before it is cut. The band keeps room for
    /// both lines on every tile, so the tiles of a row stay one height (DeckCraft's New page).
    BelowWrapped,
    /// In a column at the picture's reading start, top aligned: the name, crossed by a slash on a hidden tile, and
    /// the tile's marks under it, one per line. The tile is that much wider than its picture.
    Start,
    /// No caption: the picture takes the whole tile.
    None,
}

/// The type of the name under the picture of a tile that is not a card (a card's name follows its [`CardText`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CaptionType {
    /// Small print in the muted ink: a grid of many pictures, where the name only labels the picture.
    #[default]
    Small,
    /// Body text in the normal ink: a page of a few large choices, each named in reading size (DeckCraft's New and
    /// Home pages).
    Body,
}

impl CaptionType {
    /// The type role of the name.
    pub(crate) fn role(self) -> craft_theme::TypeRole {
        match self {
            CaptionType::Small => craft_theme::TypeRole::Caption,
            CaptionType::Body => craft_theme::TypeRole::Body,
        }
    }
}

/// How a framed card (`TileGrid::card`) sets its name and detail.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CardText {
    /// For cards of files (the start screen's recent documents): a strong name and the detail under it, both at the
    /// reading start.
    #[default]
    File,
    /// For cards of presets (New Document): the body type's name and the detail under it, both centred.
    Preset,
    /// For cards of a library whose pictures show what its items hold (graphics templates): the body type's name and
    /// the detail under it, both at the reading start.
    Library,
    /// For cards of presets whose name stands out (`PresetCardLook::OutlineStrong`): a strong name and the detail under
    /// it, both centred.
    PresetStrong,
    /// For cards of page presets (`Tile::page`: VectorCraft's New Document and start page): a strong name on up to two
    /// lines and the detail right under it, all centred, on a flat card: no fill of its own at rest, the hover fill
    /// under the pointer, and the hover fill with an accent edge while selected.
    Page,
    /// `Page`'s name, detail, hover fill and selection edge on a resting tile: at rest the card lays a light veil of
    /// `surface.scrim` over the surface under it.
    PageTile,
    /// For cards of sources to start from (FilmCraft's Import page): the tile's icon in the accent at the picture's top
    /// corner at the reading start, a large thumbnail's size (no taller than the picture), with no well under it and the
    /// rest of a taller picture left open; a strong name and the detail under it, both at the reading start; a flat card
    /// as `Page`'s: no fill of its own at rest, the hover fill under the pointer. The card stands its picture and
    /// caption the roomy padding (`space.pad.roomy`) in from its edges, a large target that reads as a card when lit.
    Source,
}

impl CardText {
    /// The type role of the name.
    pub(super) fn name_role(self) -> craft_theme::TypeRole {
        match self {
            CardText::File | CardText::PresetStrong | CardText::Page | CardText::PageTile | CardText::Source => craft_theme::TypeRole::BodyStrong,
            CardText::Preset | CardText::Library => craft_theme::TypeRole::Body,
        }
    }

    /// Whether the name and detail are centred in the card.
    pub(super) fn centred(self) -> bool {
        matches!(self, CardText::Preset | CardText::PresetStrong | CardText::Page | CardText::PageTile)
    }

    /// The lines the card keeps for the name.
    pub(super) fn name_lines(self) -> u8 {
        if self.page() { 2 } else { 1 }
    }

    /// Whether the card is a page card (`Page` or `PageTile`).
    pub(super) fn page(self) -> bool {
        matches!(self, CardText::Page | CardText::PageTile)
    }

    /// Whether the card is flat, with no fill of its own at rest and the hover fill under the pointer: a page card or a
    /// source card.
    pub(super) fn flat(self) -> bool {
        self.page() || self == CardText::Source
    }
}

/// A pick or reject flag.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TileFlag {
    /// Picked.
    Picked,
    /// Rejected.
    Rejected,
}

/// What a corner badge shows.
#[derive(Clone, Debug, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum BadgeKind {
    /// A glyph on a neutral pill.
    Glyph(IconId),
    /// A short text in the badge's tone ("Duplicate", "1/3").
    Text(Label),
}

/// A corner of the picture, logical: Start and End swap in a right-to-left interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum BadgeSlot {
    /// The reading start's top corner.
    StartTop,
    /// The reading end's top corner.
    EndTop,
    /// The reading start's bottom corner, above the badge bar when it shows.
    StartBottom,
    /// The reading end's bottom corner.
    EndBottom,
}

/// A corner badge. Badges of one slot stack toward the middle of the picture and never lie over the check box.
#[derive(Clone, Debug, crate::contract::MemoProps)]
#[non_exhaustive]
pub struct TileBadge {
    /// The corner.
    pub slot: BadgeSlot,
    /// What the badge shows.
    pub kind: BadgeKind,
    /// The tone of a text badge; a glyph badge in a tone other than the neutral one draws its glyph in that tone's ink
    /// (a media bin's light accent glyphs).
    pub tone: Tone,
    /// The tooltip, also a part of the tile's accessible name.
    pub tip: Option<Label>,
    /// The part the badge is keyed as under the tile's key (`<tile>.<part>`), for automation.
    pub part: Option<Arc<str>>,
    /// The outline of a text badge.
    pub shape: crate::display::BadgeShape,
    /// How a text badge fills in its tone: solid unless set.
    pub emphasis: Emphasis,
}

impl TileBadge {
    /// A badge of `kind` in `slot`, in `tone`, with the tooltip `tip`.
    pub fn new(slot: BadgeSlot, kind: BadgeKind, tone: Tone, tip: Option<Label>) -> Self {
        TileBadge { slot, kind, tone, tip, part: None, shape: crate::display::BadgeShape::Pill, emphasis: Emphasis::Solid }
    }

    /// How a text badge fills in its tone: `Emphasis::Filled` with `Tone::Neutral` is a control tile's fill under
    /// the normal ink (FilmCraft's grey proxy tag), in place of the solid tone fill.
    #[must_use]
    pub fn emphasis(mut self, emphasis: Emphasis) -> Self {
        self.emphasis = emphasis;
        self
    }

    /// The variant a text badge is drawn in: its emphasis in its tone.
    pub fn variant(&self) -> Variant {
        Variant::look(self.emphasis, self.tone)
    }

    /// The outline of a text badge: a pill unless set.
    #[must_use]
    pub fn shape(mut self, shape: crate::display::BadgeShape) -> Self {
        self.shape = shape;
        self
    }

    /// Keys the badge `<tile>.<part>` under its tile's key, for automation.
    #[must_use]
    pub fn keyed(mut self, part: impl Into<Arc<str>>) -> Self {
        self.part = Some(part.into());
        self
    }
}

/// A glyph under a caption at the reading start (an animation star on a slide).
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct TileMark {
    /// The glyph.
    pub icon: IconId,
    /// Its tooltip, also a part of the tile's accessible name.
    pub tip: Label,
}

impl TileMark {
    /// A mark showing `icon` with the tooltip `tip`.
    pub fn new(icon: IconId, tip: impl Into<Label>) -> Self {
        TileMark { icon, tip: tip.into() }
    }
}

/// A tile's file status.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub enum TileStatus {
    /// Nothing to say.
    #[default]
    Normal,
    /// The media is offline: a band along the picture's bottom with the text, or the word "Offline" for `None`, and
    /// the name in the failure colour.
    Offline(Option<Label>),
    /// The file can't be read: a failure badge.
    Unreadable,
    /// The picture failed: a failure badge; the thumbnail painter shows the failure.
    Failed,
    /// The file is still being read: the busy mark over the picture area, and "Loading" in the accessible name.
    Loading,
}

/// When the badge bar (rating, flag, colour dot) shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub enum BadgeVisibility {
    /// While the pointer is over the tile, while it is selected, or when a rating, flag or label is set.
    #[default]
    Auto,
    /// Always.
    Always,
    /// Never. Corner badges still show.
    Never,
}
