//! `Tile`: the item of a tile grid: a picture, a caption, corner badges, a badge bar with the rating, a flag and a
//! colour label, a check box, a file status and marks.
//!
//! Selection, the lead, hover, the focus ring, the drag ghost and the rename editor belong to the collection that
//! shows the tile; the tile draws the look the item step gives it and reports what its own parts do. The collection
//! sizes a tile as the picture it wants plus [`Tile::around_picture`]. The grid owns where the caption goes and
//! whether the card reserves a detail line, and applies both to its tiles.

use super::layout::Around;
use super::words::TileWords;
use super::{BadgeKind, BadgeSlot, BadgeVisibility, CaptionPlace, CaptionType, CardText, TileBadge, TileFlag, TileMark, TileStatus};
use crate::buttons::IconButton;
use crate::choice::{Checkbox, ChoiceWords, Rating};
use crate::contract::{
    Access, Bind, Common, Component, Cx, DisabledLook, Focus as _, ItemOutput, MeasureCx, Name, NoValue, Outcome, PaintUi, PartsCx, Pointer as _,
    Props as _, Role, Styled as _, WordSetCx as _, style_of,
};
use crate::display::lamp::lamp_face;
use crate::display::{Badge, EmptyFace, Picture, empty_edge, spinner};
use crate::list::{RowThumb, ThumbAspect, ThumbPaint, ToggleState};
use crate::primitives::{ContentPainterCx, DataWidth, HAlign, IconSpec, PaintShape, RectSide, StrokePlace, StrokeWidth, TextRun, Wrap};
use crate::runtime::commands::CommandRef;
use crate::runtime::env::{Label, Units};
use crate::style::{
    ComponentStyle, Corners, DataColor, Flags, FocusLook, IconLook, RuleKind, StyleColor, StyleCx, SurfaceEdge, SurfaceKind, SurfaceLook,
    SurfaceStyle, TextLook, UiTokens, grown,
};
use craft_behavior::{AccessAction, Flow, IconId, Insets, Metrics, Mixed, NavShape, PartKey, PartRef, PressPhase, Proposal, Roving, Sense};
use craft_keymap::Mods;
use craft_theme::variant::{Emphasis, Tone};
use craft_theme::{Opacity, Rgba, Srgba, Stateful, States, TypeRole, TypeTokens, Variant, over};
use egui::{Color32, CornerRadius, Pos2, Rect, Response, Vec2};

/// Stars a rating has.
const STARS: u8 = 5;
/// The share of the scrim's opacity that veils a dimmed, rejected or hidden tile's picture.
const DIM_VEIL: f32 = 0.45;

/// What a tile's own parts report, besides what the collection reads from the pointer.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum TilePartEvent {
    /// A click on the stars or an assistive technology `Increment`, `Decrement`, or `SetValue` request on them.
    /// Reports the rating to set. A rating of 0 clears it, as does clicking the star of the current rating.
    Rate(u8),
    /// A click on the check box, with the modifier keys held.
    #[non_exhaustive]
    Check {
        /// The modifiers held during the click.
        mods: Mods,
    },
    /// The pointer is over the picture: how far across it, from the reading start, 0 to 1.
    Scrub(f32),
    /// An activation of the `i`-th hover action ([`Tile::action`]), counted from 0 in the order added.
    Action(usize),
}

/// Where a tile's hover actions sit.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TileActionPlace {
    /// In the picture's end-top corner.
    #[default]
    Corner,
    /// Below the caption, with the check above the picture and a selection fill across the tile.
    Band,
}

/// How the edge of a picture shows round a tile that is not a card.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PictureEdge {
    /// No edge at rest: a thin muted ring under the pointer and a square accent ring while selected or current.
    #[default]
    Open,
    /// Every picture framed, as a slide or a page lying on the pane: a thin frame line at rest, a thin muted ring under
    /// the pointer, and an accent ring with rounded corners that stands a tight gap off the picture while selected or
    /// current. The ring lies on the pane, not against the picture, so it needs no halo. A dimmed, rejected or hidden
    /// picture fades into the surface under the grid instead of going under the scrim, and the marks keep their faint
    /// ink while the tile is selected.
    Framed,
    /// No edge or ring: the selected tile takes the selection fill across the whole cell, its glyph and name in the
    /// selection's ink, as a picker of bullet or numbering styles shows its choice.
    Fill,
}

/// Where a card shows that it is selected or current.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::contract::MemoProps)]
pub enum CardMark {
    /// The accent ring round the card's picture.
    #[default]
    Picture,
    /// The accent outline round the whole card, picture and caption, with no ring round the picture: a library whose
    /// card is the thing chosen (graphics templates).
    Card,
}

/// How a text glyph sizes its cell.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum GlyphLayout {
    /// A square cell, like an icon.
    #[default]
    Square,
    /// A cell as wide as the text needs, retaining at least the usual icon height and width.
    Wide,
}

/// How a stacked tile shows its stack.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StackLook {
    /// The ×N badge in the end-top corner.
    #[default]
    Badge,
    /// Two offset sheets inside the cell.
    Sheets,
}

/// How a tile draws its glyph badges.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BadgeLook {
    /// Each glyph on a neutral pill a text badge high, the badges of a corner stacked toward the picture's middle.
    #[default]
    Pill,
    /// Each glyph small on the badge bar's plate, the badges of a corner side by side along the picture's edge: a media
    /// bin's kind marks, which leave the picture in view.
    Plate,
}

/// What a tile returns.
#[derive(Debug)]
#[non_exhaustive]
pub struct TileOutput {
    /// The tile's response.
    pub response: Response,
    /// What the tile's parts reported this pass.
    pub event: Option<TilePartEvent>,
    /// Where the caption is drawn: the band under the picture, or the name's line in a start column; `None` for a
    /// tile that shows no caption.
    pub caption: Option<Rect>,
}

impl Outcome for TileOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

impl ItemOutput<TilePartEvent> for TileOutput {
    fn into_event(self) -> Option<TilePartEvent> {
        self.event
    }

    /// A tile without a caption has no label line: its rename field goes over the whole tile.
    fn label_rect(&self) -> Option<Rect> {
        self.caption
    }
}

const CHECK: PartKey = PartKey::new("check");
const RATING: PartKey = PartKey::new("rating");
const PILL: PartKey = PartKey::new("pill");
const MARK: PartKey = PartKey::new("mark");
const PICTURE: PartKey = PartKey::new("picture");
const ACTION: PartKey = PartKey::new("action");
const OFFLINE_BAND: PartKey = PartKey::new("offline_band");
const CAPTION_TIP: PartKey = PartKey::new("caption_tip");

const CHECK_REASON: &str = "In a tile grid with checks, Space toggles the lead tile's check";
const RATING_REASON: &str = "In a tile grid with rating keys, the digits rate the selected tiles";

/// The sizes a tile takes from its control size and the tokens. An app changes the public ones: the grid places its tiles
/// by the tokens the others come from, so a `TokenAdjust` changes them in both.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Sizes {
    /// Whether the tile is a framed card (`TileGrid::card`).
    pub(super) card: bool,
    /// How a card sets its name and detail.
    pub(super) text: CardText,
    /// The caption is one line under the picture (`CaptionPlace::BelowInline`), set from the reading start.
    pub(super) inline: bool,
    /// The room above a card's caption, beside the marks in the badge bar and the offline band, and between the picture's edge
    /// and the badges over it. The tile's own padding is in [`TileStyle::metrics`].
    pub(super) inset: f32,
    /// The small gap, above a plain caption and between neighbouring badges and action buttons: `space.gap.tight`.
    pub(super) tight: f32,
    /// How far under the picture a selection ring reaches: its stand-off and width, or 0 when there is none. A caption
    /// below the picture starts under it.
    pub(super) ring_out: f32,
    /// The height of the badge bar, and of the bands above and below the picture that hold the check box and the actions: the
    /// control height.
    pub(super) bar: f32,
    /// The padding beside the picture of a tile whose actions stand in a band: the control's icon side.
    pub(super) glyph: f32,
    /// The height of the offline band: `size.icon.md`.
    pub band: f32,
    /// The diameter of the colour label's dot, and the side of its swatch beside an inline caption: `size.handle.md`.
    pub dot: f32,
    /// The height of the in and out bar along the picture's bottom: `size.handle.sm`.
    pub range_bar: f32,
    /// The side of a glyph badge on a plate (`BadgeLook::Plate`).
    pub plate_badge: f32,
    /// The side of an icon face that `Tile::large_icon` asks for: the large thumbnail step.
    pub face_large: f32,
    /// The lines the caption keeps for the name.
    pub(super) name_lines: u8,
    /// The width of the caption's column before the picture under `CaptionPlace::Start`: the control height.
    pub(super) start: f32,
    /// The picture width of a tile measured on its own: least, and ideal (a grid's card thumbnail at zoom 1).
    pub thumbs: [f32; 2],
    /// How far each sheet of a stack shown as sheets lies from the one in front of it. The picture gives up twice that at
    /// its reading end and bottom for the two sheets behind it.
    pub sheet: f32,
}

/// The heights of a tile's caption text, at the sizes its looks set it.
#[derive(Clone, Copy, Debug)]
struct Lines {
    /// The lines the caption keeps for the name, together.
    name: f32,
    /// The detail's line.
    detail: f32,
    /// The detail's line where a change made it higher than its role's, else 0: what a detail beside the name needs.
    beside: f32,
}

impl Lines {
    /// The caption's lines for a name of `lines` lines, each `name` high, and a detail in the look `detail`.
    #[inline]
    fn new(lines: u8, name: f32, detail: &TextLook, sizes: &TypeTokens) -> Lines {
        Lines { name: f32::from(lines) * name, detail: detail.line_height(sizes), beside: detail.grown_line(DETAIL_ROLE, sizes) }
    }
}

/// The role a tile's name is set in.
fn name_role(card: bool, text: CardText, caption_type: CaptionType) -> TypeRole {
    if card { text.name_role() } else { caption_type.role() }
}

/// The role of a tile's detail and of its offline band's text.
const DETAIL_ROLE: TypeRole = TypeRole::Caption;

impl TileStyle {
    /// The heights of the caption's text a host keeps room for: an offline tile's name counts too.
    fn most_lines(&self, tokens: &UiTokens) -> Lines {
        let sizes = &tokens.typography;
        let name = self.name.line_height(sizes).max(self.name_failed.line_height(sizes));
        Lines::new(self.sizes.name_lines, name, &self.detail, sizes)
    }
}

/// Whether a selection ring stands off the picture: a framed picture's does, but a band tile shows its selection round
/// the whole tile.
fn ring_stands_off(edge: PictureEdge, action_place: TileActionPlace) -> bool {
    edge == PictureEdge::Framed && action_place != TileActionPlace::Band
}

/// The edge of a tile's empty face: a selected band tile, filled tile or card with a flat thumbnail has the selection's
/// fill behind its picture, so the edge there is in the selection's ink, except round the well a waiting face has on a
/// filled tile or a card.
fn face_edge(cx: &StyleCx<'_>, key: &TileStyleKey) -> Stateful<StyleColor> {
    let rest = empty_edge(cx);
    let (band, filled) = (key.action_place == TileActionPlace::Band, key.picture_edge == PictureEdge::Fill);
    let card = key.card && key.flat_thumbnail && !key.card_text.flat();
    let on_fill = band || ((filled || card) && key.empty_face == EmptyFace::Unmade);
    let on = if on_fill { cx.color(cx.tokens.color.text.on_selected) } else { rest };
    // A pressed card shows the pressed fill in place of the selection's.
    let pressed = if band || filled { on } else { rest };
    Stateful::new(rest).on(States::new(on, on, pressed, on))
}

/// The looks of what stands in a tile's picture area, in `normal` ink while the tile is selected.
struct FaceLooks {
    glyph: TextLook,
    icon: IconLook,
}

impl FaceLooks {
    /// The side of an icon face: a source card's is as large as `Tile::large_icon`'s.
    fn side(cx: &StyleCx<'_>, key: &TileStyleKey, sizes: &Sizes) -> f32 {
        if key.card && key.card_text == CardText::Source { sizes.face_large } else { cx.tokens.size.icon.lg }
    }

    /// The looks of what is there: a drawn letter, a file's icon.
    fn made(cx: &StyleCx<'_>, key: &TileStyleKey, sizes: &Sizes, normal: StyleColor) -> FaceLooks {
        let colors = &cx.tokens.color;
        // A source card's glyph stands in the accent on the card itself, with no plate.
        let icon = if key.card && key.card_text == CardText::Source {
            IconLook::new(FaceLooks::side(cx, key, sizes), Stateful::new(cx.tone(Tone::Accent)))
        } else {
            IconLook::new(FaceLooks::side(cx, key, sizes), Stateful::new(cx.color(colors.text.muted)))
                .on(Stateful::new(cx.color(colors.surface.sunken)))
        };
        let ink = Stateful::new(cx.color(colors.text.normal)).on(States::new(normal, normal, normal, normal));
        FaceLooks { glyph: TextLook::new(TypeRole::Title, ink), icon }
    }

