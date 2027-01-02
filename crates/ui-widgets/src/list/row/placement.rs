//! Where a row's parts lie: its sizes, bands and the placement of label, cells and trailing items.

use super::show::{TOGGLE_CELL, named};
use super::style::{ListRowStyle, ThumbRows, TreeIndent};
use super::thumb::{Thumb, ThumbAspect, ThumbSize, ThumbTargetLook, target_at};
use super::trailing::{TrailingFace, TrailingItem, trailing_run};
use super::{LabelLeast, LeadAlign, ListRow, ProgressLayout, StripeLook};
use crate::buttons::{ControlPlace, Link};
use crate::contract::{ColumnAlign, PartsCx, RowHeight, RowToggle, WordSetCx as _, style_of};
use crate::layout::{ShrinkOrder, ShrinkUnit, shrink_widths};
use crate::list::toggle::ToggleState;
use crate::list::words::ListWords;
use crate::primitives::{HAlign, StrokeWidth, TextRun, Wrap};
use crate::runtime::env::{EnvView, Label};
#[cfg(feature = "testing")]
use crate::style::StyleColor;
use crate::style::{StyleCx, TextLook, UiTokens};
use craft_behavior::{ColumnKey, Flow};
use craft_theme::{ControlSize, StrokeTokens, TypeRole, TypeTokens};
use egui::{CornerRadius, Pos2, Rect, Vec2};
use std::borrow::Cow;

/// The label's least width, in control heights, before the indent and the optional items give way.
const MIN_LABEL_HEIGHTS: f32 = 3.0;

/// The sizes a row takes from its control size and the tokens.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Sizes {
    /// The least height of a row: the list's `RowHeight`, the small control height in a sub-row. Closed: the lists and
    /// tables place their rows from the same height; a `TokenAdjust` changes both.
    pub(super) row: f32,
    /// The slot of an icon, a disclosure or a trailing part, at least as wide as `mark`.
    pub icon: f32,
    /// A level of indent (`TreeIndent`, else `ThumbRows`).
    pub indent: f32,
    /// The side the row's icon, its toggle marks and its swatches draw at in their slots: the control's icon side, the
    /// small control's in a sub-row. The row is not taller for it.
    pub mark: f32,
    /// From the row's start edge to its first part: the control's side padding. A table's column header keeps its own.
    pub pad: f32,
    /// Between the row's parts: the control's gap.
    pub gap: f32,
    /// From the last trailing part to the row's end edge: `space.pad.regular`.
    pub trailing_pad: f32,
    /// The label's least width, before the indent and the optional items give way: three control heights, or the small control
    /// height under `LabelLeast::Short`.
    pub min_label: f32,
    /// The least width of a label that elides before its row's indent narrows ([`TreeLeaves::NoDisclosure`]), at most
    /// `min_label`: the small control height.
    pub short_label: f32,
    /// The height of a small, a medium and a large thumbnail: `size.thumb`.
    pub thumbs: [f32; 3],
    /// The room a row adds to its thumbnail's height, above and below in total.
    pub thumb_pad: f32,
    /// The width of the frame drawn on a thumbnail slot's edge, inside which the picture lies. Closed: the frame is
    /// drawn `stroke.thin` wide; a `TokenAdjust` changes both.
    pub(super) thumb_frame: f32,
    /// The least height of a row with a thumbnail.
    pub thumb_row: f32,
    /// The square boxes a fitted thumbnail's picture fits into (`size.thumb.fit`), inside the frame.
    pub fits: [f32; 3],
    /// The room a fitted thumbnail row adds to its box: `space.gap.row` above and below and the thin rule between rows.
    pub fit_pad: f32,
    /// How far the target frame stands outside its thumbnail: `space.gap.tight`. Closed: it lies in the room the row's
    /// height leaves around the thumbnail, which the same token gives a tight row; a `TokenAdjust` changes both.
    pub(super) tight: f32,
    /// The room `space_above` adds: `space.gap.row`.
    pub gap_row: f32,
    /// The room a job card ([`ProgressLayout::Card`]) leaves above itself, parting it from the card or row before:
    /// `space.gap.item`.
    pub card_gap: f32,
    /// The height of a job's progress line: a caption line.
    pub progress_line: f32,
    /// The least room above and below the label's line, in total: a side menu's row keeps `space.pad.segment` at each
    /// side, and every other row none.
    pub line_pad: f32,
    /// The room a text cell keeps free at each side of its text. Closed: a table's column headers inset
    /// their labels by the control's gap, whatever the rows' style says.
    pub(super) cell_inset: f32,
    /// The vertical room around a wrapped cell's text, in total.
    pub cell_pad: f32,
    /// The side of a corner mark: `size.handle.sm`.
    pub handle: f32,
    /// A `StripeLook::Bar` stripe's inset: `space.gap.inline` from the content's start, `space.pad.control` from the
    /// row's top and bottom.
    pub bar_inset: Vec2,
    /// A `StripeLook::Bar` stripe's corners: `radius.sm`.
    pub bar_corner: CornerRadius,
    /// How a row draws its stripe (`ListRow::stripe`); `None` keeps the row's own `StripeLook`.
    pub stripe: Option<StripeLook>,
    /// The line widths, for the room a `StripeLook::Bar` stripe takes. Closed: the stripe is drawn in the tokens' widths;
    /// a `TokenAdjust` changes both.
    pub(super) stroke: StrokeTokens,
}

impl ListRowStyle {
    /// The sizes the row lays out by: `sizes` with the slot of an icon at least as wide as the icon in it.
    #[inline]
    pub(super) fn slotted(&self) -> Sizes {
        Sizes { icon: self.sizes.icon.max(self.sizes.mark), ..self.sizes }
    }
}

/// The sizes of the plain rows shown in the scope of `cx`, with the app's adjustments of `ListRowStyle`.
fn plain_sizes(cx: &StyleCx<'_>) -> Sizes {
    style_of(cx, &ListRow::new(Label::default())).slotted()
}

/// The heights of a row's lines of text, at the sizes its looks set them.
#[derive(Clone, Copy, Debug)]
pub(super) struct LineHeights {
    /// The label's line.
    pub(super) label: f32,
    /// The detail's line.
    pub(super) detail: f32,
}

/// The width of a table's leading label column (`ListRow::chip_column`): the chip's slot and the gap after it.
pub(crate) fn chip_column_width(cx: &StyleCx<'_>) -> f32 {
    let sizes = plain_sizes(cx);
    sizes.icon + sizes.gap
}

/// The width of a table's chip strip (`ListRow::chip_strip`): the chip's slot with the row's padding at each side, so
/// the chip stands centred in it.
pub(crate) fn chip_strip_width(cx: &StyleCx<'_>) -> f32 {
    let sizes = plain_sizes(cx);
    sizes.icon + 2.0 * sizes.pad
}

/// A level of indent by the tokens and the values a host set (`TreeIndent`, `ThumbRows`), without an adjustment.
fn own_indent(cx: &StyleCx<'_>) -> f32 {
    let set = cx.env::<TreeIndent>().step();
    // A host's step must be a real length: `+inf` would make a depth-0 row's `0 * step` a NaN and fail every fit. 0, or no
    // value, keeps the size set's.
    match () {
        _ if set.is_finite() && set > 0.0 => set,
        _ if cx.env::<ThumbRows>() == ThumbRows::Tight => cx.control_of(ControlSize::Sm).icon + cx.tokens.space.gap.tight,
        _ => cx.control().icon,
    }
}

/// The indent of one level of a sub-row by which its toggles take presses (`Collection::sub_row_indent`): the one an app
/// gave the rows, else a control's icon, whatever step a host set.
pub(in crate::list) fn sub_row_indent(cx: &StyleCx<'_>) -> f32 {
    let indent = plain_sizes(cx).indent;
    if indent == own_indent(cx) { cx.control().icon } else { indent }
}