    /// The looks under the tile's empty face: something not made yet is quieter than what is there.
    fn of(cx: &StyleCx<'_>, key: &TileStyleKey, sizes: &Sizes, normal: StyleColor) -> FaceLooks {
        if key.empty_face != EmptyFace::Unmade {
            return FaceLooks::made(cx, key, sizes, normal);
        }
        let ink = Stateful::new(cx.color(cx.tokens.color.text.faint)).on(States::new(normal, normal, normal, normal));
        FaceLooks { glyph: TextLook::new(TypeRole::Body, ink.clone()), icon: IconLook::new(FaceLooks::side(cx, key, sizes), ink) }
    }
}

impl Sizes {
    /// The sizes of a tile with its caption in `place`. A bare tile keeps only the room its selection ring draws in, so
    /// a grid packs bare tiles close.
    fn of(cx: &StyleCx<'_>, card: bool, text: CardText, place: CaptionPlace, regular_card_padding: bool, plain_lines: u8) -> Sizes {
        let (tokens, control) = (cx.tokens, cx.control());
        let name_lines = match (place, card) {
            (CaptionPlace::BelowWrapped, _) => 2.max(plain_lines),
            (_, true) => text.name_lines(),
            (_, false) => plain_lines.max(1),
        };
        let inset = match (card, place) {
            (true, _) if regular_card_padding => tokens.space.pad.regular,
            (true, _) if text == CardText::Source => tokens.space.pad.roomy,
            (true, _) => tokens.space.pad.control,
            (false, CaptionPlace::None) => tokens.space.gap.tight,
            (false, _) => tokens.space.gap.inline,
        };
        Sizes {
            card,
            text,
            inline: place == CaptionPlace::BelowInline,
            inset,
            tight: tokens.space.gap.tight,
            ring_out: 0.0,
            bar: control.height,
            glyph: control.icon,
            band: tokens.size.icon.md,
            dot: tokens.size.handle.md,
            range_bar: tokens.size.handle.sm,
            plate_badge: tokens.size.icon.md,
            face_large: tokens.size.thumb.lg,
            name_lines,
            start: control.height,
            thumbs: [tokens.size.thumb.sm, tokens.size.thumb.card],
            sheet: tokens.space.gap.tight,
        }
    }

    /// These sizes for a tile whose selection ring stands off the picture (`ring`): the caption starts below it.
    fn with_ring(self, cx: &StyleCx<'_>, ring: bool) -> Sizes {
        let ring_out = if ring { cx.tokens.space.gap.tight + cx.tokens.stroke.thick } else { 0.0 };
        Sizes { ring_out, ..self }
    }

    /// What a host of tiles keeps around a picture with the caption in `place`, with a detail line reserved or not.
    fn around(&self, lines: Lines, place: CaptionPlace, detail: bool) -> Around {
        // A detail beside the name takes no line of its own, so a host reserves none and any tile may show one.
        let detail = detail || place == CaptionPlace::BelowInline;
        Around::new(self.inset + self.column(place), self.inset, self.inset, self.inset + self.caption(lines, place, detail))
    }

    /// The height of the caption band under the picture.
    fn caption(&self, lines: Lines, place: CaptionPlace, detail: bool) -> f32 {
        match place {
            CaptionPlace::Below | CaptionPlace::BelowInline | CaptionPlace::BelowWrapped => {
                let gaps = if self.card { self.inset } else { self.above() + self.tight };
                // An inline caption sets the detail beside the name; the others set it on a line under the name.
                match (detail, place) {
                    (false, _) => gaps + lines.name,
                    (true, CaptionPlace::BelowInline) => gaps + lines.name.max(lines.beside),
                    (true, _) => gaps + lines.name + lines.detail,
                }
            }
            _ => 0.0,
        }
    }

    /// The gap between the picture and the name of a caption below it: a ring round the picture is cleared.
    fn above(&self) -> f32 {
        if self.card { self.inset } else { self.tight.max(self.ring_out) }
    }

    fn column(&self, place: CaptionPlace) -> f32 {
        if place == CaptionPlace::Start { self.start } else { 0.0 }
    }
}

/// The look of a tile.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct TileStyle {
    /// The surface: fill, border and corners.
    #[style(surface)]
    pub surface: SurfaceLook,
    /// The padding around the picture and its caption.
    #[style(metrics)]
    #[style(closed = "the grid sizes its tiles by the same padding, `Sizes::inset`; a `TokenAdjust` changes both")]
    metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// The name.
    #[style(text)]
    pub name: TextLook,
    /// The text face in the picture area.
    #[style(text)]
    pub glyph: TextLook,
    /// The text face of a summary card, cut to the square of `summary_face`: change its role together with that side. The
    /// empty face does not change it.
    pub summary_glyph: TextLook,
    /// The icon face of a summary card, at most as large as the card's picture area. A card that sizes itself grows with
    /// the icon, but not a source card ([`CardText::Source`]). The empty face does not change it.
    pub summary_face: IconLook,
    /// The name of an offline tile, in the room `name` has.
    #[style(text)]
    pub name_failed: TextLook,
    /// The detail line.
    #[style(text)]
    pub detail: TextLook,
    /// The text of the offline band, whose height is `sizes.band` and what a higher line of this text adds to it.
    #[style(text)]
    pub band_text: TextLook,
    /// The glyph of the offline band: change it with `sizes.band`, the band's height.
    #[style(icon)]
    pub band_icon: IconLook,
    /// A mark under a start caption.
    #[style(icon)]
    pub mark: IconLook,
    /// The stars of the badge bar, which the rating face reads as its host ink. Their ink only: the rating sizes its stars.
    #[style(icon)]
    pub stars: IconLook,
    /// The pick flag in the badge bar, which stands a control high.
    #[style(icon)]
    pub picked: IconLook,
    /// The reject flag, in the same place.
    #[style(icon)]
    pub rejected: IconLook,
    /// The glyph in the picture area of a folder tile or a tile with an icon face. Under `Tile::large_icon` its side is
    /// `sizes.face_large`.
    #[style(icon)]
    pub face: IconLook,
    /// The glyph of a glyph badge.
    #[style(icon)]
    pub pill_icon: IconLook,
    /// The glyph of a glyph badge on a plate (`BadgeLook::Plate`): change it with `sizes.plate_badge`, the plate's side.
    #[style(icon)]
    pub plate_icon: IconLook,
    /// The glyph ink of a glyph badge in each tone of `Tone::ALL`, in its order: a badge in a tone other than the
    /// neutral one draws its glyph in that tone's ink ([`TileBadge::tone`]); a lamp lights in its tone's.
    pub tone_glyphs: [StyleColor; 6],
    /// The fill of a picture that shows nothing yet, and of one on a sunken surface, where the sunken fill would vanish.
    pub placeholder: StyleColor,
    /// The fill of a picture that shows nothing yet on a sunken surface: `surface.raised`.
    pub placeholder_on_sunken: StyleColor,
    /// The edge of an empty face: on a selected tile whose selection fills the ground behind the picture, an ink that
    /// reads on that fill.
    pub empty_edge: Stateful<StyleColor>,
    /// The veil over a dimmed, rejected or hidden picture, and over one on a sunken surface: the scrim, or for a
    /// framed picture the surface under the grid, which the picture fades into.
    pub dim: StyleColor,
    /// The veil over a dimmed, rejected or hidden picture on a sunken surface.
    pub dim_on_sunken: StyleColor,
    /// The ring outside the picture: the accent when selected or current, the muted ink under the pointer, the frame
    /// line at rest round a framed picture. A pick beside a current tile (`pick_beside_current`) takes the normal ink.
    pub ring: Stateful<StyleColor>,
    /// The ring's width: thick when selected or current, thin under the pointer, none at rest (thin round a framed
    /// picture). A pick beside a current tile takes the medium width.
    #[style(closed = "the grid keeps the ring's room outside the picture from the same tokens; a `TokenAdjust` changes both")]
    ring_width: Stateful<f32>,
    /// The corner radius of the ring and its halo: rounded while a framed picture is selected or current, else square.
    pub ring_radius: Stateful<f32>,
    /// How far the ring stands off the picture: a tight gap while a framed picture is selected or current, else none.
    #[style(closed = "the grid keeps the ring's room outside the picture from the same tokens; a `TokenAdjust` changes both")]
    ring_gap: Stateful<f32>,
    /// The halo outside a selected ring, so it reads on any background.
    pub halo: StyleColor,
    /// The halo's width: thin when selected or current, none otherwise.
    #[style(closed = "the halo lies in the room the grid keeps outside the ring, from the tokens; a `TokenAdjust` changes both")]
    halo_width: Stateful<f32>,
    /// The fill under the badge bar and the check box, over the picture.
    pub plate: StyleColor,
    /// The fill under a glyph badge (`BadgeLook::Pill`): the neutral badge's.
    pub pill: StyleColor,
    /// The fill of the offline band: `status.bad.solid`.
    pub band: StyleColor,
    /// The in and out bar along the picture's bottom, and the action text of a compact action card: `accent.indicator`.
    pub range: StyleColor,
    /// The line over the picture at the scrubbed position: `accent.indicator`.
    pub scrub: StyleColor,
    /// The edge of the colour label's dot: `line.mark`.
    pub dot_edge: StyleColor,
    /// The fill of the sheets behind a stack shown as sheets.
    pub sheet: StyleColor,
    /// The edge of those sheets: the frame a picture has.
    pub sheet_edge: StyleColor,
    /// The corners of a glyph badge (`BadgeLook::Pill`): `shape.radius.pill`.
    pub pill_radius: CornerRadius,
    /// The corners of the plates under the check box, the actions and a glyph badge on a plate, and of the colour label's
    /// swatch: `shape.radius.sm`.
    pub plate_radius: CornerRadius,
    /// The sizes of the tile's parts and the room between them.
    pub sizes: Sizes,
}

impl TileStyle {
    /// The look of `flag` in the badge bar.
    fn flag(&self, flag: TileFlag) -> &IconLook {
        match flag {
            TileFlag::Picked => &self.picked,
            TileFlag::Rejected => &self.rejected,
        }
    }
}

/// The paper of a page picture (`Tile::page`): a document's blank page, which is data, not a theme surface.
const PAPER: DataColor = DataColor::new(Color32::WHITE); // design: allow[raw-colour/const](a document's blank page is data, not a theme surface)

/// A `width` by `height` page centred in `picture` on the knob's shadow, the theme's short hard shadow of a part lifted
/// just off the surface under it. The page's longer side spans the largest square the picture holds with the shadow,
/// so pages of every shape stand at one scale of size.
fn paint_page(cx: &ContentPainterCx<'_>, picture: Rect, width: f64, height: f64) {
    let shadow = cx.style_cx().surface(SurfaceKind::Knob).shadow;
    let reach = shadow.map(|shadow| shadow.margin()).unwrap_or_default();
    let room = Rect::from_min_max(picture.min + Vec2::new(reach.left, reach.top), picture.max - Vec2::new(reach.right, reach.bottom));
    let (width, height) = (width.max(1.0) as f32, height.max(1.0) as f32);
    let scale = (room.width().min(room.height()) / width.max(height)).max(0.0);
    let page = Rect::from_center_size(room.center(), Vec2::new(width * scale, height * scale));
    cx.with_draw(|draw| {
        draw.surface_styled(page, &SurfaceStyle { fill: Color32::TRANSPARENT, radius: CornerRadius::ZERO, edge: SurfaceEdge::None, shadow });
        draw.data_fill(&PaintShape::Rect(page, CornerRadius::ZERO), PAPER);
    });
}

/// A text badge's variant: a solid fill in its tone.
fn pill_variant(tone: Tone) -> Variant {
    Variant::look(Emphasis::Solid, tone)
}

/// A corner badge's width and the badge cell's height, from the measured faces.
#[derive(Clone, Copy, Debug)]
struct Faces {
    check: Vec2,
    stars: Vec2,
    pill: f32,
    /// The largest face of the hover actions.
    action: Vec2,
}

/// Where the parts of a tile lie in its content rect.
struct Placed {
    picture: Rect,
    /// The sheets behind a stack shown as sheets, farthest first.
    sheets: Vec<Rect>,
    caption: Rect,
    name: Rect,
    detail: Option<Rect>,
    marks: Vec<Rect>,
    band: Option<Rect>,
    bar: Option<Rect>,
    stars: Option<Rect>,
    flag: Option<Rect>,
    dot: Option<Rect>,
    /// The colour label's swatch before the name of an inline caption.
    swatch: Option<Rect>,
    check: Option<(Rect, Rect)>,
    pills: Vec<Rect>,
    /// The hover actions, in the order added; empty while they are hidden.
    actions: Vec<Rect>,
}

/// One tile of a tile grid.
#[derive(crate::contract::Component, crate::contract::Props)]
pub struct Tile<'a> {
    #[common]
    common: Common,
    /// Where the caption goes: the grid's, applied to its tiles.
    #[style_key]
    #[prop]
    caption: CaptionPlace,
    /// The grid asked for the theme's regular padding around a framed card.
    #[style_key]
    #[prop]
    regular_card_padding: bool,
    /// The lines a plain tile's name wraps onto under the picture, centred, before it is cut short: a grid whose names
    /// run long (a node library) asks for two. One by default; a card's lines come from its `CardText`.
    #[style_key]
    #[prop]
    name_lines: u8,
    /// The card has a line for the detail, whether this tile has one or not: the grid's, applied to its tiles.
    #[prop]
    detail_line: bool,
    /// The tile is a framed card: the picture inset in a raised surface, with the name and detail under it as
    /// `card_text` sets them. The grid's, applied to its tiles.
    #[style_key]
    #[prop(flag)]
    card: bool,
    /// How a card sets its name and detail; the grid's, applied to its tiles.
    #[style_key]
    #[prop]
    card_text: CardText,
    /// The type of the name of a tile that is not a card; the grid's, applied to its tiles.
    #[style_key]
    #[prop]
    caption_type: CaptionType,
    /// Draws the preview directly on the tile so a small symbol has no separate background or selection frame.
    #[style_key]
    #[prop(flag)]
    flat_thumbnail: bool,
    /// A tile that is not a card paints no `surface.sunken` plate behind its picture: for pictures that paint their own
    /// ground (a painter picker whose `.thumb` art sits on the dialog surface). Rings, dimming and the picture itself
    /// stay. It also has no loading ground while a `.picture` is still loading.
    ///
    /// It is an opt-out for the ordinary tile only. A card keeps its sunken well and a `paper` tile its paper. A tile
    /// whose actions sit in a band (`TileActionPlace::Band`) already has no picture well, and its selection fills the
    /// whole tile, picture included; `plateless` changes nothing there.
    #[prop(flag)]
    plateless: bool,
    /// The face shown in the picture area in place of the picture and its well. While it is set the thumb and the picture
    /// are neither painted nor asked for, so a render that failed shows no failure icon; an icon or a glyph, the
    /// badges and the selection still show. An unmade tile's icon and glyph read in the faint ink, and its glyph in
    /// the body type. In a tile whose actions sit in a band the waiting face is its edge alone, so the selection shows
    /// through it. A summary card has no picture area and ignores it.
    #[style_key]
    #[prop]
    empty_face: EmptyFace,
    /// How the picture's edge shows when the tile is not a card: the grid's, applied to its tiles.
    #[style_key]
    #[prop]
    picture_edge: PictureEdge,
    /// The tile ends on a divider along the bottom edge of its cell (the grid's `row_rules`), and its fill has square
    /// corners, so it meets that divider and the one above it along its whole width.
    #[style_key]
    #[prop]
    ruled_row: bool,
    /// Where a card shows that it is selected or current: the grid's, applied to its tiles.
    #[style_key]
    #[prop]
    card_mark: CardMark,
    /// The tile's selection is a pick kept beside a current tile (the grid's `picks_beside_current`, applied to its
    /// tiles): a selected tile that is not the current one is ringed in the normal ink, thinner than the current
    /// tile's accent ring, so the two are told apart by more than their colour. A tile whose selection is a fill or an
    /// outline round all of it (a band tile, a filled one, a card marked as a whole) shows it as before.
    #[style_key]
    #[prop]
    pick_beside_current: bool,
    /// The paper colour of a page card (document data); replaces the sunken well and draws a crisp frame border.
    #[prop(into)]
    paper: Option<DataColor>,
    /// The zoom of the icon in the picture area, a factor on the style's face size (default: 1, or 2 on a paper card).
    #[prop(quantity = "zoom factor")]
    icon_zoom: Option<f32>,
    /// A second line under the name.
    #[prop(into)]
    detail: Option<Label>,
    /// Compact action card: the title sits beside the icon, above the detail and action text. An empty action
    /// shows a centered icon and title for a simple destination card. Clicking anywhere activates the tile.
    #[prop(into)]
    summary_action: Option<Label>,
    /// What a screen reader reads as the tile's name, in place of the name with its details; the marks' tips still
    /// join it.
    #[prop(into)]
    accessible_name: Option<String>,
    /// A lit lamp in this tone at the start of a wide text face (`GlyphLayout::Wide`), which the tile widens for so the
    /// text stays clear of it: a picker's mark of what kind of item a cell adds.
    #[prop(into, vis = "pub(crate)")]
    lamp: Option<Tone>,
    /// The stars, 0 to 5; a tile without a rating has no stars.
    #[prop]
    rating: Option<u8>,
    /// The icon face is drawn at the large thumbnail step instead of the toolbar icon size, so a grid of icons shows
    /// previews that fill their cells.
    #[prop(flag)]
    large_icon: bool,
    /// A pick or reject flag.
    #[prop]
    flag: Option<TileFlag>,
    /// The colour label's dot.
    #[prop]
    label_color: Option<Srgba>,
    /// The app's name for the colour label, read by a screen reader.
    #[prop(into)]
    label_name: Option<Label>,
    /// The tooltip of the offline band and of the status failure badge, joined to the accessible description.
    #[prop]
    status_tip: Option<Label>,
    /// Offline, unreadable or failed.
    #[prop]
    status: TileStatus,
    /// In and Out as fractions of the picture's width, drawn as a bar along its bottom.
    #[prop]
    range: Option<(f32, f32)>,
    /// The scrub line's fraction across the picture from the reading start.
    #[prop(quantity = "fraction")]
    scrub: Option<f32>,
    /// When the badge bar shows.
    #[prop]
    bar: BadgeVisibility,
    /// The size of the stack this tile stands for: a "×N" badge in the end-top corner, or sheets behind the picture
    /// (`stack_look`).
    #[prop]
    stack: Option<usize>,
    /// How the stack of a stacked tile shows: the "×N" badge, or two sheets behind a picture that shrinks inside its
    /// cell to make room for them. The count stays in the accessible name either way.
    #[prop]
    stack_look: StackLook,
    /// How the glyph badges show: on pills, or small on plates along the picture's edge.
    #[prop]
    badge_look: BadgeLook,
    /// The picture under a veil, still selectable.
    #[prop(flag)]
    dimmed: bool,
    /// Rejected: the picture under a veil.
    #[prop(flag)]
    rejected: bool,
    /// Hidden from the output: the picture under a veil and, with a start caption, a slash across the name.
    #[prop(flag)]
    hidden: bool,
    /// A folder: the placeholder with the folder glyph instead of a picture.
    #[prop(flag)]
    folder: bool,
    /// The rename editor replaces the name: the row's state, applied by the grid.
    #[prop]
    renaming: bool,
    /// The check box, in check mode; `None` outside it.
    #[prop]
    check: Option<ToggleState>,
    /// Where the hover actions sit: the grid's, applied to its tiles.
    #[style_key]
    #[prop]
    action_place: TileActionPlace,
    /// The icon face reads in this colour from data in place of the face colour.
    #[prop]
    hue: Option<DataColor>,
    aspect: ThumbAspect,
    first: Option<ThumbPaint<'a>>,
    /// A picture component shown as the tile's picture, for a face that is more than a painter.
    picture: Option<Picture<'a>>,
    icon: Option<IconSpec<'static>>,
    glyph: Option<String>,
    /// The glyph's cell shape; wide cells fit the text at the usual icon height.
    #[prop]
    glyph_layout: GlyphLayout,
    badges: Vec<TileBadge>,
    marks: Vec<TileMark>,
    pills: Vec<TileBadge>,
    /// The hover actions: icon, command and the name that tells the action apart from the other tiles' (`action_named`).
    actions: Vec<(IconId, CommandRef, Option<Label>)>,
    placed: Option<Placed>,
    event: Option<TilePartEvent>,
    caption_rect: Option<Rect>,
}

impl<'a> Tile<'a> {
    /// Shows a text glyph in the resolved state ink; the last glyph, icon, picture or thumb setter wins.
    #[must_use]
    pub fn glyph(mut self, text: impl Into<String>) -> Self {
        self.glyph = Some(text.into());
        self.aspect = ThumbAspect::SQUARE;
        self.icon = None;
        self.picture = None;
        self.first = None;
        self
    }

    /// A tile named `label`, which is its caption and its accessible name.
    pub fn new(label: impl Into<Label>) -> Self {
        Tile {
            common: Common::new(),
            caption: CaptionPlace::Below,
            regular_card_padding: false,
            name_lines: 1,
            detail_line: false,
            card: false,
            card_text: CardText::File,
            caption_type: CaptionType::Small,
            flat_thumbnail: false,
            plateless: false,
            empty_face: EmptyFace::None,
            picture_edge: PictureEdge::Open,
            ruled_row: false,
            card_mark: CardMark::Picture,
            pick_beside_current: false,
            paper: None,
            icon_zoom: None,
            detail: None,
            summary_action: None,
            accessible_name: None,
            lamp: None,
            rating: None,
            flag: None,
            large_icon: false,
            label_color: None,
            status_tip: None,
            label_name: None,
            status: TileStatus::Normal,
            range: None,
            scrub: None,
            bar: BadgeVisibility::Auto,
            stack: None,
            stack_look: StackLook::Badge,
            badge_look: BadgeLook::Pill,
            dimmed: false,
            rejected: false,
            hidden: false,
            folder: false,
            icon: None,
            glyph: None,
            glyph_layout: GlyphLayout::default(),
            renaming: false,
            check: None,
            action_place: TileActionPlace::Corner,
            hue: None,
            aspect: ThumbAspect::SQUARE,
            first: None,
            picture: None,
            badges: Vec::new(),
            marks: Vec::new(),
            pills: Vec::new(),
            actions: Vec::new(),
            placed: None,
            event: None,
            caption_rect: None,
        }
        .label(label)
    }

    /// A picture `aspect` times as wide as high; `paint` draws into the picture's rect through the content painter,
    /// which is clipped to it. Without one the tile shows the placeholder.
    #[must_use]
    pub fn thumb(mut self, aspect: ThumbAspect, paint: impl FnOnce(&ContentPainterCx, Rect) + 'a) -> Self {
        self.aspect = aspect;
        self.first = Some(Box::new(paint));
        self.picture = None;
        self.icon = None;
        self.glyph = None;
        self
    }

    /// The tile's picture is `picture`, `aspect` times as wide as high, shown in the picture's rect as its own
    /// component (a stored or off-frame image). The last glyph, icon, picture or thumb setter wins.
    #[must_use]
    pub fn picture(mut self, aspect: ThumbAspect, picture: Picture<'a>) -> Self {
        self.aspect = aspect;
        self.picture = Some(picture);
        self.first = None;
        self.icon = None;
        self.glyph = None;
        self
    }

    /// The picture area shows `icon` centred on the placeholder, in the style's face size and ink, in place of a
    /// picture. The last glyph, icon, picture or thumb setter wins.
    #[must_use]
    pub fn icon(mut self, icon: impl Into<IconSpec<'static>>) -> Self {
        self.icon = Some(icon.into());
        self.first = None;
        self.picture = None;
        self.glyph = None;
        self
    }