impl Sizes {
    pub(super) fn of(cx: &StyleCx<'_>, role: TypeRole, rows: RowHeight, sub_row: bool, label_least: LabelLeast) -> Sizes {
        let (control, tokens) = (cx.control(), cx.tokens);
        let thumbs = &tokens.size.thumb;
        let small = cx.control_of(ControlSize::Sm);
        let tight = cx.env::<ThumbRows>() == ThumbRows::Tight;
        let label_line = tokens.typography.get(role).line_height;
        // A row of a page's side menu is a place, as the menu's buttons are: the large icon set off from its name by a
        // section gap, roomy sides, and `space.pad.segment` above and below its line.
        let place = cx.env::<ControlPlace>() == ControlPlace::SideMenu && !sub_row;
        let line_pad = if place { 2.0 * tokens.space.pad.segment } else { 0.0 };
        let row = match () {
            _ if sub_row => small.height,
            _ if place => rows.of(cx).max(label_line + line_pad),
            _ => rows.of(cx),
        };
        let icon = if place { control.icon.max(tokens.size.icon.lg) } else { control.icon };
        Sizes {
            row,
            icon,
            indent: own_indent(cx),
            mark: if sub_row { small.icon } else { icon },
            pad: if place { tokens.space.pad.roomy } else { control.pad_x },
            gap: if place { control.gap.max(tokens.space.gap.section) } else { control.gap },
            trailing_pad: tokens.space.pad.regular,
            min_label: match label_least {
                LabelLeast::Standard => MIN_LABEL_HEIGHTS * control.height,
                LabelLeast::Short => small.height,
            },
            short_label: small.height,
            thumbs: [thumbs.sm, thumbs.md, thumbs.lg],
            thumb_pad: if tight { tokens.space.gap.tight } else { tokens.space.gap.stack },
            thumb_frame: tokens.stroke.thin,
            // A standard control and the panel padding, as the old `thumb_row_min`.
            thumb_row: if tight { row } else { tokens.size.control.md + tokens.space.pad.regular },
            fits: [thumbs.fit.sm, thumbs.fit.md, thumbs.fit.lg],
            fit_pad: 2.0 * tokens.space.gap.row + tokens.stroke.thin,
            tight: tokens.space.gap.tight,
            gap_row: tokens.space.gap.row,
            card_gap: tokens.space.gap.item,
            progress_line: tokens.typography.get(TypeRole::Caption).line_height,
            line_pad,
            cell_inset: control.pad_x,
            // A text row's wrapped cell keeps the room a text row has around its line.
            cell_pad: if rows == RowHeight::Text { tokens.space.gap.tight } else { control.gap },
            handle: tokens.size.handle.sm,
            bar_inset: Vec2::new(tokens.space.gap.inline, tokens.space.pad.control),
            bar_corner: UiTokens::corner(tokens.shape.radius.sm),
            stripe: None,
            stroke: tokens.stroke,
        }
    }

    /// The width of a line `width` wide as the row lays out its parts; a hairline takes `stroke.thin`'s room.
    fn line(&self, width: StrokeWidth) -> f32 {
        match width {
            StrokeWidth::Medium => self.stroke.medium,
            StrokeWidth::Thick => self.stroke.thick,
            StrokeWidth::Heavy => self.stroke.heavy,
            _ => self.stroke.thin,
        }
    }

    /// The width a text cell of `cell` width lays its text out in.
    pub(super) fn cell_room(&self, cell: f32) -> f32 {
        (cell - 2.0 * self.cell_inset).max(0.0)
    }

    /// The thumbnail side of `thumb` scaled by `scale`: a token side, or for a custom size the scaled entered height
    /// less the padding.
    fn side(&self, thumb: ThumbSize, scale: f32) -> f32 {
        let scale = scale.max(0.0);
        match thumb {
            ThumbSize::Custom(points) => (points.length() * scale - self.thumb_pad).max(0.0),
            _ => thumb.pick(self.thumbs) * scale,
        }
    }

    /// The side of the square box a fitted thumbnail of `thumb` scaled by `scale` fits its picture into, inside the
    /// frame: a token side, or for a custom size the scaled entered height less the room around the box and the frame.
    fn fit_side(&self, thumb: ThumbSize, scale: f32) -> f32 {
        let scale = scale.max(0.0);
        match thumb {
            ThumbSize::Custom(points) => (points.length() * scale - self.fit_pad - 2.0 * self.thumb_frame).max(0.0),
            _ => thumb.pick(self.fits) * scale,
        }
    }

    /// The slot of a fitted thumbnail of `thumb` scaled by `scale` whose picture has `aspect`: the picture's longer
    /// side is the box's side, its shorter side follows in whole points (at least one), and the frame hugs it.
    fn fitted(&self, thumb: ThumbSize, aspect: ThumbAspect, scale: f32) -> Vec2 {
        let side = self.fit_side(thumb, scale);
        if side <= 0.0 {
            return Vec2::ZERO;
        }
        let ratio = aspect.of(1.0);
        let picture = if ratio >= 1.0 { Vec2::new(side, (side / ratio).round().max(1.0)) } else { Vec2::new((side * ratio).round().max(1.0), side) };
        picture + Vec2::splat(2.0 * self.thumb_frame)
    }

    /// The height of a row of its label's line alone: the row height, or in a side menu the line with its pad where that
    /// is taller. `measure` grows every other row to its line.
    fn line_row(&self, lines: LineHeights) -> f32 {
        if self.line_pad > 0.0 { self.row.max(lines.label + self.line_pad) } else { self.row }
    }

    /// The height of a row whose fitted thumbnails of `thumb` scaled by `scale` stand `high` with their frames, or the
    /// box itself when `box_high`: that and the room around it, at least the row height; a custom size is the row's
    /// scaled height itself, and a size scaled to nothing the row height.
    fn fitted_height(&self, thumb: ThumbSize, scale: f32, high: f32, box_high: bool, lines: LineHeights, detail: bool) -> f32 {
        let base = match thumb {
            ThumbSize::Custom(points) => (points.length() * scale.max(0.0)).max(lines.label),
            ThumbSize::None => self.line_row(lines),
            _ if self.fit_side(thumb, scale) <= 0.0 => self.line_row(lines),
            _ if box_high => (self.fit_side(thumb, scale) + 2.0 * self.thumb_frame + self.fit_pad).max(self.row),
            _ => (high + self.fit_pad).max(self.row),
        };
        if detail { base.max(lines.label + lines.detail + self.gap) } else { base }
    }

    /// The width of a thumbnail slot `side` high whose picture, inside the slot's frame, has `aspect`.
    fn thumb_width(&self, side: f32, aspect: ThumbAspect) -> f32 {
        let frame = 2.0 * self.thumb_frame;
        aspect.of((side - frame).max(0.0)) + frame
    }

    /// The height of a row with a thumbnail of `thumb` scaled by `scale` and, if `detail`, a detail line: the row
    /// height, the thumbnail with its padding (at least `thumb_row`), or the two lines of text, whichever is tallest. A
    /// custom size is the row's scaled height itself, at least the label's line.
    pub(super) fn height(&self, thumb: ThumbSize, scale: f32, lines: LineHeights, detail: bool) -> f32 {
        let base = match (thumb, self.side(thumb, scale)) {
            (ThumbSize::Custom(points), _) => (points.length() * scale.max(0.0)).max(lines.label),
            (_, 0.0) => self.line_row(lines),
            (_, side) => (side + self.thumb_pad).max(self.thumb_row),
        };
        if detail { base.max(lines.label + lines.detail + self.gap) } else { base }
    }
}

pub(super) fn halign(align: ColumnAlign) -> HAlign {
    match align {
        ColumnAlign::Start => HAlign::Start,
        ColumnAlign::End => HAlign::End,
    }
}

impl ListRow<'_> {
    /// The height of a tree's row with a thumbnail of `thumb` and, if `detail`, a detail line, for the item layout of a
    /// tree of such rows.
    pub fn row_height(cx: &StyleCx<'_>, thumb: ThumbSize, detail: bool) -> f32 {
        let mut row = ListRow::new(Label::default());
        (row.rows, row.role) = (RowHeight::Tree, Some(TypeRole::Body));
        let style = style_of(cx, &row);
        style.slotted().height(thumb, 1.0, row.text_lines(&style, &cx.tokens.typography), detail)
    }

    /// The height of rows `rows` high that hold one line, for a collection that measures no row: higher only where an app
    /// made the line of a label higher than a row is.
    pub(crate) fn line_height(cx: &StyleCx<'_>, rows: RowHeight) -> f32 {
        let line = style_of(cx, &ListRow::new(Label::default())).text.grown_line(TypeRole::Body, &cx.tokens.typography);
        rows.of(cx).max(line)
    }

    /// Where this row's disclosure lies when it fills `rect` under `style`, with texts `text_width` wide: the rect at
    /// which a host that owns the disclosure part (`disclosure_by_host`) declares it. `None` for a row without one.
    pub fn disclosure_at(&self, style: &ListRowStyle, rect: Rect, rtl: bool, text_width: &dyn Fn(&TextRun<'_>) -> f32) -> Option<Rect> {
        let sizes = style.slotted();
        let widths = self.widths(&sizes, &style.detail, text_width);
        self.place(&sizes, &widths, rect, rtl).disclosure
    }
}

/// A trailing item's width where the row has room, the least it narrows to, and whether it drops out for room.
#[derive(Clone, Copy)]
pub(super) struct ItemWidth {
    pub(super) width: f32,
    pub(super) least: f32,
    pub(super) optional: bool,
    /// The width of the item's short form (`ListRow::trailing_short`), the width the row gives it when the label lacks
    /// room for the full forms.
    pub(super) short: Option<f32>,
}

/// The measured widths a row is placed by.
pub(super) struct Widths {
    /// The trailing items' widths.
    pub(super) items: Vec<ItemWidth>,
    /// The leading text's slot.
    pub(super) lead: Option<f32>,
    /// The label's own text width when trailing items follow the label or further shortcuts can show.
    pub(super) label_text: Option<f32>,
}

/// The run of a leading text, without its colour.
pub(super) fn lead_run<'t>(text: &'t Label, look: &TextLook, role: TypeRole) -> TextRun<'t> {
    TextRun::new(text.as_str()).look(look).role(role)
}

/// The cells of a row that lead and trail its label band.
struct Bands {
    lead: f32,
    trail: f32,
    /// Index into `toggles`, the cell's rect, whether it leads.
    toggles: Vec<(usize, Rect, bool)>,
    /// Index into `texts`, the column's position in the row's cells, the cell's rect, whether it leads.
    texts: Vec<(usize, usize, Rect, bool)>,
    /// Index into `statuses`, the column's position in the row's cells, the cell's rect.
    statuses: Vec<(usize, usize, Rect)>,
}

/// Where the pieces of a status cell lie in its cell, in reading order: the tone icon's slot, the text and the action
/// link.
pub(super) struct StatusSlots {
    pub(super) icon: Option<Rect>,
    pub(super) text: Rect,
    pub(super) action: Option<Rect>,
}

/// The framework link a status cell's action is: the face of its part, in the cell's type role and cut at its end
/// where the slot is short.
pub(super) fn action_link(text: &Label, look: &TextLook) -> Link {
    Link::new(text.clone()).set_in(look).wrap(Wrap::Elide)
}

/// Where the parts of a row lie in its rect.
pub(super) struct Placed {
    pub(super) toggles: Vec<(usize, Rect)>,
    /// The text cells by index into `texts`, with the column's position in the row's cells.
    pub(super) texts: Vec<(usize, usize, Rect)>,
    /// The status cells by index into `statuses`, with the column's position in the row's cells.
    pub(super) statuses: Vec<(usize, usize, Rect)>,
    pub(super) dividers: Vec<f32>,
    pub(super) disclosure: Option<Rect>,
    /// The row's content past its leading toggle cells and before its trailing ones.
    pub(super) band: Rect,
    pub(super) marker: Option<Rect>,
    /// The mark column of an option of a value list.
    pub(super) check: Option<Rect>,
    pub(super) icon: Option<Rect>,
    pub(super) first: Option<Rect>,
    pub(super) extras: Vec<(Rect, Option<Rect>)>,
    pub(super) label: Rect,
    pub(super) chip: Option<Rect>,
    pub(super) items: Vec<Option<Rect>>,
    /// The texts with a short form show it: the label lacked room for the full forms.
    pub(super) short: bool,
    /// The row's least width: the label at its least, the required items at theirs.
    pub(super) min_width: f32,
    /// The row's least width with every trailing item, optional ones included, at its width where the row has room.
    pub(super) ideal_width: f32,
}