    /// The picture is a page `width` by `height` (in any one unit: only the shape counts): blank paper lifted on the
    /// knob's short shadow, as large as the picture holds with its shadow, drawn flat on the tile. A preset or template
    /// that stands for a document size shows it this way (New Document's presets in `PresetCardLook::Page`, a start
    /// page's page templates).
    #[must_use]
    // design: allow[props/point-size](only the page's shape counts: `width` and `height` are a proportion in any one unit)
    pub fn page(self, width: f64, height: f64) -> Self {
        self.flat_thumbnail().thumb(ThumbAspect::new(2, 1), move |cx: &ContentPainterCx<'_>, picture: Rect| paint_page(cx, picture, width, height))
    }

    /// A hover action: an `IconButton::command` face shown while the pointer is over the tile, it has visible focus or
    /// it is selected, where `action_place` puts it, and reached by the keys as a part of the tile; repeatable. Its activation is
    /// [`TilePartEvent::Action`] with its index; `command` gives its label, tooltip and enabled state, and the tile
    /// does not fire it.
    #[must_use]
    pub fn action(mut self, icon: IconId, command: impl Into<CommandRef>) -> Self {
        self.actions.push((icon, command.into(), None));
        self
    }

    /// A hover action, as [`action`](Self::action), whose accessible name is `name` in place of the command's label:
    /// a name that says which tile it acts on ("Rotate page 1 clockwise"), so a screen reader tells the actions of
    /// different tiles apart. The command still gives its tooltip and enabled state.
    #[must_use]
    pub fn action_named(mut self, icon: IconId, command: impl Into<CommandRef>, name: impl Into<Label>) -> Self {
        self.actions.push((icon, command.into(), Some(name.into())));
        self
    }

    /// A corner badge.
    #[must_use]
    pub fn badge(mut self, badge: TileBadge) -> Self {
        self.badges.push(badge);
        self
    }

    /// A glyph under a start caption.
    #[must_use]
    pub fn mark(mut self, mark: TileMark) -> Self {
        self.marks.push(mark);
        self
    }

    /// What a tile adds around its picture: its padding, the caption band under the picture or the column at its
    /// reading start. A tile grid sizes a tile as the picture plus this. It assumes an open tile: no selection ring
    /// standing off the picture, as a framed non-band tile has.
    pub fn around_picture(cx: &StyleCx<'_>, place: CaptionPlace, detail: bool) -> Around {
        let tile = Tile::new(Label::default()).caption(place);
        let style = style_of(cx, &tile);
        style.sizes.around(style.most_lines(cx.tokens), place, detail)
    }

    /// What this tile adds around its picture in a grid that sizes its cards with it, in the style as the app left it, with a
    /// detail line reserved or not.
    pub(super) fn around_in_grid(&self, cx: &StyleCx<'_>, detail: bool) -> Around {
        let style = style_of(cx, self);
        let sizes = &style.sizes;
        let mut around = sizes.around(style.most_lines(cx.tokens), self.caption, detail);
        if self.action_place == TileActionPlace::Band {
            around.start = sizes.glyph + sizes.column(self.caption);
            around.end = sizes.glyph;
            around.top += sizes.bar;
            around.bottom += sizes.bar;
        }
        around
    }

    /// Whether the caption band holds a detail line.
    fn has_detail_line(&self) -> bool {
        self.detail_line || self.detail.is_some()
    }

    fn has_bar_content(&self) -> bool {
        self.rating.is_some() || self.flag.is_some() || self.dot_on_bar()
    }

    fn has_bar_values(&self) -> bool {
        self.rating.is_some_and(|rating| rating > 0) || self.flag.is_some() || self.dot_on_bar()
    }

    /// Whether the colour label shows as the badge bar's dot; an inline caption shows it as its swatch instead.
    fn dot_on_bar(&self) -> bool {
        self.label_color.is_some() && self.caption != CaptionPlace::BelowInline
    }

    /// The corner badges: the app's, the stack badge unless the stack shows as sheets, and the file status badge.
    fn corner_badges(&self, words: &TileWords, units: &Units) -> Vec<TileBadge> {
        let mut all = self.badges.clone();
        if let Some(n) = self.stack.filter(|_| self.stack_look == StackLook::Badge) {
            all.push(TileBadge::new(BadgeSlot::EndTop, BadgeKind::Text(Label::from(units.times(n as f64))), Tone::Neutral, None));
        }
        let failure = |text: &Label| TileBadge::new(BadgeSlot::StartBottom, BadgeKind::Text(text.clone()), Tone::Bad, self.status_tip.clone());
        match &self.status {
            TileStatus::Unreadable => all.push(failure(&words.unreadable)),
            TileStatus::Failed => all.push(failure(&words.failed)),
            _ => {}
        }
        all
    }

    fn badge_face(badge: &TileBadge) -> Option<Badge> {
        match &badge.kind {
            BadgeKind::Text(text) => Some(Badge::new(text.clone()).shape(badge.shape).variant(badge.variant())),
            BadgeKind::Glyph(_) => None,
        }
    }

    /// The look of the name: an offline tile's own.
    fn name_look<'s>(&self, style: &'s TileStyle) -> &'s TextLook {
        if matches!(self.status, TileStatus::Offline(_)) { &style.name_failed } else { &style.name }
    }

    /// The heights of the caption's text under `style`; a summary card's name has no offline look.
    fn lines(&self, style: &TileStyle, tokens: &UiTokens) -> Lines {
        let name = if self.summary_action.is_some() { &style.name } else { self.name_look(style) };
        let sizes = &tokens.typography;
        Lines::new(style.sizes.name_lines, name.line_height(sizes), &style.detail, sizes)
    }

    /// The height of the offline band: the style's, and what its text's look adds to the line of its role.
    fn offline_band(style: &TileStyle, tokens: &UiTokens) -> f32 {
        let added = style.band_text.line_height(&tokens.typography) - tokens.typography.get(DETAIL_ROLE).line_height;
        style.sizes.band + added.max(0.0)
    }

    fn place(&self, style: &TileStyle, tokens: &UiTokens, flow: Flow, bar_shown: bool, faces: &Faces, pill_sizes: &[Vec2]) -> Placed {
        let (sizes, lines) = (&style.sizes, self.lines(style, tokens));
        let (area, rtl) = (flow.rect(), flow.is_rtl());
        let column = sizes.column(self.caption);
        let band_height = sizes.caption(lines, self.caption, self.has_detail_line());
        let (start, rest) = flow.take_start(column);
        let controls = if self.action_place == TileActionPlace::Band { sizes.bar } else { 0.0 };
        let picture = Rect::from_min_max(rest.rect().min + Vec2::new(0.0, controls), rest.rect().max - Vec2::new(0.0, band_height + controls));
        let band = Rect::from_min_max(egui::pos2(rest.rect().min.x, picture.bottom()), rest.rect().max - Vec2::new(0.0, controls));
        let mut swatch = None;
        let (caption, name, detail, marks) = match self.caption {
            CaptionPlace::Below | CaptionPlace::BelowWrapped => {
                let above = sizes.above();
                let name = Rect::from_min_size(egui::pos2(band.left(), band.top() + above), Vec2::new(band.width(), lines.name));
                let detail = self.detail.as_ref().map(|_| Rect::from_min_size(name.left_bottom(), Vec2::new(band.width(), lines.detail)));
                (band, name, detail, Vec::new())
            }
            // The detail's share of the line is cut from the name's end once the detail is measured (`parts`).
            CaptionPlace::BelowInline => {
                let above = if sizes.card { sizes.inset } else { sizes.tight };
                let line = Rect::from_min_size(egui::pos2(band.left(), band.top() + above), Vec2::new(band.width(), lines.name));
                let name = match self.label_color {
                    Some(_) => {
                        let (cell, rest) = Flow::new(line, rtl).take_start(sizes.dot);
                        swatch = Some(Rect::from_center_size(cell.center(), Vec2::splat(sizes.dot)));
                        rest.take_start(sizes.tight).1.rect()
                    }
                    None => line,
                };
                (band, name, self.detail.as_ref().map(|_| name), Vec::new())
            }
            CaptionPlace::Start => {
                let name = Rect::from_min_size(egui::pos2(start.left(), start.top() + sizes.tight), Vec2::new(start.width(), lines.name));
                let first = name.bottom() + sizes.tight;
                let side = style.mark.side;
                let marks = (0..self.marks.len())
                    .map(|at| {
                        let top = first + at as f32 * (side + sizes.tight);
                        Rect::from_center_size(egui::pos2(start.center().x, top + side / 2.0), Vec2::splat(side))
                    })
                    .collect();
                (start, name, None, marks)
            }
            CaptionPlace::None => (Rect::NOTHING, Rect::NOTHING, None, Vec::new()),
        };
        // The sheets fit inside the cell the grid sizes, so the grid's card sizes stay those of a tile without them.
        let (picture, sheets) = self.stacked(picture, sizes, rtl);
        let pictures = Flow::new(picture, rtl);
        let mut floor = picture.bottom();
        let band_rect = matches!(self.status, TileStatus::Offline(_)).then(|| {
            let rect = Rect::from_min_max(egui::pos2(picture.left(), floor - Self::offline_band(style, tokens)), picture.right_bottom());
            floor = rect.top();
            rect
        });
        let (mut bar, mut stars, mut flag, mut dot) = (None, None, None, None);
        if bar_shown {
            let rect = Rect::from_min_max(egui::pos2(picture.left(), floor - sizes.bar), egui::pos2(picture.right(), floor));
            // The stars and the flag run from the start, the dot sits at the end, each with an inset after it. A part
            // that does not fit in what the earlier ones left is left out; a smaller one after it still shows, so a
            // small tile keeps its flag and its label's dot when the stars are too wide for it.
            let mut room = Flow::new(rect, rtl).take_start(sizes.inset).1;
            let mut take = |width: f32, at_end: bool| {
                (width + sizes.inset <= room.rect().width()).then(|| {
                    if at_end {
                        let (taken, rest) = room.take_end(width + sizes.inset);
                        room = rest;
                        Rect::from_center_size(taken.center(), Vec2::new(width, taken.height()))
                    } else {
                        let (taken, rest) = room.take_start(width);
                        room = rest.take_start(sizes.inset).1;
                        taken
                    }
                })
            };
            stars = self.rating.and_then(|_| take(faces.stars.x, false));
            flag = self.flag.and_then(|flag| {
                let side = style.flag(flag).side;
                take(side, false).map(|cell| Rect::from_center_size(cell.center(), Vec2::splat(side)))
            });
            dot = self
                .label_color
                .filter(|_| self.dot_on_bar())
                .and_then(|_| take(sizes.dot, true))
                .map(|cell| Rect::from_center_size(cell.center(), Vec2::splat(sizes.dot)));
            // No bar over the picture when nothing on it fits.
            if stars.is_some() || flag.is_some() || dot.is_some() {
                floor = rect.top();
                bar = Some(rect);
            }
        }
        let margin = sizes.inset + sizes.tight;
        let check = self.check.map(|_| {
            let across = pictures.span(margin, faces.check.x);
            let top = if self.action_place == TileActionPlace::Band { area.top() } else { picture.top() + margin };
            let at = Rect::from_min_size(egui::pos2(across.min.x, top), faces.check);
            (at, at.expand(sizes.tight))
        });
        let face = faces.action;
        let actions: Vec<Rect> = match self.action_place {
            // Stacked down from the end-top corner, `tight` apart, as the badges stack.
            TileActionPlace::Corner => (0..self.actions.len())
                .map(|at| {
                    let across = pictures.span((picture.width() - margin - face.x).max(0.0), face.x);
                    Rect::from_min_size(egui::pos2(across.min.x, picture.top() + margin + at as f32 * (face.y + sizes.tight)), face)
                })
                .collect(),
            // A row centred below the caption.
            TileActionPlace::Band => {
                let count = self.actions.len() as f32;
                let row = count * face.x + (count - 1.0).max(0.0) * sizes.tight;
                let lead = (picture.width() - row) / 2.0;
                (0..self.actions.len())
                    .map(|at| {
                        let across = pictures.span(lead + at as f32 * (face.x + sizes.tight), face.x);
                        Rect::from_min_size(egui::pos2(across.min.x, band.bottom()), face)
                    })
                    .collect()
            }
        };
        let action_plate = actions.iter().copied().reduce(|all, rect| all.union(rect)).map(|all| all.expand(sizes.tight));
        let corners = Rect::from_min_max(picture.min, egui::pos2(picture.right(), floor));
        let mut pills = vec![Rect::NOTHING; self.pills.len()];
        for slot in [BadgeSlot::StartTop, BadgeSlot::EndTop, BadgeSlot::StartBottom, BadgeSlot::EndBottom] {
            let (is_start, top) = match slot {
                BadgeSlot::StartTop => (true, true),
                BadgeSlot::EndTop => (false, true),
                BadgeSlot::StartBottom => (true, false),
                _ => (false, false),
            };
            let members = self.pills.iter().enumerate().filter(|(_, pill)| pill.slot == slot).map(|(at, _)| (at, pill_sizes[at]));
            let plate = match (is_start, top, self.action_place) {
                (_, false, TileActionPlace::Band) | (false, _, TileActionPlace::Corner) => action_plate,
                (true, _, _) => check.map(|(_, plate)| plate),
                _ => None,
            };
            let rects = badge_rects(Flow::new(corners, rtl), members, sizes, plate, (is_start, top), self.badge_look);
            for (at, rect) in rects {
                // A badge that would touch one of an earlier corner on a small picture is left out.
                let clear = !pills.iter().any(|placed| placed.is_positive() && placed.intersects(rect));
                pills[at] = if clear { rect } else { Rect::NOTHING };
            }
        }
        Placed { picture, sheets, caption, name, detail, marks, band: band_rect, bar, stars, flag, dot, swatch, check, pills, actions }
    }

    /// The picture and the sheets behind it: with `StackLook::Sheets` on a stack the picture gives up two `sheet` steps
    /// at its reading end and bottom, and the sheets sit one and two of them toward there, farthest first.
    fn stacked(&self, picture: Rect, sizes: &Sizes, rtl: bool) -> (Rect, Vec<Rect>) {
        if self.stack.is_none() || self.stack_look != StackLook::Sheets {
            return (picture, Vec::new());
        }
        let room = 2.0 * sizes.sheet;
        let (front, _) = Flow::new(picture, rtl).take_start((picture.width() - room).max(0.0));
        let front = Rect::from_min_max(front.min, egui::pos2(front.max.x, (front.max.y - room).max(front.min.y)));
        let toward_end = if rtl { -1.0 } else { 1.0 };
        let sheets = [room, sizes.sheet].into_iter().map(|by| front.translate(Vec2::new(toward_end * by, by))).collect();
        (front, sheets)
    }
}