impl ListRow<'_> {
    fn thumb_side(&self, sizes: &Sizes) -> f32 {
        sizes.side(self.thumb, self.thumb_scale)
    }

    /// Whether the detail takes a second line: a heading shows it at the end of the label's line, and a row with
    /// `detail_after` right after the label.
    pub(super) fn detail_line(&self) -> bool {
        self.detail.is_some() && !self.heading && !self.detail_inline()
    }

    /// The detail that follows the label on its line (`detail_after`).
    pub(super) fn detail_after_label(&self) -> Option<&Label> {
        self.detail.as_ref().filter(|_| self.detail_inline())
    }

    /// `detail_after` takes effect: a heading keeps its detail at the line's end, and a row of document text or a row
    /// whose label column holds a cell field keeps it on the second line.
    fn detail_inline(&self) -> bool {
        self.detail_after && !self.heading && self.document.is_none() && !self.label_has_field()
    }

    /// Whether the leading part holds thumbnails; without a first thumbnail or a thumbnail side none are placed.
    pub(super) fn shows_thumbs(&self, sizes: &Sizes) -> bool {
        let side = if self.fit.is_some() { sizes.fit_side(self.thumb, self.thumb_scale) } else { self.thumb_side(sizes) };
        self.first.is_some() && side > 0.0
    }

    pub(super) fn shows_icon(&self, sizes: &Sizes) -> bool {
        self.icon.is_some() && self.lead.is_none() && self.lead_paint.is_none() && !self.shows_thumbs(sizes)
    }

    /// The look of the label: a muted column's when the label's column reads muted.
    pub(super) fn label_look<'s>(&self, style: &'s ListRowStyle) -> &'s TextLook {
        // Few rows have a muted column, and finding the label's compares every column of the row.
        let muted = !self.muted.is_empty() && self.label_column(&self.cells).is_some_and(|column| self.muted.contains(column));
        if muted { &style.cell_muted } else { &style.text }
    }

    /// The heights of this row's lines of text under `style`.
    pub(super) fn text_lines(&self, style: &ListRowStyle, sizes: &TypeTokens) -> LineHeights {
        LineHeights { label: self.label_look(style).line_height(sizes), detail: style.detail.line_height(sizes) }
    }

    /// The height of this row: as for any thumbnail row, or with fitted thumbnails (`thumb_fit`) as tall as its tallest
    /// picture, or its box (`thumb_box_high`), and the room around it.
    pub(super) fn height(&self, sizes: &Sizes, lines: LineHeights) -> f32 {
        if self.fit.is_none() {
            return sizes.height(self.thumb, self.thumb_scale, lines, self.detail_line());
        }
        let high = self.thumb_sizes(sizes).iter().map(|size| size.y).fold(0.0, f32::max);
        sizes.fitted_height(self.thumb, self.thumb_scale, high, self.fit_box_high, lines, self.detail_line())
    }

    /// The slot sizes of the first thumbnail and each extra one, in order, frames included.
    pub(super) fn thumb_sizes(&self, sizes: &Sizes) -> Vec<Vec2> {
        let first = self.thumb_size(sizes);
        let extra = |thumb: &Thumb<'_>| match self.fit {
            Some(fit) => sizes.fitted(self.thumb, thumb.aspect.unwrap_or(fit), self.thumb_scale),
            None => first,
        };
        std::iter::once(first).chain(self.extras.iter().map(extra)).collect()
    }

    /// The size of a row that is its thumbnails (`thumbnails_only`): the leading part wide, a thumbnail high, with the
    /// room for the frame round its targeted thumbnails on every side.
    pub(super) fn thumbs_extent(&self, sizes: &Sizes, widths: &Widths) -> Vec2 {
        let high = self.thumb_sizes(sizes).iter().map(|size| size.y).fold(0.0, f32::max);
        Vec2::splat(2.0 * self.target_room(sizes)) + Vec2::new(self.leading(sizes, widths).unwrap_or(0.0), high)
    }

    /// The room on each side of a row's thumbnails that the frame round its targeted thumbnails takes, which lies
    /// outside them: the brackets' outset and half their line, or the ring's outset with its line inside; 0 when the
    /// row shows no targeted thumbnail. A `thumbnails_only` row keeps this room, so the row's clip does not cut the
    /// frame. Reserve the outset in whole points, plus half a point for placement rounding a thumbnail origin in
    /// either direction. Measurement and placement use this same room, including for fractional thumbnail sizes.
    pub(super) fn target_room(&self, sizes: &Sizes) -> f32 {
        let targeted = self.shows_thumbs(sizes) && (0..=self.extras.len()).any(|at| self.targets.contains(target_at(at)));
        if !targeted {
            return 0.0;
        }
        let room = match self.target_look {
            ThumbTargetLook::Brackets => sizes.tight + sizes.line(StrokeWidth::Medium) / 2.0,
            ThumbTargetLook::Ring => sizes.tight.max(2.0 * sizes.thumb_frame),
        };
        room.ceil() + 0.5
    }

    /// The width of the leading part: every thumbnail and what is between them, the leading text's slot, or the icon;
    /// `None` for a row with none of them.
    fn leading(&self, sizes: &Sizes, widths: &Widths) -> Option<f32> {
        if self.shows_thumbs(sizes) {
            let slots = self.thumb_sizes(sizes);
            let between = |extra: &Thumb<'_>| if extra.link.is_some() { sizes.icon } else { sizes.gap };
            Some(slots[0].x + self.extras.iter().zip(&slots[1..]).map(|(extra, slot)| slot.x + between(extra)).sum::<f32>())
        } else if let Some(lead) = widths.lead {
            Some(lead)
        } else {
            (self.icon.is_some() || self.lead_paint.is_some()).then_some(sizes.icon)
        }
    }

    /// Takes the toggle columns, their keys, the ones that do not flip in this row, the columns' alignments and cuts and
    /// the press the collection holds on the row from the facts it recorded for this row: an end-aligned column's text
    /// ends at the cell's end (mirrored in a right-to-left interface), a numeric column's figures are tabular and a
    /// line too long for its cell is cut as its column says.
    pub(super) fn adopt_facts(&mut self, env: &EnvView<'_>, id: egui::Id) {
        if let Some(facts) = env.facts_of(id) {
            self.toggle_columns.clone_from(&facts.toggles);
            self.toggle_keys.clone_from(&facts.toggle_keys);
            self.closed_toggles.clone_from(&facts.closed_toggles);
            self.aligns = facts.aligns.iter().map(|(key, align, tabular, wrap)| (key.clone(), halign(*align), *tabular, *wrap)).collect();
            if self.pressed.is_none() {
                self.pressed.clone_from(&facts.pressed);
            }
            self.menu_open |= facts.menu_open;
        }
    }

    /// Hands the collection this row's toggle cells, so its cell nodes read their names and roles and go under the
    /// row's cell nodes.
    pub(super) fn record_toggle_names(&self, cx: &PartsCx<'_, Self>) {
        let words = cx.words::<ListWords>();
        let label = cx.resolved.label;
        let id = cx.resolved.id;
        // A row without a node, or a spacer, reports no cell nodes: the collection's node goes under the row's.
        let cells = self.node && !self.spacer;
        let names = self
            .toggles
            .iter()
            .enumerate()
            .map(|(at, toggle)| RowToggle {
                column: toggle.column.clone(),
                name: named(toggle.name_pattern(&words), label),
                mixed: toggle.state == ToggleState::Mixed,
                check_box: toggle.check_box,
                cell: if cells { crate::runtime::access::sub_node_id(id, TOGGLE_CELL.at(at as u64)) } else { id },
                key: toggle.key.clone(),
                // `toggle_parts` tips every cell: with its own tooltip, its column's key, or its name.
                tipped: true,
            })
            .collect();
        crate::contract::put_toggle_names(cx.ui.ctx(), cx.resolved.id, names);
    }

    /// How the wrapped lines fit: all of them, or cut after `line_limit`.
    pub(super) fn lines_wrap(&self) -> Wrap {
        self.line_limit.map_or(Wrap::Wrap, Wrap::Clamp)
    }

    /// The width and height of this row's first thumbnail, frame included.
    pub(super) fn thumb_size(&self, sizes: &Sizes) -> Vec2 {
        if let Some(fit) = self.fit {
            return sizes.fitted(self.thumb, fit, self.thumb_scale);
        }
        let side = self.thumb_side(sizes);
        Vec2::new(sizes.thumb_width(side, self.thumb_aspect), side)
    }

    /// The height the line of components under the text takes with the gap above it; 0 without one.
    pub(super) fn below_height(&self, sizes: &Sizes) -> f32 {
        self.below.iter().filter_map(|below| below.size).map(|size| sizes.gap + size.ideal.y).fold(0.0, f32::max)
    }

    /// The width of the line of components under the text, with the gaps between them.
    pub(super) fn below_width(&self, sizes: &Sizes) -> f32 {
        let (count, width) =
            self.below.iter().filter_map(|below| below.size).fold((0usize, -0.0_f32), |(count, width), size| (count + 1, width + size.ideal.x));
        width + sizes.gap * count.saturating_sub(1) as f32
    }

    /// The height of the progress line, a caption line at the bottom of the label band, or the height of the component
    /// at its end where that is taller; 0 without progress.
    pub(super) fn progress_line(&self, sizes: &Sizes) -> f32 {
        if self.progress.is_some() { sizes.progress_line.max(self.progress_field_size().y) } else { 0.0 }
    }

    /// The measured size of the component at the end of the progress line; zero without one.
    fn progress_field_size(&self) -> Vec2 {
        self.progress_field.as_ref().and_then(|field| field.size).map_or(Vec2::ZERO, |size| size.ideal)
    }

    /// The width the component at the end of the progress line takes from the bar, with the gap before it.
    pub(super) fn progress_field_width(&self, sizes: &Sizes) -> f32 {
        let width = self.progress_field_size().x;
        if width > 0.0 { width + sizes.gap } else { 0.0 }
    }

    /// The progress line in the label band, for wrapped lines `wrapped` high as `text_block` takes them: the band's bottom
    /// line, or on a card the line between the label and the detail.
    fn progress_row(&self, label: Rect, sizes: &Sizes, lines: LineHeights, wrapped: f32) -> Rect {
        let line = self.progress_line(sizes);
        let top = match self.progress_layout {
            ProgressLayout::Line => label.bottom() - line,
            ProgressLayout::Card => self.text_block(label, sizes, lines, wrapped).1 + self.label_height(lines),
        };
        Rect::from_x_y_ranges(label.x_range(), top..=top + line)
    }

    /// The part of the progress line the bar takes: all of it, less the component at its end edge and the gap before
    /// that, with the bar's caption line centred in the line's height.
    pub(super) fn progress_band(&self, label: Rect, sizes: &Sizes, lines: LineHeights, wrapped: f32, rtl: bool) -> Rect {
        let row = self.progress_row(label, sizes, lines, wrapped);
        let field = self.progress_field_width(sizes).min(row.width());
        let x = if rtl { row.left() + field..=row.right() } else { row.left()..=row.right() - field };
        let top = row.center().y - sizes.progress_line / 2.0;
        Rect::from_x_y_ranges(x, top..=top + sizes.progress_line.min(row.height()))
    }

    /// Where the component at the end of the progress line stands: at the line's end edge, centred in its height, as
    /// wide as it measures up to the line's width; `None` without one or without progress.
    pub(super) fn progress_field_rect(&self, label: Rect, sizes: &Sizes, lines: LineHeights, wrapped: f32, rtl: bool) -> Option<Rect> {
        self.progress?;
        let size = self.progress_field.as_ref()?.size?.ideal;
        let row = self.progress_row(label, sizes, lines, wrapped);
        let width = size.x.min(row.width());
        let x = if rtl { row.left() } else { row.right() - width };
        Some(Rect::from_min_size(Pos2::new(x, row.center().y - size.y / 2.0), Vec2::new(width, size.y)))
    }

    /// The label's line, or its field's height.
    pub(super) fn label_height(&self, lines: LineHeights) -> f32 {
        self.label_field.as_ref().and_then(|field| field.size).map_or(lines.label, |size| size.ideal.y)
    }

    /// The label band above the progress line, and the top of the label, detail and wrapped lines centred in it
    /// together, for wrapped lines `wrapped` high with the gap above them; under `LeadAlign::Top` the block starts as
    /// far below the band's top as the lead lines do. On a card the progress line is in the block, between the label
    /// and the detail.
    pub(super) fn text_block(&self, label: Rect, sizes: &Sizes, lines: LineHeights, wrapped: f32) -> (Rect, f32) {
        let (under, between) = match self.progress_layout {
            ProgressLayout::Line => (self.progress_line(sizes), 0.0),
            ProgressLayout::Card => (0.0, self.progress_line(sizes)),
        };
        let band = Rect::from_x_y_ranges(label.x_range(), label.top()..=label.bottom() - under);
        let detail = if self.detail_line() { lines.detail } else { 0.0 };
        let block = self.label_height(lines) + between + detail + wrapped;
        let centred = ((band.height() - block) / 2.0).max(0.0);
        let top = if self.lead.as_ref().is_some_and(|column| column.align == LeadAlign::Top) { centred.min(sizes.gap / 2.0) } else { centred };
        (band, band.top() + top)
    }

    /// The levels of indent: a leaf inside a group indents one more level, past its parent's disclosure column.
    fn steps(&self) -> usize {
        // A sub-row's indent comes before its toggle cells (`sub_steps`); its label follows them.
        if self.sub_row {
            return 0;
        }
        self.depth.map_or(0, |depth| tree_steps(depth, !self.passes_disclosure()))
    }

    /// Whether the row's indent passes its parent's disclosure column: a nested leaf, except in a list whose rows have
    /// no such column ([`TreeLeaves::NoDisclosure`]).
    fn passes_disclosure(&self) -> bool {
        self.group.is_none() && self.leaves != TreeLeaves::NoDisclosure
    }

    /// Whether the row's label elides before its indent narrows: a nested row of a list without disclosures
    /// ([`TreeLeaves::NoDisclosure`]) whose label band holds nothing but text that elides. A rename editor, a component,
    /// a progress bar or wrapped lines there keep the label's least width.
    fn keeps_indent(&self) -> bool {
        self.leaves == TreeLeaves::NoDisclosure && self.depth.is_some_and(|depth| depth > 0) && self.name_elides()
    }

    /// Whether the label band holds nothing but text that elides.
    fn name_elides(&self) -> bool {
        let component = self.renaming || self.label_field.is_some() || self.label_has_field();
        !component && self.progress.is_none() && self.below.is_empty() && self.lines.is_none()
    }

    /// How far the row's indent of `full` shrinks, and the least width of its label, whose own floor is `floor`. The
    /// indent, the label and the trailing items share `room`, of which the items and their gaps take at least `items`.
    fn indent_unit(&self, sizes: &Sizes, full: f32, floor: f32, room: f32, items: f32) -> (ShrinkUnit, f32) {
        // The indent that gives way last, and the label it leaves room for: the whole one beside a short label, or with
        // `level_indent` the one the row has without its items, for which the label gives way whole.
        let short_label = sizes.min_label.min(sizes.short_label);
        let (held, label) = if self.level_indent && self.name_elides() {
            let alone = if self.keeps_indent() { short_label } else { sizes.min_label };
            (full.min((room - alone).max(0.0)), 0.0)
        } else if self.keeps_indent() {
            (full, short_label)
        } else {
            return (ShrinkUnit::new(full, 0.0), floor);
        };
        // The indent keeps the width it has beside the items at their least and that label, so the items and then the
        // label give way before it and every level keeps its step.
        let left = room - items;
        let indent = held.min((left - label).max(0.0));
        (ShrinkUnit::new(indent, indent), floor.min((left - indent).max(label)))
    }

    /// Whether the row holds the disclosure column: a group, and under [`TreeLeaves::Aligned`] a top-level leaf, whose
    /// column stays empty. The column is room the label never gives up, as an indent does.
    fn keeps_disclosure(&self) -> bool {
        self.group.is_some() || (self.leaves == TreeLeaves::Aligned && self.depth == Some(0) && !self.sub_row)
    }

    /// The widths of the trailing items and the leading text's slot: as `text_width` measures a text, the icon side for
    /// icons and parts, and a hosted component's measured width. The leading text is set as `detail`, in its own role.
    pub(super) fn widths(&self, sizes: &Sizes, detail: &TextLook, text_width: &dyn Fn(&TextRun<'_>) -> f32) -> Widths {
        let width = |item: &TrailingItem| match item {
            TrailingItem::Text { text, strong, .. } => text_width(&trailing_run(text, *strong)),
            TrailingItem::Part { face: TrailingFace::Strong(text), .. } => text_width(&trailing_run(text, true)),
            TrailingItem::Icon { .. } | TrailingItem::Part { .. } => sizes.icon,
            TrailingItem::Hosted(hosted) => hosted.size.map_or(0.0, |size| size.ideal.x),
        };
        let least = |item: &TrailingItem, width: f32| match item {
            TrailingItem::Hosted(hosted) => hosted.size.map_or(width, |size| size.least.min(width)),
            _ => width,
        };
        let items = self
            .trailing
            .iter()
            .map(|trailing| {
                let width = width(&trailing.item);
                let short = match &trailing.item {
                    TrailingItem::Text { short: Some(_), .. } => Some(sizes.icon),
                    _ => None,
                };
                ItemWidth { width, least: least(&trailing.item, width), optional: trailing.optional, short }
            })
            .collect();
        let lead = self.lead.as_ref().map(|column| {
            let widest = column.widest_run(detail, self.lead_role);
            column.lines.iter().fold(text_width(&widest), |width, line| match line {
                super::LeadLine::Text(_) | super::LeadLine::Time(_) => width,
                super::LeadLine::Field(field) => width.max(field.size.map_or(0.0, |size| size.least)),
            })
        });
        Widths { items, lead, label_text: None }
    }

    /// The room a `StripeLook::Bar` stripe takes before the label: its inset and its width. An `Edge` stripe takes none.
    pub(super) fn stripe_room(&self, sizes: &Sizes) -> f32 {
        match self.stripe {
            Some((_, width)) if sizes.stripe.unwrap_or(self.stripe_look) == StripeLook::Bar => sizes.bar_inset.x + sizes.line(width),
            _ => 0.0,
        }
    }

    /// The indent a row asks for before it gives way to the label's least width.
    pub(super) fn indent_full(&self, sizes: &Sizes) -> f32 {
        // A leaf's extra step (`tree_steps`) passes its parent's disclosure column, an icon slot wide; the others are
        // levels.
        let steps = self.steps();
        let past_disclosure = usize::from(steps > 0 && self.passes_disclosure());
        // A fitted thumbnail's clip room is its marker column alone (`place_in`).
        let clip_step = usize::from(self.clipped && self.fit.is_none());
        (steps - past_disclosure + clip_step) as f32 * sizes.indent + past_disclosure as f32 * sizes.icon
    }

    /// The column no text or toggle cell claims and the row does not keep empty, which holds the label.
    pub(super) fn label_column<'c>(&self, cells_of: &'c [(ColumnKey, Rect)]) -> Option<&'c ColumnKey> {
        let claimed = |key: &ColumnKey| {
            self.toggle_columns.contains(key)
                || self.kept_columns.contains(key)
                || self.toggles.iter().any(|toggle| toggle.column == *key)
                || self.texts.iter().any(|text| text.column == *key)
                || self.statuses.iter().any(|status| status.column == *key)
        };
        cells_of.iter().map(|(key, _)| key).find(|key| !claimed(key))
    }

    /// The positions in `cells_of` of the label column and of the first and last column the label band spans: its
    /// own and every toggle column between it and the nearest cell the row fills or keeps (`keep_column`) on each side.
    /// A row lays out only those toggle columns, as a heading row without toggles starts at the row's start; a row
    /// `in_label_column` spans none before its label column.
    pub(super) fn label_span(&self, cells_of: &[(ColumnKey, Rect)]) -> Option<(usize, usize, usize)> {
        let label = self.label_column(cells_of)?;
        let at = cells_of.iter().position(|(key, _)| key == label)?;
        let open = |position: &usize| {
            let key = &cells_of[*position].0;
            self.toggle_columns.contains(key) && !self.kept_columns.contains(key) && !self.toggles.iter().any(|toggle| toggle.column == *key)
        };
        let first = if self.in_label_column { at } else { (0..at).rev().take_while(open).last().unwrap_or(at) };
        let last = (at + 1..cells_of.len()).take_while(open).last().unwrap_or(at);
        Some((at, first, last))
    }

    /// The offsets from the reading start of the row of the label band's near edge and of what lies past its far
    /// edge (the band spans the columns of `label_span`), and the toggle cells and text cells with whether each
    /// leads. A cell leads when it displays before the label column. A row without columns keeps the whole width for
    /// the label band; a row whose columns are all claimed (a list of toggle columns only) has its label band past
    /// the last column, and every cell leads.
    fn bands(&self, cells_of: &[(ColumnKey, Rect)], rect: Rect, rtl: bool) -> Bands {
        let start = if rtl { rect.right() } else { rect.left() };
        let span = |cell: Rect| {
            let (a, b) = (if rtl { start - cell.left() } else { cell.left() - start }, if rtl { start - cell.right() } else { cell.right() - start });
            (a.min(b), a.max(b))
        };
        let label = self.label_span(cells_of);
        let label_at = label.map(|(at, ..)| at);
        let (lead, trail) = match label {
            Some((_, first, last)) => {
                let spans = cells_of[first..=last].iter().map(|(_, cell)| span(*cell));
                let (near, far) = spans.fold((f32::INFINITY, f32::NEG_INFINITY), |(near, far), (a, b)| (near.min(a), far.max(b)));
                (near, (rect.width() - far).max(0.0))
            }
            None => (cells_of.iter().map(|(_, cell)| span(*cell).1).fold(0.0, f32::max), 0.0),
        };
        let leads = |position: usize| label_at.is_none_or(|at| position < at);
        let mut toggles = Vec::new();
        for (at, toggle) in self.toggles.iter().enumerate() {
            let Some(position) = cells_of.iter().position(|(column, _)| *column == toggle.column) else { continue };
            toggles.push((at, cells_of[position].1, leads(position)));
        }
        let mut texts = Vec::new();
        for (at, text) in self.texts.iter().enumerate() {
            let Some(position) = cells_of.iter().position(|(column, _)| *column == text.column) else { continue };
            texts.push((at, position, cells_of[position].1, leads(position)));
        }
        let mut statuses = Vec::new();
        for (at, status) in self.statuses.iter().enumerate() {
            let Some(position) = cells_of.iter().position(|(column, _)| *column == status.column) else { continue };
            statuses.push((at, position, cells_of[position].1));
        }
        Bands { lead, trail, toggles, texts, statuses }
    }

    /// The pieces of the status cell `at` in its `cell`, inset as a text cell's text is, for a text in
    /// `look` as `measure` measures the text and the action's link. The action keeps its whole width where the cell has
    /// room for it; the text takes what the icon and the action leave and is cut there.
    pub(super) fn status_slots(&self, at: usize, cell: Rect, sizes: &Sizes, rtl: bool, look: &TextLook, measure: StatusMeasure<'_>) -> StatusSlots {
        let StatusMeasure { text_width, action_width } = measure;
        let status = &self.statuses[at].status;
        let room = Flow::new(cell, rtl).span(sizes.cell_inset, sizes.cell_room(cell.width()));
        let flow = Flow::new(room, rtl);
        let icon = crate::notices::tone_icon(status.tone).map(|_| flow.span(0.0, sizes.icon.min(room.width())));
        let from = icon.map_or(0.0, |icon| icon.width() + sizes.gap).min(room.width());
        let action = status.action.as_ref().map(|action| action_width(action).min((room.width() - from).max(0.0)));
        let free = (room.width() - from - action.map_or(0.0, |width| width + sizes.gap)).max(0.0);
        let text = text_width(&TextRun::new(status.text.as_str()).look(look)).min(free);
        StatusSlots {
            icon,
            text: flow.span(from, text),
            action: action.map(|width| flow.span(from + text + if text > 0.0 { sizes.gap } else { 0.0 }, width)),
        }
    }

    /// The alignment of a column's text, whether its figures are tabular and how a line too long for its cell is cut.
    pub(super) fn align_of(&self, column: &ColumnKey) -> (HAlign, bool, Wrap) {
        self.aligns
            .iter()
            .find(|(key, ..)| key == column)
            .map_or((HAlign::Start, false, Wrap::Elide), |(_, align, numeric, cut)| (*align, *numeric, *cut))
    }

    /// Where the thumbnail status badge lies: a status-icon-sized square inside the first thumbnail at its end-bottom corner
    /// (mirrored in a right-to-left interface), so it adds no height. `None` without a status or a thumbnail.
    pub(super) fn badge_slot(&self, placed: &Placed, sizes: &Sizes, rtl: bool) -> Option<Rect> {
        let thumb = placed.first.filter(|_| self.thumb_status.is_some())?;
        let side = sizes.mark.min(thumb.width()).min(thumb.height());
        let x = if rtl { thumb.left() } else { thumb.right() - side };
        Some(Rect::from_min_size(Pos2::new(x, thumb.bottom() - side), Vec2::splat(side)))
    }

    /// The look of the text cell of `column`.
    pub(super) fn cell_look<'s>(&self, style: &'s ListRowStyle, column: &ColumnKey) -> &'s TextLook {
        if self.muted.contains(column) { &style.cell_muted } else { &style.cell }
    }

    /// The look the text cell `at` is set in. A selectable cell's letters are the text a copy gives, so its look's letter
    /// case does not apply.
    pub(super) fn cell_text_look<'s>(&self, style: &'s ListRowStyle, at: usize) -> Cow<'s, TextLook> {
        let look = self.cell_look(style, &self.texts[at].column);
        if self.cell_selects(at) { look.as_written() } else { Cow::Borrowed(look) }
    }

    /// The empty room above the row's content: `space_above`'s gap, and a job card's.
    pub(super) fn room_above(&self, sizes: &Sizes) -> f32 {
        let above = if self.space_above { sizes.gap_row } else { 0.0 };
        above + if self.progress_layout == ProgressLayout::Card { sizes.card_gap } else { 0.0 }
    }

    pub(super) fn place(&self, sizes: &Sizes, widths: &Widths, rect: Rect, rtl: bool) -> Placed {
        let above = self.room_above(sizes);
        if above <= 0.0 {
            return self.place_in(&self.cells, sizes, widths, rect, rtl);
        }
        let below = |rect: Rect| Rect::from_min_max(Pos2::new(rect.left(), (rect.top() + above).min(rect.bottom())), rect.max);
        let cells: Vec<_> = self.cells.iter().map(|(column, rect)| (column.clone(), below(*rect))).collect();
        self.place_in(&cells, sizes, widths, below(rect), rtl)
    }

    pub(super) fn place_in(&self, columns: &[(ColumnKey, Rect)], sizes: &Sizes, widths: &Widths, rect: Rect, rtl: bool) -> Placed {
        // A row that is its thumbnails has no label room or trailing room, and no padding but the room for the frame
        // round its targeted thumbnails.
        let bare;
        let sizes = if self.thumbnails_only {
            bare = Sizes { pad: self.target_room(sizes), min_label: 0.0, trailing_pad: 0.0, ..*sizes };
            &bare
        } else {
            sizes
        };
        let full = &widths.items;
        let moved;
        let cells_of = if self.sub_row {
            let toggle = |key: &ColumnKey| self.toggle_columns.contains(key) || self.toggles.iter().any(|toggle| toggle.column == *key);
            let mut cells = columns.to_vec();
            craft_behavior::sub_row_cells(&mut cells, toggle, self.sub_steps as f32 * sizes.indent, rtl);
            moved = cells;
            &moved[..]
        } else {
            columns
        };
        let Bands { lead, trail, toggles: cells, texts, statuses } = self.bands(cells_of, rect, rtl);
        let flow = Flow::new(rect, rtl);
        let band_width = (rect.width() - lead - trail).max(0.0);
        let band = flow.span(lead, band_width);
        let inner = Flow::new(band, rtl);
        let leading = self.leading(sizes, widths);
        let leading_width = leading.map_or(0.0, |side| side + sizes.gap);
        let disclosure = if self.keeps_disclosure() { sizes.icon } else { 0.0 };
        let marker = match () {
            _ if !self.clipped => 0.0,
            // A fitted thumbnail moves right by half its box, its frame included, and the clip arrow stands in that room.
            _ if self.fit.is_some() => ((sizes.fit_side(self.thumb, self.thumb_scale) + 2.0 * sizes.thumb_frame) / 2.0).floor().max(sizes.icon),
            _ => sizes.icon,
        };
        let check = if self.check.is_some() { sizes.icon + sizes.gap } else { 0.0 };
        // A table's leading label column holds the chip at the cell's start, before the indent, in every row; else the
        // chip leads the label after the indent.
        // A table's chip strip holds the chip outside every column, so it takes no room here.
        let chip_room = if !self.chip_strip && (self.chip_column || self.label_chip.is_some()) { sizes.icon + sizes.gap } else { 0.0 };
        let (lead_chip, chip_width) = if self.chip_column { (chip_room, 0.0) } else { (0.0, chip_room) };
        let column = disclosure + marker + check + chip_width;
        let base = sizes.pad + lead_chip + self.stripe_room(sizes);
        let indent_full = self.indent_full(sizes);
        let end = band_width - sizes.trailing_pad;
        let required = |items: &[ItemWidth]| -> f32 { items.iter().filter(|item| !item.optional).map(|item| item.width + sizes.gap).sum() };
        // The short forms take over together once the full forms leave the label less than its least width.
        let short =
            full.iter().any(|item| item.short.is_some()) && end - required(full) - (base + indent_full + column + leading_width) < sizes.min_label;
        let shortened: Vec<ItemWidth>;
        let items: &[ItemWidth] = if short {
            shortened = full.iter().map(|item| item.short.map_or(*item, |width| ItemWidth { width, least: width, ..*item })).collect();
            &shortened
        } else {
            full
        };
        let required = required(items);
        let mut used = required;
        let mut kept: Vec<bool> = items.iter().map(|item| !item.optional).collect();
        let mut label_floor = sizes.min_label;
        let whole_label = widths.label_text.unwrap_or(label_floor).max(label_floor);
        let whole_label = match &self.document {
            // The centred label below has the same inset at both ends, so it fits whole only with half of the free room
            // before it and half after it.
            Some(rows) if rows.align == HAlign::Center => {
                let start = base + indent_full + column + leading_width;
                let inset = (band_width - whole_label) / 2.0;
                if start > inset { f32::INFINITY } else { band_width - inset - start }
            }
            _ => whole_label,
        };
        // Optional items fit at their least beside the required items at their full widths.
        // Keeping a further shortcut reserves room for the whole label from then on.
        for (at, item) in items.iter().enumerate() {
            if !item.optional {
                continue;
            }
            let label = if self.chord_items.iter().any(|(index, _)| *index == at) { whole_label } else { label_floor };
            if end - (used + item.least + sizes.gap) - (base + indent_full + column + leading_width) >= label {
                kept[at] = true;
                used += item.least + sizes.gap;
                label_floor = label;
            }
        }
        // Reserve the label's room while shrinking the kept items and indent by the same share of what each can give.
        let mut units: Vec<ShrinkUnit> =
            items.iter().zip(&kept).filter(|(_, kept)| **kept).map(|(item, _)| ShrinkUnit::new(item.width, item.least)).collect();
        let gaps = units.len() as f32 * sizes.gap;
        let before_label = base + column + leading_width;
        let items_least = gaps + units.iter().map(|unit| unit.least).sum::<f32>();
        let (indent_unit, least_label) = self.indent_unit(sizes, indent_full, label_floor, end - before_label, items_least);
        units.push(indent_unit);
        let mut given = shrink_widths(&units, before_label + least_label + gaps, end, ShrinkOrder::Even);
        let indent_given = given.pop().unwrap_or(0.0);
        let used = gaps + given.iter().sum::<f32>();
        let label_end = end - used;
        // A row without columns keeps its label's least width and runs past its end, where the collection clips it; a
        // label column's cell is the label's hard end, so it elides there instead of running into the next column.
        let in_cell = self.label_span(cells_of).is_some();
        let overflow = if in_cell { 0.0 } else { (before_label + least_label - label_end).max(0.0) };
        let label_end = label_end + overflow;
        let indent = indent_given.min((label_end - before_label - least_label).max(0.0));
        let label_start = base + indent + column + leading_width;
        // A row whose trailing items follow its label stands them a gap past the label's text, while they fit before the
        // end; the label keeps the room up to them.
        let shift = match widths.label_text.filter(|_| self.trailing_after_label && used > 0.0) {
            Some(text) => (label_end - (label_start + text)).max(0.0),
            None => 0.0,
        };
        let label_end = label_end - shift;
        let mut from_end = shift;
        let mut given = given.into_iter();
        let items = kept
            .iter()
            .map(|kept| {
                kept.then(|| {
                    let width = given.next().unwrap_or(0.0);
                    let start = end - from_end - width + overflow;
                    from_end += width + sizes.gap;
                    inner.span(start, width)
                })
            })
            .collect();
        let column_start = base + indent + if self.leading_first { leading_width } else { 0.0 };
        let leading_start = base + indent + if self.leading_first { 0.0 } else { column };
        let disclosure_rect = self.group.is_some().then(|| inner.span(column_start, disclosure));
        let marker_rect = (marker > 0.0).then(|| inner.span(column_start + disclosure, marker));
        let check_rect = (check > 0.0).then(|| inner.span(column_start + disclosure + marker, sizes.icon));
        let chip_at = if self.chip_column { sizes.pad } else { column_start + disclosure + marker + check };
        let chip = self.label_chip.as_ref().map(|_| if self.chip_strip { flow.span(sizes.pad, sizes.icon) } else { inner.span(chip_at, sizes.icon) });
        let mut at = leading_start;
        let (mut icon, mut first, mut extras) = (None, None, Vec::new());
        match leading {
            Some(_) if self.shows_thumbs(sizes) => {
                let slots = self.thumb_sizes(sizes);
                // Centred in the row on whole points, so an odd-sized picture doesn't straddle a pixel.
                let place = |x: f32, size: Vec2| Rect::from_min_size((inner.span(x, size.x).center() - size / 2.0).round(), size);
                first = Some(place(at, slots[0]));
                at += slots[0].x;
                for (extra, size) in self.extras.iter().zip(&slots[1..]) {
                    let link = extra.link.is_some().then(|| inner.span(at, sizes.icon));
                    at += if link.is_some() { sizes.icon } else { sizes.gap };
                    extras.push((place(at, *size), link));
                    at += size.x;
                }
            }
            Some(width) => icon = Some(inner.span(at, width)),
            None => {}
        }
        let toggles = cells.iter().map(|(at, cell, _)| (*at, *cell)).collect();
        let texts = texts.iter().map(|(at, position, cell, _)| (*at, *position, *cell)).collect();
        // A column's line stays at the column's own edge where a sub-row's toggle cell moved out of it.
        let dividers = cells
            .iter()
            .filter(|(_, _, leading)| *leading)
            .filter_map(|(at, ..)| columns.iter().find(|(column, _)| *column == self.toggles[*at].column))
            .map(|(_, cell)| if rtl { cell.left() } else { cell.right() })
            .collect();
        let least: f32 = full.iter().filter(|item| !item.optional).map(|item| item.short.unwrap_or(item.least) + sizes.gap).sum();
        let min_width = lead + trail + base + column + leading_width + sizes.min_label + least + sizes.trailing_pad;
        // Every item, optional ones included: at its ideal width the row shows everything.
        let all: f32 = full.iter().map(|item| item.width + sizes.gap).sum();
        let ideal_width = min_width - least + all;
        let label = match &self.document {
            // Centred document text centres on the row, not on what the leading parts leave it: the label keeps the same
            // inset at both ends, the larger of the two, so it still clears the leading and trailing parts. End-aligned
            // text already ends at the row's end before its trailing items.
            Some(rows) if rows.align == HAlign::Center => {
                let inset = label_start.max(band_width - label_end);
                inner.span(inset, (band_width - 2.0 * inset).max(0.0))
            }
            _ => inner.span(label_start, (label_end - label_start).max(0.0)),
        };
        Placed {
            toggles,
            texts,
            statuses,
            dividers,
            disclosure: disclosure_rect,
            band,
            marker: marker_rect,
            check: check_rect,
            icon,
            chip,
            first,
            extras,
            label,
            items,
            short,
            min_width,
            ideal_width,
        }
    }
}

/// The indent steps of a tree row at `depth`: a leaf inside a group indents one more level, past its parent's
/// disclosure column. A source that indents a row's sub-rows (`ItemSource::sub_row`) counts from it.
pub fn tree_steps(depth: usize, group: bool) -> usize {
    if depth > 0 && !group { depth + 1 } else { depth }
}

/// How a tree lines up its leaves with its groups.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TreeLeaves {
    /// A leaf at the top level starts where a group's disclosure does: the Layers panel, whose top-level layers keep
    /// no disclosure column.
    #[default]
    Compact,
    /// A top-level leaf keeps an empty disclosure column, so its label lines up with the labels of the groups beside
    /// it: a font menu's families with and without styles.
    Aligned,
    /// The rows are indented by depth and none of them opens or closes, so there is no disclosure column to pass: each
    /// level is one indent step past the one above. A nested row's label elides before its indent narrows, so the
    /// levels keep their steps in a narrow list; a row with more than a name in its label band (a rename editor, a
    /// component, a progress bar, wrapped lines) narrows its indent first. The option lists of `Select` and `ComboBox`.
    NoDisclosure,
}

/// The width of a character of a trailing text under fixed sizes.
#[cfg(feature = "testing")]
const FIXED_ADVANCE: f32 = 10.0;