/// The indexed rects of the badges of one corner, inward from it, `tight` apart: stacked toward the middle of the picture
/// (`BadgeLook::Pill`) or side by side along its edge (`BadgeLook::Plate`). One that would touch the plate of the check
/// box or the corner button moves past it, away from the corner; one that would then leave the picture is left out
/// (`Rect::NOTHING`), so no badge covers the tile's edge or its caption.
fn badge_rects(
    flow: Flow,
    members: impl Iterator<Item = (usize, Vec2)>,
    sizes: &Sizes,
    plate: Option<Rect>,
    corner: (bool, bool),
    look: BadgeLook,
) -> impl Iterator<Item = (usize, Rect)> {
    let (is_start, top) = corner;
    let area = flow.rect();
    let max_width = area.shrink(sizes.inset).width().max(0.0);
    let along = look == BadgeLook::Plate;
    let mut edge = if top { area.top() + sizes.inset } else { area.bottom() - sizes.inset };
    let mut lead = sizes.inset;
    members.map(move |(at, Vec2 { x: width, y: height })| {
        let width = width.min(max_width);
        let y = if top { edge } else { edge - height };
        let across = if is_start { flow.span(lead, width) } else { flow.span((area.width() - lead - width).max(0.0), width) };
        let mut rect = Rect::from_min_size(Pos2::new(across.min.x, y), Vec2::new(width, height));
        if let Some(plate) = plate.filter(|plate| rect.intersects(*plate)) {
            let moved = if top { plate.bottom() + sizes.tight } else { plate.top() - sizes.tight - height };
            rect = rect.translate(Vec2::new(0.0, moved - rect.top()));
        }
        if along {
            lead += width + sizes.tight;
        } else {
            edge = if top { rect.bottom() + sizes.tight } else { rect.top() - sizes.tight };
        }
        (at, if area.contains_rect(rect) { rect } else { Rect::NOTHING })
    })
}

/// The ink and the width of the ring of a selected tile that is not the current one. A pick beside a current tile
/// (`pick`) takes `own`, the normal ink at a thinner width, so it differs from the current tile's ring in shape as
/// well as colour; any other selected tile takes `current`, the ring the current tile has.
fn picked_ring(pick: bool, current: (StyleColor, f32), own: (StyleColor, f32)) -> (StyleColor, f32) {
    if pick { own } else { current }
}

/// Returns `zoom` sanitized if it is finite and positive, or `1.0` if non-finite or `<= 0.0`.
/// When `zoom` is `None`, falls back to `default`.
fn clean_zoom(zoom: Option<f32>, default: f32) -> f32 {
    match zoom {
        Some(z) if z.is_finite() && z > 0.0 => z,
        Some(_) => 1.0,
        None => default,
    }
}

impl Component for Tile<'_> {
    const ROLE: Role = Role::LIST_ITEM;
    const OVERLAYS: bool = false;
    const DISABLED: DisabledLook = DisabledLook::Faded;
    type Style = TileStyle;
    type Output = TileOutput;

    fn shows_label(&self) -> bool {
        self.caption != CaptionPlace::None
    }

    fn style(cx: &StyleCx<'_>, key: TileStyleKey) -> TileStyle {
        let tokens = cx.tokens;
        let colors = &tokens.color;
        let (state, text) = (&colors.state, &colors.text);
        let clear = Rgba::TRANSPARENT;
        let c = |rgba: Rgba| cx.color(rgba);
        let ring = ring_stands_off(key.picture_edge, key.action_place);
        let sizes = Sizes::of(cx, key.card, key.card_text, key.caption, key.regular_card_padding, key.name_lines).with_ring(cx, ring);
        // Band and filled tiles use the collection's selection fill over the whole tile. Otherwise selection and hover
        // are rings around the picture; only a card has a fill of its own.
        let filled = key.picture_edge == PictureEdge::Fill;
        let fill = if key.action_place == TileActionPlace::Band || filled {
            Stateful::new(c(clear)).off(States::new(c(clear), c(state.hover), c(state.pressed), c(clear))).on(States::new(
                c(state.selected),
                c(state.selected_hover),
                c(state.selected),
                c(state.selected),
            ))
        } else if key.card && key.card_text == CardText::Source {
            // A source card lies flat on the surface under it and rises to the raised surface under the pointer, the
            // ground its accent glyph is paired with.
            let (rest, raised) = (c(clear), c(colors.surface.raised));
            Stateful::new(rest).off(States::new(rest, raised, raised, rest)).on(States::new(raised, raised, raised, raised))
        } else if key.card && key.card_text == CardText::Page {
            // A page card lies flat on the surface under it.
            let (rest, hover, pressed) = (c(clear), c(state.hover), c(state.pressed));
            Stateful::new(rest).off(States::new(rest, hover, pressed, rest)).on(States::new(hover, hover, pressed, hover))
        } else if key.card && key.card_text == CardText::PageTile {
            // A page card on a tile: a veil of the scrim darkens the surface under it at rest.
            let (rest, hover, pressed) = (c(colors.surface.scrim.faded(Opacity::TINT)), c(state.hover), c(state.pressed));
            Stateful::new(rest).off(States::new(rest, hover, pressed, rest)).on(States::new(hover, hover, pressed, hover))
        } else if key.card {
            let raised = colors.surface.raised;
            let (rest, hover, pressed) = (c(raised), c(over(state.hover, raised)), c(over(state.pressed, raised)));
            let on = if key.flat_thumbnail {
                let selected = c(over(state.selected, raised));
                let selected_hover = c(over(state.selected_hover, raised));
                States::new(selected, selected_hover, pressed, selected)
            } else {
                States::new(rest, hover, pressed, rest)
            };
            Stateful::new(rest).off(States::new(rest, hover, pressed, rest)).on(on)
        } else {
            Stateful::new(c(clear))
        };
        let framed = key.picture_edge == PictureEdge::Framed;
        let (line, accent) = (c(if framed { colors.line.frame } else { clear }), c(colors.accent.indicator));
        let (thin, thick) = (tokens.stroke.thin, tokens.stroke.thick);
        // The ring of a selected tile that is not current: the current tile's, or a pick's own.
        let (on, on_width) = picked_ring(key.pick_beside_current, (accent, thick), (c(text.normal), tokens.stroke.medium));
        // A framed band tile keeps the frame line round its picture in every state: the whole tile shows the selection
        // (fill and border), so the picture needs no accent ring, only its edge.
        let band_framed = framed && key.action_place == TileActionPlace::Band;
        let ring = if band_framed {
            Stateful::new(line)
        } else {
            Stateful::new(line)
                .off(States::new(line, c(text.muted), c(text.muted), line))
                .on(States::new(on, on, on, on))
                .when(Flags::CURRENT, accent)
        };
        // An empty face draws its own edge.
        let rest = if framed && key.empty_face == EmptyFace::None { thin } else { 0.0 };
        let page_card = key.card && key.card_text.flat();
        // A card marked as a whole (`CardMark::Card`) has no ring round its picture; it is outlined as a band tile is.
        let card_marked = key.card && key.card_mark == CardMark::Card;
        let whole = key.action_place == TileActionPlace::Band || page_card || card_marked;
        let ring_width = if band_framed {
            Stateful::new(rest)
        } else if key.action_place == TileActionPlace::Band || filled || card_marked {
            Stateful::new(0.0)
        } else {
            Stateful::new(rest)
                .off(States::new(rest, thin, thin, rest))
                .on(States::new(on_width, on_width, on_width, on_width))
                .when(Flags::CURRENT, thick)
        };
        let round = if framed && !band_framed { tokens.shape.radius.sm } else { 0.0 };
        let ring_radius = Stateful::new(0.0).on(States::new(round, round, round, round)).when(Flags::CURRENT, round);
        let gap = if framed && !band_framed { tokens.space.gap.tight } else { 0.0 };
        let ring_gap = Stateful::new(0.0).on(States::new(gap, gap, gap, gap)).when(Flags::CURRENT, gap);
        let halo_width = if key.action_place == TileActionPlace::Band || framed || filled || card_marked {
            Stateful::new(0.0)
        } else {
            Stateful::new(0.0).on(States::new(thin, thin, thin, thin)).when(Flags::CURRENT, thin)
        };
        let radius = if key.ruled_row { CornerRadius::ZERO } else { UiTokens::corner(tokens.shape.radius.control) };
        let mut surface = SurfaceLook::new(fill).radius(radius);
        if whole {
            // A band tile, a page card or a whole-card mark: the selected tile is outlined as a whole.
            let (line, accent) = (c(clear), c(colors.accent.indicator));
            surface = surface.border(Stateful::new(line).on(States::new(accent, accent, accent, accent)), tokens.stroke.medium);
        }
        let surface = if key.card && !page_card { surface.kind(SurfaceKind::Raised) } else { surface };
        // A selected tile's name reads in the normal ink: the selection is the ring, not a fill under the name. A filled
        // tile's reads in the selection's ink, over its fill.
        let normal = c(if filled { text.on_selected } else { text.normal });
        let ink = |base: StyleColor| Stateful::new(base).on(States::new(normal, normal, normal, normal));
        let fixed = |color: Rgba| Stateful::new(c(color));
        let pill = cx.with_variant(pill_variant(Tone::Neutral)).variant_look();
        let plate = c(colors.surface.scrim);
        let on_bar = |ink: StyleColor, side: f32| IconLook::new(side, Stateful::new(ink)).on(Stateful::new(plate));
        let faces = FaceLooks::of(cx, &key, &sizes, normal);
        // A summary card draws no empty face, so its looks are always those of something made.
        let summary = FaceLooks::made(cx, &key, &sizes, normal);
        TileStyle {
            surface,
            metrics: Metrics::new()
                .padding(Insets::new(
                    if key.action_place == TileActionPlace::Band { sizes.glyph } else { sizes.inset },
                    if key.action_place == TileActionPlace::Band { sizes.glyph } else { sizes.inset },
                    sizes.inset,
                    sizes.inset,
                ))
                .gap(sizes.tight),
            focus: cx.focus_look(),
            name: match (key.card, key.caption_type) {
                (true, _) => TextLook::new(key.card_text.name_role(), ink(c(text.normal))),
                (false, CaptionType::Body) => TextLook::new(CaptionType::Body.role(), ink(c(text.normal))),
                (false, _) => TextLook::new(CaptionType::Small.role(), ink(c(text.muted))),
            },
            // An offline name reads in the bad tone's text for a neutral surface, and keeps it on a selected tile whose
            // selection is a ring, as it stands on no fill.
            name_failed: TextLook::new(
                name_role(key.card, key.card_text, key.caption_type),
                if filled { ink(c(colors.status.bad.on_neutral)) } else { Stateful::new(c(colors.status.bad.on_neutral)) },
            ),
            glyph: faces.glyph,
            detail: TextLook::new(DETAIL_ROLE, ink(c(if key.card { text.muted } else { text.faint }))),
            band_text: TextLook::new(DETAIL_ROLE, fixed(text.on_status)).on(fixed(colors.status.bad.solid)),
            band_icon: IconLook::new(sizes.glyph, fixed(text.on_status)).on(fixed(colors.status.bad.solid)),
            mark: IconLook::new(tokens.size.icon.glyph_sm, if framed { fixed(text.faint) } else { ink(c(text.faint)) }),
            stars: on_bar(c(text.on_picture), tokens.size.icon.glyph_sm),
            picked: on_bar(cx.tone(Tone::Good), sizes.glyph),
            rejected: on_bar(cx.tone(Tone::Bad), sizes.glyph),
            face: faces.icon,
            summary_glyph: summary.glyph,
            summary_face: summary.icon,
            pill_icon: IconLook::new(sizes.glyph, pill.text.clone()).on(pill.fill.clone()),
            plate_icon: on_bar(c(text.on_picture), tokens.size.icon.glyph_sm),
            tone_glyphs: Tone::ALL.map(|tone| cx.tone(tone)),
            placeholder: c(colors.surface.sunken),
            placeholder_on_sunken: c(colors.surface.raised),
            empty_edge: face_edge(cx, &key),
            dim: c(if framed { colors.surface.panel } else { colors.surface.scrim }.faded(DIM_VEIL)),
            dim_on_sunken: c(if framed { colors.surface.sunken } else { colors.surface.scrim }.faded(DIM_VEIL)),
            ring,
            ring_width,
            ring_radius,
            ring_gap,
            halo: c(colors.overlay.halo),
            halo_width,
            plate,
            pill: pill.fill.off.rest,
            band: c(colors.status.bad.solid),
            range: c(colors.accent.indicator),
            scrub: c(colors.accent.indicator),
            dot_edge: c(colors.line.mark),
            sheet: c(colors.surface.raised),
            sheet_edge: c(colors.line.frame),
            pill_radius: UiTokens::corner(tokens.shape.radius.pill),
            plate_radius: UiTokens::corner(tokens.shape.radius.sm),
            sizes,
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let sizes = &cx.style.sizes;
        let lines = self.lines(cx.style, cx.tokens);
        if self.summary_action.is_some() {
            let width = cx.room.map_or(sizes.thumbs[1], |room| room.min(sizes.thumbs[1]));
            // A `Source` card's summary keeps room for the standard icon.
            let source = self.card && self.card_text == CardText::Source;
            let icon = if source { cx.tokens.size.icon.lg } else { cx.style.summary_face.side };
            return Vec2::new(width, icon + lines.name + 2.0 * lines.detail + 3.0 * sizes.tight);
        }
        let ratio = self.aspect.of(1.0);
        let caption = sizes.caption(lines, self.caption, self.has_detail_line());
        let column = sizes.column(self.caption);
        // An icon tile's picture is its icon. Any other picture is a card of a grid at zoom 1: as wide as the thumbnail
        // side, with what the density adds around it. A narrower room shrinks the picture to fit.
        let side = match (self.icon.is_some() || self.glyph.is_some(), cx.proposal) {
            (true, _) if !self.card => {
                let zoom = clean_zoom(self.icon_zoom, 1.0);
                (if self.large_icon { cx.style.sizes.face_large } else { cx.style.face.side }) * zoom
            }
            (_, Proposal::Min) => sizes.thumbs[0],
            (_, _) => sizes.thumbs[1],
        };
        if self.glyph_layout == GlyphLayout::Wide
            && let Some(glyph) = &self.glyph
        {
            let text = cx.layout_at(&Self::glyph_run(glyph, self.glyph_layout).look(&cx.style.glyph), f32::INFINITY).size();
            let natural = Vec2::splat(side).max(text + Vec2::new(self.lamp_room(sizes), 0.0));
            let width = cx.room.map_or(natural.x + column, |room| room.min(natural.x + column));
            return Vec2::new(width, natural.y + caption);
        }
        let width = cx.room.map_or(side + column, |room| room.min(side + column));
        Vec2::new(width, ((width - column).max(0.0) / ratio) + caption)
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS
    }

    fn parts(&mut self, _rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let sizes = cx.style.sizes;
        let rtl = cx.flow.is_rtl();
        let words = cx.words::<TileWords>();
        self.pills = self.corner_badges(&words, &cx.env.units());
        let faces = Faces {
            check: cx.face(Checkbox::new(Bind::given(Mixed::Same(false))).quiet(true)),
            stars: cx.face(Rating::new(Bind::given(0u8), STARS).compact(true)),
            pill: cx.face(Badge::new("0")).y,
            action: self
                .actions
                .iter()
                .fold(Vec2::ZERO, |most, (icon, command, _)| most.max(cx.face(IconButton::command(icon.clone(), command.clone())))),
        };
        let glyph_side = match self.badge_look {
            BadgeLook::Plate => sizes.plate_badge,
            _ => faces.pill.max(grown(cx.style.pill_icon.side, cx.icon())),
        };
        let pill_sizes: Vec<Vec2> =
            self.pills.iter().map(|badge| Self::badge_face(badge).map_or(Vec2::splat(glyph_side), |face| cx.face(face))).collect();
        let bar_shown = self.has_bar_content()
            && match self.bar {
                BadgeVisibility::Always => true,
                BadgeVisibility::Never => false,
                _ => cx.hovered() || cx.resolved.selected == Some(true) || self.has_bar_values(),
            };
        let mut placed = self.place(cx.style, cx.tokens, Flow::new(cx.content_rect, rtl), bar_shown, &faces, &pill_sizes);
        if self.summary_action.is_some() {
            placed.picture = cx.content_rect;
        }
        if self.caption == CaptionPlace::BelowInline
            && let Some(detail) = &self.detail
        {
            let line = placed.name;
            let measured = cx.layout_at(&TextRun::new(detail.as_str()).look(&cx.style.detail), f32::INFINITY).size().x;
            let (detail, rest) = Flow::new(line, rtl).take_end(measured.min(line.width()));
            placed.detail = Some(detail);
            placed.name = rest.take_end(sizes.inset).1.rect();
        }
        let _ = cx.part(PICTURE, placed.picture).sense(Sense::HOVER);
        if let (Some(band), TileStatus::Offline(text)) = (placed.band, &self.status) {
            let part = cx.part(OFFLINE_BAND, band);
            if let Some(tip) = self.status_tip.as_ref().or(text.as_ref()) {
                let _ = part.tooltip(tip.clone());
            }
        }
        if let Some((area, run)) = self.name_run(cx.style, cx.resolved.label, cx.flow.is_rtl(), &placed)
            && cx.layout_at(&run, area.width()).elided
        {
            let tip = Label::from(cx.resolved.label.to_owned());
            cx.part(CAPTION_TIP, area).tooltip(tip);
        }
        if let (Some(state), Some((at, _))) = (self.check, &placed.check) {
            let mut flags = Flags::empty();
            flags.set(Flags::CHECKED, state == ToggleState::On);
            flags.set(Flags::MIXED, state == ToggleState::Mixed);
            cx.part(CHECK, *at).sense(Sense::CLICK).flags(flags).pointer_only(CHECK_REASON);
        }
        if let Some(stars) = placed.stars {
            // A click rates by where it lands; AccessKit rates with Increment, Decrement and SetValue instead.
            cx.part(RATING, stars).sense(Sense::CLICK).access_click(false).pointer_only(RATING_REASON);
        }
        // A badge left out for want of room (`badge_rects`) has no part.
        for (at, (badge, rect)) in self.pills.iter().zip(&placed.pills).enumerate().filter(|(_, (_, rect))| rect.is_positive()) {
            let part = cx.part(PILL.at(at as u64), *rect);
            if let Some(tip) = &badge.tip {
                let _ = part.tooltip(tip.clone());
            }
        }
        for (at, (mark, rect)) in self.marks.iter().zip(&placed.marks).enumerate() {
            let _ = cx.part(MARK.at(at as u64), *rect).tooltip(mark.tip.clone());
        }
        if !placed.actions.is_empty() && (cx.hovered() || cx.focus_visible() || cx.resolved.selected == Some(true)) {
            for (at, rect) in placed.actions.iter().enumerate() {
                cx.part(ACTION.at(at as u64), *rect).sense(Sense::CLICK | Sense::FOCUS).focusable();
            }
            cx.roving(Roving::new(NavShape::Flat));
        } else {
            placed.actions.clear();
        }
        self.placed = Some(placed);
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let rtl = cx.flow.is_rtl();
        // The badges lie on the picture: the pointer over one still scrubs.
        let over = cx.hover_pos(PICTURE).or_else(|| (0..self.pills.len()).find_map(|at| cx.hover_pos(PILL.at(at as u64))));
        if let (Some(pos), Some(result)) = (over, cx.part_if_declared(PICTURE)) {
            let rect = result.rect;
            let along = if rtl { rect.right() - pos.x } else { pos.x - rect.left() };
            self.event = Some(TilePartEvent::Scrub((along / rect.width().max(f32::EPSILON)).clamp(0.0, 1.0)));
        }
        let rating = self.rating.filter(|_| cx.resolved.enabled && !cx.resolved.read_only);
        if let Some(current) = rating
            && let Some(result) = cx.part_if_declared(RATING)
            && let PressPhase::Release { pos, click: true, .. } = result.press.phase
        {
            let rect = result.rect;
            let along = if rtl { rect.right() - pos.x } else { pos.x - rect.left() };
            let star = (along / (rect.width() / f32::from(STARS))).floor().clamp(0.0, f32::from(STARS - 1)) as u8 + 1;
            self.event = Some(TilePartEvent::Rate(if star == current { 0 } else { star }));
        }
        if cx.part_activated(CHECK).is_some() {
            self.event = Some(TilePartEvent::Check { mods: cx.part(CHECK).press.mods });
        }
        for at in 0..self.actions.len() {
            if cx.part_activated(ACTION.at(at as u64)).is_some() {
                self.event = Some(TilePartEvent::Action(at));
            }
        }
        while let Some(request) = cx.intents().take_access() {
            let Some(current) = rating.filter(|_| request.target == Some(RATING.into())) else {
                continue;
            };
            let rated = match request.action {
                AccessAction::Increment => current.saturating_add(1),
                AccessAction::Decrement => current.saturating_sub(1),
                _ => continue,
            };
            self.event = Some(TilePartEvent::Rate(rated.min(STARS)));
        }
        if let Some(value) = cx.take_part_value(RATING)
            && rating.is_some()
        {
            self.event = Some(TilePartEvent::Rate(value.round().clamp(0.0, f64::from(STARS)) as u8));
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let words = cx.words::<TileWords>();
        let label = cx.resolved.label;
        access.name(Name::Text(self.full_name(cx, &words)));
        if let Some(tip) = &self.status_tip {
            let description = cx
                .resolved
                .description
                .filter(|text| !text.is_empty())
                .map_or_else(|| tip.as_str().to_owned(), |text| format!("{text}, {}", tip.as_str()));
            access.description(description);
        }
        // A wide face is a text sample a narrow cell cuts, so the reader gets it whole.
        if self.glyph_layout == GlyphLayout::Wide
            && let Some(glyph) = &self.glyph
        {
            access.description(glyph.clone());
        }
        if self.check.is_some() {
            access.node(CHECK, Role::CHECK_BOX).name = Name::Text(words.select.fill(&[("name", label)]));
        }
        // The file's offline sign, keyed `<key>.offline` either way: the band of an offline file, or the badge of one
        // that cannot be read (`corner_badges` adds it last).
        let offline = match &self.status {
            TileStatus::Offline(text) => Some((PartRef::from(OFFLINE_BAND), text.as_ref().unwrap_or(&words.offline))),
            TileStatus::Unreadable => self.pills.len().checked_sub(1).map(|last| (PILL.at(last as u64), &words.unreadable)),
            _ => None,
        };
        if let Some((part, text)) = offline.filter(|(part, _)| cx.part_if_declared(*part).is_some()) {
            access.node(part, Role::LABEL).automation_key("offline").name = Name::Text(text.as_str().to_owned());
        }
        // A badge the app keyed, under the tile's key.
        for (at, badge) in self.pills.iter().enumerate() {
            let part = PILL.at(at as u64);
            if let Some(key) = badge.part.as_deref().filter(|_| cx.part_if_declared(part).is_some()) {
                let node = access.node(part, Role::LABEL).automation_key(key);
                if let Some(tip) = &badge.tip {
                    node.name = Name::Text(tip.as_str().to_owned());
                }
            }
        }
        // Only the actions `parts` declared show; a named one takes its name over the command's label.
        for (at, (_, _, name)) in self.actions.iter().enumerate() {
            let part = ACTION.at(at as u64);
            if let Some(name) = name.as_ref().filter(|_| cx.part_if_declared(part).is_some()) {
                access.node(part, Role::BUTTON).name = Name::Text(name.as_str().to_owned());
            }
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(placed) = self.placed.take() else { return };
        let style = cx.style;
        let picture = placed.picture;
        self.paint_row_divider(ui, cx);
        if let Some(action) = self.summary_action.clone() {
            self.paint_summary_card(ui, cx, &placed, action.as_str());
            return;
        }
        let flat = CornerRadius::ZERO;
        {
            let draw = ui.draw();
            for sheet in &placed.sheets {
                draw.fill(&PaintShape::Rect(*sheet, flat), style.sheet);
                draw.stroke(&PaintShape::Rect(*sheet, flat), StrokeWidth::Thin, style.sheet_edge);
            }
        }
        // A card's picture is the sunken surface, which the placeholder's fill matches.
        let placeholder = if !style.sizes.card && cx.env.surface() == SurfaceKind::Sunken { style.placeholder_on_sunken } else { style.placeholder };
        // A source card's glyph stands on the card itself: no well under it and no ring round it, as a flat thumbnail.
        let source_card = style.sizes.card && style.sizes.text == CardText::Source;
        let page = self.framed_page(picture);
        let empty = self.empty_face != EmptyFace::None;
        if empty {
            (self.first, self.picture) = (None, None);
        }
        if !self.flat_thumbnail && !source_card {
            // Stroked outside the edge, so the rings cover nothing of the picture and the gap between shows the surface.
            // A picture that shows the scrub line has its hover mark in that line, so its ring reads as at rest.
            let mut state = *cx.state();
            // The looks blend hover in by `t.hover` (`Stateful::resolve`), so a zero hover reads as at rest.
            if self.scrub.is_some() {
                state.t.hover = 0.0;
            }
            let (ring, halo, gap) = (state.resolve(&style.ring_width), state.resolve(&style.halo_width), state.resolve(&style.ring_gap));
            let round = UiTokens::corner(state.resolve(&style.ring_radius));
            // A band tile's frame hugs the page the picture shows (the picture fitted into its cell), not the cell.
            let strokes = [(halo, gap + ring, style.halo), (ring, gap, state.resolve(&style.ring))];
            stroke_frame(ui, page, round, strokes);
            // A band tile's selection fill covers the whole tile, picture included: no well over it.
            if self.action_place != TileActionPlace::Band && !empty {
                self.paint_well(&ui.draw(), picture, style, placeholder);
            }
        }
        self.paint_empty_face(&ui.draw(), cx, page);
        // Only over the sunken well: a flat thumbnail (a page outline on the card, as the New Document presets draw)
        // has no well and takes no frame, and an empty face draws its own edge.
        let framed = style.sizes.card && !self.flat_thumbnail && !empty && (self.first.is_some() || self.picture.is_some() || self.paper.is_some());
        if let Some(paint) = self.first.take() {
            let _ = ui.child("picture", picture, RowThumb::new(paint));
        }
        if let Some(shown) = self.picture.take() {
            let _ = ui.child("picture", picture, shown);
        }
        if framed {
            // A picture covers the sunken well under it, which would leave only its top and bottom edge showing: the
            // frame goes over the picture so all four sides show.
            ui.draw().surface(picture, SurfaceKind::Frame, Corners::All);
        }
        let face_ink = match self.hue {
            Some(hue) => ui.with_style(cx.resolved.variant, |scx| scx.ink_of(hue, Rgba::from(placeholder.egui()))),
            None => cx.resolve(&style.face.color),
        };
        {
            let draw = ui.draw();
            if let Some(glyph) = &self.glyph {
                let area = match (self.lamp_place(&style.sizes, picture, cx.flow.is_rtl()), self.lamp) {
                    (Some((lamp, rest)), Some(tone)) => {
                        let color = Tone::ALL.iter().position(|each| *each == tone).map_or(face_ink, |at| style.tone_glyphs[at]);
                        let state = cx.state();
                        lamp_face(&draw, lamp, 1.0, color, state.t.hover, state.t.press);
                        rest
                    }
                    _ => picture,
                };
                Self::paint_glyph(&draw, cx, &style.glyph, area, (glyph, self.glyph_layout));
            } else if let Some(face) = self.icon.take().or_else(|| self.folder.then(|| IconSpec::svg(IconId::new("folder")))) {
                let paper = if !self.flat_thumbnail && self.action_place != TileActionPlace::Band { self.paper } else { None };
                let zoom = clean_zoom(self.icon_zoom, if paper.is_some() && style.sizes.card { 2.0 } else { 1.0 });
                let max_side = picture.width().min(picture.height()).max(0.0);
                let source = source_card;
                let face_side = if self.large_icon { style.sizes.face_large } else { style.face.side };
                let side = (face_side * zoom).min(max_side);
                // A source card's glyph leads the card from the picture's top corner at the reading start, the room under it
                // left open above the name; any other icon is centred.
                let icon = if source {
                    let x = if cx.flow.is_rtl() { picture.right() - side } else { picture.left() };
                    Rect::from_min_size(egui::pos2(x, picture.top()), Vec2::splat(side))
                } else {
                    Rect::from_center_size(picture.center(), Vec2::splat(side))
                };
                let color = match (face.color, paper) {
                    (Some(color), _) => color,
                    (None, Some(paper)) if !empty => ui.with_style(Variant::SECONDARY, |cx| cx.ink_on(paper)),
                    (None, _) => face_ink,
                };
                draw.icon(icon, &face.color(color));
            }
            if self.dimmed || self.rejected || self.hidden {
                let veil = if cx.env.surface() == SurfaceKind::Sunken { style.dim_on_sunken } else { style.dim };
                draw.fill(&PaintShape::Rect(picture, flat), veil);
            }
            self.paint_range_and_scrub(&draw, cx, picture);
        }
        self.paint_loading(ui, cx, picture, face_ink);
        self.paint_band(ui, cx, &placed);
        self.paint_bar(ui, cx, &placed);
        self.paint_pills(ui, cx, &placed);
        // The action icons use interface ink; a document picture can have any colour behind them.
        if self.action_place != TileActionPlace::Band
            && let Some(plate) = placed.actions.iter().copied().reduce(|all, rect| all.union(rect))
        {
            ui.draw().fill(&PaintShape::Rect(plate, style.plate_radius), style.plate);
        }
        for (at, ((icon, command, _), _)) in self.actions.iter().zip(&placed.actions).enumerate() {
            ui.face(ACTION.at(at as u64), IconButton::command(icon.clone(), command.clone()));
        }
        if let (Some(state), Some((_, plate))) = (self.check, placed.check) {
            if self.action_place != TileActionPlace::Band {
                ui.draw().fill(&PaintShape::Rect(plate, style.plate_radius), style.plate);
            }
            let value = match state {
                ToggleState::Mixed => Mixed::Mixed,
                state => Mixed::Same(state == ToggleState::On),
            };
            ui.face(CHECK, Checkbox::new(Bind::given(value)).quiet(true));
        }
        self.paint_caption(ui, cx, &placed);
        self.caption_rect = match self.caption {
            CaptionPlace::Below | CaptionPlace::BelowInline | CaptionPlace::BelowWrapped => Some(placed.caption),
            CaptionPlace::Start => Some(placed.name),
            CaptionPlace::None => None,
        };
    }

    fn finish(self, cx: Cx<'_, Self>) -> TileOutput {
        TileOutput { response: cx.response.clone(), event: self.event, caption: self.caption_rect }
    }
}

/// Strokes `(width, inset, color)` rings outside `page`, innermost last; a page with no area (`None`) frames nothing.
fn stroke_frame(ui: &mut PaintUi<'_>, page: Option<Rect>, round: CornerRadius, strokes: [(f32, f32, StyleColor); 2]) {
    let Some(page) = page else { return };
    let draw = ui.draw();
    for (width, inset, color) in strokes.into_iter().filter(|(width, ..)| *width > 0.0) {
        let edge = PaintShape::Rect(page.expand(inset), round);
        draw.stroke_placed(&edge, StrokePlace::Outside, DataWidth::points(width), color);
    }
}

impl Tile<'_> {
    fn paint_row_divider(&self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        // Painted after the surface's fill and before the pipeline's focus ring, so the fill meets the divider and the
        // ring stays whole. A band tile's selection outline is drawn with the surface, under this paint; it stands in for
        // the divider while it shows.
        let outlined = self.action_place == TileActionPlace::Band && cx.resolved.selected == Some(true);
        if self.ruled_row && !outlined {
            ui.draw().edge_rule(RuleKind::Divider, cx.rect, RectSide::Bottom);
        }
    }

    /// The rect a band tile's frame hugs: the page the picture shows (the picture fitted into its cell); any other tile's
    /// whole picture. `None` when that rect has no area (or is not finite), so nothing is framed.
    #[doc(hidden)]
    #[must_use]
    pub fn framed_page(&self, picture: Rect) -> Option<Rect> {
        let page = match (self.action_place, self.first.is_some() || self.picture.is_some()) {
            (TileActionPlace::Band, true) => self.aspect.fit_in(picture),
            _ => picture,
        };
        let sized = page.width().is_finite() && page.height().is_finite() && page.width() > 0.0 && page.height() > 0.0;
        sized.then_some(page)
    }

    fn name_run<'a>(&self, style: &TileStyle, label: &'a str, rtl: bool, placed: &Placed) -> Option<(Rect, TextRun<'a>)> {
        if let Some(action) = &self.summary_action {
            let picture = placed.picture;
            let icon_side = style.summary_face.side.min(picture.width()).min(picture.height());
            let area = if action.as_str().is_empty() {
                Rect::from_min_max(egui::pos2(picture.left(), picture.center().y + style.sizes.tight), picture.max)
            } else {
                Flow::new(picture, rtl).take_start(icon_side + style.sizes.tight).1.rect()
            };
            Some((area, TextRun::new(label).look(&style.name).elide()))
        } else if self.caption != CaptionPlace::None && !self.renaming {
            let run = TextRun::new(label).look(self.name_look(style));
            let lines = style.sizes.name_lines;
            let run = match (lines > 1, self.caption) {
                (true, _) => run.wrap(Wrap::Clamp(lines)).align(HAlign::Center),
                // The detail keeps the line's end, so the name is cut at its own end.
                (false, CaptionPlace::BelowInline) => run.elide(),
                // A file's name keeps its extension whole, which says what the file is.
                (false, _) => run.wrap(Wrap::ElideName),
            };
            Some((placed.name, run))
        } else {
            None
        }
    }

    /// The width a lamp takes at the start of a wide text face: the lamp and a tight gap before the text. 0 for a tile
    /// with no lamp or no wide text face, which shows no lamp.
    fn lamp_room(&self, sizes: &Sizes) -> f32 {
        match (self.lamp, self.glyph_layout, &self.glyph) {
            (Some(_), GlyphLayout::Wide, Some(_)) => sizes.dot + sizes.tight,
            _ => 0.0,
        }
    }

    /// The lamp's rect at the start of `picture`, centred across it, and the rest of `picture` the text centres in:
    /// the lamp starts at the reading start, so it sits at the right under a right-to-left interface even though the
    /// text sample keeps its own direction. `None` when the tile shows no lamp.
    fn lamp_place(&self, sizes: &Sizes, picture: Rect, rtl: bool) -> Option<(Rect, Rect)> {
        let room = self.lamp_room(sizes);
        if room <= 0.0 {
            return None;
        }
        let (taken, rest) = Flow::new(picture, rtl).take_start(room);
        let column = Flow::new(taken, rtl).take_start(sizes.dot).0;
        Some((Rect::from_center_size(column.center(), Vec2::splat(sizes.dot)), rest.rect()))
    }

    /// A wide face is a text sample: it reads in its own direction, not the interface's, so a right-to-left
    /// interface neither reorders nor remeasures "1. 2. 3.".
    fn glyph_run(glyph: &str, layout: GlyphLayout) -> TextRun<'_> {
        let mut run = TextRun::new(glyph);
        run.ltr = layout == GlyphLayout::Wide && craft_i18n::base_direction(glyph) != Some(craft_i18n::Direction::Rtl);
        run
    }

    /// Paints what lies under the picture: the paper, a card's sunken surface or the placeholder's fill.
    fn paint_well(&self, draw: &crate::primitives::Draw<'_>, picture: Rect, style: &TileStyle, placeholder: StyleColor) {
        let shape = PaintShape::Rect(picture, CornerRadius::ZERO);
        if let Some(paper) = self.paper {
            draw.data_fill(&shape, paper);
        } else if style.sizes.card {
            draw.surface(picture, SurfaceKind::Sunken, Corners::All);
        } else if !self.plateless {
            draw.fill(&shape, placeholder);
        }
    }

    /// Paints the empty face, if the tile has one, in `page`, the rect its picture's frame hugs.
    fn paint_empty_face(&self, draw: &crate::primitives::Draw<'_>, cx: &Cx<'_, Self>, page: Option<Rect>) {
        let Some(page) = page else { return };
        // A card's face stands on the card's own raised surface. A band tile's selection shows through its picture
        // area, so its face is the edge alone.
        let ground = if cx.style.sizes.card { SurfaceKind::Raised } else { cx.env.surface() };
        let surface = (self.action_place != TileActionPlace::Band).then_some(ground);
        self.empty_face.paint(draw, page, surface, cx.resolve(&cx.style.empty_edge));
    }

    fn paint_glyph(draw: &crate::primitives::Draw<'_>, cx: &Cx<'_, Self>, look: &TextLook, area: Rect, (glyph, layout): (&str, GlyphLayout)) {
        let run = Self::glyph_run(glyph, layout).look(look).color(cx.resolve(&look.color)).elide();
        let layout = draw.layout(&run, area.width());
        draw.galley(area.center() - layout.size() / 2.0, &layout);
    }

    fn paint_summary_card(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>, placed: &Placed, action: &str) {
        let style = cx.style;
        let picture = placed.picture;
        let flow = Flow::new(picture, cx.flow.is_rtl());
        let draw = ui.draw();
        let icon_side = style.summary_face.side.min(picture.width()).min(picture.height());
        let ink = match self.hue {
            Some(hue) => ui.with_style(cx.resolved.variant, |scx| scx.ink_of(hue, Rgba::from(style.placeholder.egui()))),
            None => cx.resolve(&style.summary_face.color),
        };
        let centered = action.is_empty();
        let icon = if centered {
            Rect::from_center_size(egui::pos2(picture.center().x, picture.center().y - icon_side / 2.0), Vec2::splat(icon_side))
        } else {
            let cell = flow.span(0.0, icon_side);
            Rect::from_min_size(cell.min, Vec2::splat(icon_side))
        };
        if let Some(glyph) = &self.glyph {
            Self::paint_glyph(&draw, cx, &style.summary_glyph, icon, (glyph, self.glyph_layout));
        } else if let Some(face) = self.icon.take() {
            draw.icon(icon, &face.color(ink));
        }
        if let Some((title_area, title)) = self.name_run(cx.style, cx.resolved.label, cx.flow.is_rtl(), placed) {
            let title = title.color(cx.resolve(&style.name.color));
            let title_layout = draw.layout(&title, title_area.width());
            let title_x =
                if centered { title_area.center().x - title_layout.size().x / 2.0 } else { Self::text_x(title_area, title_layout.size().x, cx) };
            draw.galley(egui::pos2(title_x, title_area.top()), &title_layout);
            self.caption_rect = Some(title_area);
        }
        if !centered {
            if let Some(detail) = &self.detail {
                // The description wraps, onto the two lines the card reserves for it, as production's cards do.
                let run = TextRun::new(detail.as_str()).look(&style.detail).color(cx.resolve(&style.detail.color)).wrap(Wrap::Wrap);
                let mut layout = draw.layout(&run, picture.width());
                // More than the two reserved lines would run into the action: cut that description with an ellipsis.
                if layout.galley.rows.len() > 2 {
                    layout = draw.layout(&run.elide(), picture.width());
                }
                // The title starts at the icon's top: what a change adds to its line moves the description down.
                let sizes = cx.env.type_sizes();
                let own = sizes.get(name_role(self.card, self.card_text, self.caption_type)).line_height;
                let added = (style.name.line_height(sizes) - own).max(0.0);
                let top = icon.bottom() + added + style.sizes.tight;
                draw.galley(egui::pos2(Self::text_x(picture, layout.size().x, cx), top), &layout);
            }
            let run = TextRun::new(action).look(&style.detail).color(style.range).elide();
            let layout = draw.layout(&run, picture.width());
            draw.galley(egui::pos2(Self::text_x(picture, layout.size().x, cx), picture.bottom() - layout.size().y), &layout);
        }
    }
    fn full_name(&self, cx: &Cx<'_, Self>, words: &TileWords) -> String {
        let marks = || self.marks.iter().map(|mark| mark.tip.as_str().to_owned()).filter(|tip| !tip.is_empty());
        let joined = |name: &str, details: &[String]| {
            if details.is_empty() { name.to_owned() } else { words.tile_name.fill(&[("name", name), ("details", &details.join(", "))]) }
        };
        if let Some(name) = &self.accessible_name {
            return joined(name, &marks().collect::<Vec<_>>());
        }
        let mut details: Vec<String> = Vec::new();
        details.extend(self.detail.iter().map(|detail| detail.as_str().to_owned()));
        details.extend(self.summary_action.iter().map(|action| action.as_str().to_owned()).filter(|action| !action.is_empty()));
        if let Some(n) = self.rating.filter(|n| *n > 0) {
            let stars = cx.words::<ChoiceWords>();
            details.push(stars.stars.text(u64::from(n), &cx.format().integer(u64::from(n))));
        }
        match self.flag {
            Some(TileFlag::Picked) => details.push(words.picked.as_str().to_owned()),
            Some(TileFlag::Rejected) => details.push(words.rejected.as_str().to_owned()),
            None if self.rejected => details.push(words.rejected.as_str().to_owned()),
            None => {}
        }
        if let (Some(name), Some(_)) = (&self.label_name, self.label_color) {
            details.push(words.label.fill(&[("label", name.as_str())]));
        }
        match &self.status {
            TileStatus::Offline(Some(text)) => {
                details.push(words.offline_with.fill(&[("offline", words.offline.as_str()), ("message", text.as_str())]))
            }
            TileStatus::Offline(None) => details.push(words.offline.as_str().to_owned()),
            TileStatus::Unreadable => details.push(words.unreadable.as_str().to_owned()),
            TileStatus::Failed => details.push(words.failed.as_str().to_owned()),
            TileStatus::Loading => details.push(words.loading.as_str().to_owned()),
            _ => {}
        }
        if let Some(n) = self.stack {
            details.push(cx.env.units().times(n as f64));
        }
        details.extend(self.badges.iter().filter_map(|badge| badge.tip.as_ref()).map(|tip| tip.as_str().to_owned()).filter(|tip| !tip.is_empty()));
        details.extend(marks());
        joined(cx.resolved.label, &details)
    }

    /// The in and out bar along the picture's bottom and the scrub line.
    fn paint_range_and_scrub(&self, draw: &crate::primitives::Draw<'_>, cx: &Cx<'_, Self>, picture: Rect) {
        let flow = Flow::new(picture, cx.flow.is_rtl());
        if let Some((from, to)) = self.range {
            let (low, high) = (from.clamp(0.0, 1.0).min(to.clamp(0.0, 1.0)), from.clamp(0.0, 1.0).max(to.clamp(0.0, 1.0)));
            let span = flow.span(low * picture.width(), (high - low) * picture.width());
            let bar = Rect::from_x_y_ranges(span.x_range(), (picture.bottom() - cx.style.sizes.range_bar)..=picture.bottom());
            draw.fill(&PaintShape::Rect(bar, CornerRadius::ZERO), cx.style.range);
        }
        if let Some(fraction) = self.scrub {
            let x = flow.span(fraction.clamp(0.0, 1.0) * picture.width(), 0.0).min.x;
            draw.stroke(&PaintShape::Path(vec![Pos2::new(x, picture.top()), Pos2::new(x, picture.bottom())]), StrokeWidth::Thin, cx.style.scrub);
        }
    }

    /// The busy mark of a file that is still being read, over the picture area.
    fn paint_loading(&self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>, picture: Rect, ink: StyleColor) {
        if matches!(self.status, TileStatus::Loading) {
            let sizes = &cx.style.sizes;
            let side = sizes.face_large.min(picture.width().min(picture.height()).max(0.0));
            spinner::draw(ui, cx, Rect::from_center_size(picture.center(), Vec2::splat(side)), sizes.tight, ink);
        }
    }

    /// The offline band: the glyph and the text, over a failure fill.
    fn paint_band(&self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>, placed: &Placed) {
        let (Some(band), TileStatus::Offline(text)) = (placed.band, &self.status) else { return };
        let (style, words) = (cx.style, cx.words::<TileWords>());
        let draw = ui.draw();
        draw.fill(&PaintShape::Rect(band, CornerRadius::ZERO), style.band);
        let (glyph, rest) = Flow::new(band, cx.flow.is_rtl()).take_start(style.sizes.inset + style.band_icon.side);
        let icon = Rect::from_center_size(glyph.center(), Vec2::splat(style.band_icon.side));
        draw.icon(icon, &IconSpec::svg(IconId::new("unlink")).color(cx.resolve(&style.band_icon.color)));
        let message = text.as_ref().unwrap_or(&words.offline);
        let run = TextRun::new(message.as_str()).look(&style.band_text).color(cx.resolve(&style.band_text.color)).elide();
        draw.text(rest.take_start(style.sizes.inset).1.rect(), &run);
    }

    /// The badge bar: the stars, the flag and the colour dot over a plate laid on the picture's bottom.
    fn paint_bar(&self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>, placed: &Placed) {
        let Some(bar) = placed.bar else { return };
        let style = cx.style;
        ui.draw().fill(&PaintShape::Rect(bar, CornerRadius::ZERO), style.plate);
        if let (Some(rating), Some(_)) = (self.rating, placed.stars) {
            let words = cx.words::<TileWords>();
            let face = Rating::new(Bind::given(rating), STARS).compact(true).label(words.rating.fill(&[("name", cx.resolved.label)]));
            ui.face_in(RATING, face, &style.stars.color);
        }
        let draw = ui.draw();
        if let (Some(flag), Some(rect)) = (self.flag, placed.flag) {
            let id = match flag {
                TileFlag::Picked => "flag",
                TileFlag::Rejected => "ban",
            };
            draw.icon(rect, &IconSpec::svg(IconId::new(id)).color(cx.resolve(&style.flag(flag).color)));
        }
        if let (Some(color), Some(rect)) = (self.label_color, placed.dot) {
            let shape = PaintShape::Circle(rect.center(), rect.width() / 2.0);
            draw.data_fill(&shape, DataColor::new(Color32::from(color)));
            draw.stroke(&shape, StrokeWidth::Thin, style.dot_edge);
        }
    }

    fn paint_pills(&self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>, placed: &Placed) {
        let style = cx.style;
        for (at, (badge, rect)) in self.pills.iter().zip(&placed.pills).enumerate().filter(|(_, (_, rect))| rect.is_positive()) {
            match &badge.kind {
                BadgeKind::Text(_) => {
                    if let Some(face) = Self::badge_face(badge) {
                        ui.face(PILL.at(at as u64), face);
                    }
                }
                BadgeKind::Glyph(id) => {
                    let draw = ui.draw();
                    let (fill, radius, look) = match self.badge_look {
                        BadgeLook::Plate => (style.plate, style.plate_radius, &style.plate_icon),
                        _ => (style.pill, style.pill_radius, &style.pill_icon),
                    };
                    draw.fill(&PaintShape::Rect(*rect, radius), fill);
                    let icon = Rect::from_center_size(rect.center(), Vec2::splat(look.side));
                    let toned = Tone::ALL.iter().position(|tone| *tone == badge.tone).filter(|_| badge.tone != Tone::Neutral);
                    let color = toned.map_or_else(|| cx.resolve(&look.color), |at| style.tone_glyphs[at]);
                    draw.icon(icon, &IconSpec::svg(id.clone()).color(color));
                }
            }
        }
    }

    /// Where a caption line of `width` starts in `rect`: centred, or at the reading start in a card of files and in an
    /// inline caption.
    fn text_x(rect: Rect, width: f32, cx: &Cx<'_, Self>) -> f32 {
        let sizes = &cx.style.sizes;
        match ((sizes.card && !sizes.text.centred()) || sizes.inline, cx.flow.is_rtl()) {
            (false, _) => rect.center().x - width / 2.0,
            (true, false) => rect.left(),
            (true, true) => rect.right() - width,
        }
    }

    /// The name and detail in the caption band or column, the slash of a hidden tile and the marks.
    fn paint_caption(&self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>, placed: &Placed) {
        if self.caption == CaptionPlace::None {
            return;
        }
        let style = cx.style;
        let draw = ui.draw();
        let ink = cx.resolve(&self.name_look(style).color);
        let mut name_bottom = placed.name.bottom();
        if let (Some(color), Some(rect)) = (self.label_color, placed.swatch) {
            draw.data_fill(&PaintShape::Rect(rect, style.plate_radius), DataColor::new(Color32::from(color)));
        }
        if !self.renaming
            && let Some((_, run)) = self.name_run(cx.style, cx.resolved.label, cx.flow.is_rtl(), placed)
        {
            let run = run.color(ink);
            let layout = draw.layout(&run, placed.name.width());
            let at = Pos2::new(Self::text_x(placed.name, layout.size().x, cx), placed.name.top());
            draw.galley(at, &layout);
            name_bottom = at.y + layout.size().y;
            if self.hidden && self.caption == CaptionPlace::Start {
                let name = Rect::from_min_size(at, layout.size());
                draw.stroke(&PaintShape::Path(vec![name.left_bottom(), name.right_top()]), StrokeWidth::Medium, ink);
            }
        }
        if let (Some(detail), Some(rect)) = (&self.detail, placed.detail) {
            let run = TextRun::new(detail.as_str()).look(&style.detail).color(cx.resolve(&style.detail.color)).wrap(Wrap::ElideMiddle);
            let layout = draw.layout(&run, rect.width());
            // Under a name of fewer lines than the card keeps, the detail follows the name.
            let top = if style.sizes.name_lines > 1 { name_bottom } else { rect.top() };
            draw.galley(Pos2::new(Self::text_x(rect, layout.size().x, cx), top), &layout);
        }
        for (mark, rect) in self.marks.iter().zip(&placed.marks) {
            draw.icon(*rect, &IconSpec::svg(mark.icon.clone()).color(cx.resolve(&style.mark.color)));
        }
    }
}