/// Where the label, the trailing items and the disclosure of `row` lie in a rect of `width` under fixed sizes, where
/// each character of a trailing text is `FIXED_ADVANCE` wide: the geometry trials read it.
#[cfg(feature = "testing")]
#[doc(hidden)]
pub fn placement_under_fixed_sizes(row: &ListRow<'_>, width: f32, rtl: bool) -> RowPlacement {
    let sizes = Sizes {
        row: 20.0,
        icon: 16.0,
        indent: 16.0,
        mark: 16.0,
        pad: 6.0,
        gap: 4.0,
        trailing_pad: 8.0,
        min_label: 60.0,
        short_label: 18.0,
        thumbs: [24.0, 32.0, 48.0],
        thumb_pad: 4.0,
        thumb_frame: 1.0,
        thumb_row: 28.0,
        fits: [30.0, 55.0, 78.0],
        fit_pad: 9.0,
        tight: 2.0,
        gap_row: 0.0,
        card_gap: 0.0,
        progress_line: 12.0,
        line_pad: 0.0,
        cell_inset: 6.0,
        cell_pad: 4.0,
        handle: 8.0,
        // design: allow[literal-size/vec2](the test fixture's fixed sizes, as its other fields)
        bar_inset: Vec2::new(4.0, 6.0),
        // design: allow[literal-size/corner-radius](the test fixture's fixed sizes, as its other fields)
        bar_corner: CornerRadius::same(2),
        stripe: None,
        stroke: StrokeTokens { thin: 1.0, medium: 1.5, thick: 2.0, heavy: 3.0, ..StrokeTokens::default() },
    };
    let detail = TextLook::new(TypeRole::Caption, craft_theme::Stateful::new(StyleColor(egui::Color32::PLACEHOLDER)));
    let mut widths = row.widths(&sizes, &detail, &|run| FIXED_ADVANCE * run.full_text().chars().count() as f32);
    if row.trailing_after_label || row.has_further_chords() {
        widths.label_text = Some(FIXED_ADVANCE * row.common.label.as_str().chars().count() as f32);
    }
    let placed = row.place(&sizes, &widths, Rect::from_min_size(Pos2::ZERO, Vec2::new(width, sizes.row)), rtl);
    RowPlacement { label: placed.label, items: placed.items, disclosure: placed.disclosure, min_label: sizes.min_label }
}

/// The indent steps of `row`.
#[cfg(feature = "testing")]
#[doc(hidden)]
pub fn indent_steps(row: &ListRow<'_>) -> usize {
    row.steps()
}

/// A row's parts placed by [`placement_under_fixed_sizes`].
#[cfg(feature = "testing")]
#[non_exhaustive]
pub struct RowPlacement {
    /// The label and detail.
    pub label: Rect,
    /// The trailing items, `None` for one that dropped out.
    pub items: Vec<Option<Rect>>,
    /// The disclosure column of a group row.
    pub disclosure: Option<Rect>,
    /// The label's least width under the fixed sizes.
    pub min_label: f32,
}

/// How a status cell's pieces measure: the text's width and the action link's.
pub(super) struct StatusMeasure<'m> {
    pub(super) text_width: &'m dyn Fn(&TextRun<'_>) -> f32,
    pub(super) action_width: &'m dyn Fn(&Label) -> f32,
}
