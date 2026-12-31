//! `PlaceholderBlock`: a quiet block in the place of a text line, a control or a picture that is still loading.

use super::empty_edge;
use crate::contract::{Access, Common, Component, Cx, MeasureCx, PaintUi, Role};
use crate::list::ThumbSize;
use crate::primitives::{PaintShape, StrokeWidth, TextRun};
use crate::style::{ComponentStyle, Flags, StyleColor, StyleCx, TypeRole, UiTokens};
use craft_behavior::{Axis, Flow, Metrics, Proposal, Sense};
use craft_theme::Contrast;
use egui::{CornerRadius, Rect, Response, Vec2};

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// A text of one line, laid out to find how high a line of its role is. It is never shown.
const LINE: &str = "0";

/// What a placeholder block stands for, which gives its height.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PlaceholderSize {
    /// A line of text in this role: the block is as high as the type and takes the line's height.
    Line(TypeRole),
    /// A control of the control size around it.
    Control,
    /// A thumbnail step (`size.thumb.*`); `ThumbSize::None` shows no block.
    Thumb(ThumbSize),
}

/// The style of a placeholder block.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct PlaceholderBlockStyle {
    /// Padding and the least size. The gap has no effect.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The block's fill: `surface.control`, `state.hover` on an edgeless one.
    pub fill: StyleColor,
    /// The thin edge a block has where its fill does not show it: on a surface of the fill's own color, and on every surface
    /// with `edged`.
    pub edge: StyleColor,
    /// Whether a block has its edge on every surface, not only on one of its fill's own color, and keeps it whole where
    /// the block fades: at high contrast.
    pub edged: bool,
    /// The height a control's or a thumbnail's block takes in the flow, and the token height of a text line. A line's
    /// block takes the height the text itself lays out at.
    #[style(closed = "it is the height of what the block stands for, which the same tokens give; a `TokenAdjust` changes both")]
    height: f32,
    /// The block's own height, in the middle of the place it takes and at most as high: the type size for a text line, the
    /// whole place for a control or a thumbnail.
    pub bar: f32,
    /// The width a full block takes where the room is unbounded.
    pub unbounded: f32,
    /// The block's corners: `shape.radius.sm` for a text line, else `shape.radius.control`.
    pub corners: CornerRadius,
}

/// A block of `surface.control` in the place of content that is still loading, as large as that content, so nothing
/// moves when it arrives. It has an edge in high contrast and on a surface of its own color, unless it is
/// [`edgeless`](PlaceholderBlock::edgeless).
/// Blocks in a `Stack` make a placeholder card. It stands still, with or without reduced motion. It is decoration
/// unless labelled: a labelled one is a busy progress indicator, so a list of blocks labels one of them, or none beside
/// a `Spinner` that says the same.
#[derive(crate::contract::Component, crate::contract::Props)]
pub struct PlaceholderBlock {
    #[common]
    common: Common,
    /// What the block stands for, which is part of the style key.
    #[style_key]
    stands_for: PlaceholderSize,
    /// The block's width as a share of its room, from 0 to 1, from the reading start: a block takes the whole width
    /// its container leaves it and shows this much of it. Unset, a thumbnail's block takes a square and any other shows
    /// the whole width.
    #[prop(quantity = "share of the room")]
    width: Option<f32>,
    /// Fills the block with `state.hover` in place of `surface.control`, with an edge in high contrast only: for a
    /// panel whose surface may be the control's own color, where the block would otherwise be an outline.
    #[style_key]
    #[prop(flag)]
    edgeless: bool,
    opacity: f32,
}

impl PlaceholderBlock {
    /// A block in the place of `stands_for`: a square for a thumbnail, as wide as its room for anything else.
    pub fn new(stands_for: PlaceholderSize) -> Self {
        PlaceholderBlock { common: Common::new(), stands_for, width: None, edgeless: false, opacity: 1.0 }
    }

    /// Fades the block as item `at`, counted from 0, of a column of `of` placeholders: the first shows whole and each
    /// is fainter than the one before it. In high contrast only the fill fades, and each block keeps its whole edge. An
    /// item past the last shows nothing.
    #[must_use]
    pub fn nth(mut self, at: usize, of: usize) -> Self {
        self.opacity = if of == 0 { 1.0 } else { of.saturating_sub(at) as f32 / of as f32 };
        self
    }

    /// Whether the block takes a thumbnail's square; any other takes the width of its room.
    fn is_square(&self) -> bool {
        self.width.is_none() && matches!(self.stands_for, PlaceholderSize::Thumb(_))
    }
}

impl Component for PlaceholderBlock {
    const ROLE: Role = Role::PROGRESS_INDICATOR;
    const PARTS: bool = false;
    const ALT_ROLES: &'static [Role] = &[Role::None];
    const INPUT: craft_behavior::Input = craft_behavior::Input::Display;
    const SHOWS_LABEL: bool = false;
    const OVERLAYS: bool = false;
    type Style = PlaceholderBlockStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, key: PlaceholderBlockStyleKey) -> PlaceholderBlockStyle {
        let (thumbs, radius) = (&cx.tokens.size.thumb, &cx.tokens.shape.radius);
        let (height, bar, radius) = match key.stands_for {
            PlaceholderSize::Line(role) => {
                let text = cx.tokens.typography.get(role);
                (text.line_height, text.size.min(text.line_height), radius.sm)
            }
            PlaceholderSize::Control => (cx.control().height, cx.control().height, radius.control),
            PlaceholderSize::Thumb(step) => {
                let side = step.pick([thumbs.sm, thumbs.md, thumbs.lg]);
                (side, side, radius.control)
            }
        };
        PlaceholderBlockStyle {
            metrics: Metrics::new(),
            fill: cx.color(if key.edgeless { cx.tokens.color.state.hover } else { cx.tokens.color.surface.control }),
            edge: empty_edge(cx),
            edged: cx.contrast() == Contrast::High,
            height,
            bar,
            unbounded: thumbs.card,
            corners: UiTokens::corner(radius),
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let height = match self.stands_for {
            PlaceholderSize::Line(role) => cx.layout_at(&TextRun::new(LINE).role(role), f32::INFINITY).size().y,
            PlaceholderSize::Control | PlaceholderSize::Thumb(_) => cx.style.height,
        };
        let room = cx.room.filter(|room| room.is_finite()).unwrap_or(cx.style.unbounded).max(0.0);
        let width = match (self.is_square(), cx.proposal) {
            (true, _) => height,
            // Without content of its own to keep room for, it never holds its container wider than the rest needs.
            (false, Proposal::Min) => 0.0,
            (false, _) => room,
        };
        Vec2::new(width, height)
    }

    fn fills(&self) -> Option<Axis> {
        if self.is_square() { self.common.sizing_fill_axis() } else { Some(Axis::X) }
    }

    fn sense(&self) -> Sense {
        super::display_sense(&self.common, true)
    }

    fn flags(&self) -> Flags {
        Flags::BUSY
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        if cx.resolved.label.is_empty() {
            access.role(Role::None);
        } else {
            access.busy(true);
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let share = self.width.filter(|share| share.is_finite()).map_or(1.0, |share| share.clamp(0.0, 1.0));
        let area = Flow::new(cx.content_rect, cx.flow.is_rtl()).take_start(cx.content_rect.width() * share).0;
        let block = Rect::from_center_size(area.center(), Vec2::new(area.width(), cx.style.bar.min(area.height())));
        if !block.is_positive() || self.opacity <= 0.0 {
            return;
        }
        let ground = cx.env.surface().fill_token();
        let shape = PaintShape::Rect(block, cx.style.corners);
        let draw = ui.draw();
        draw.faded(self.opacity, |draw| {
            draw.fill(&shape, cx.style.fill);
            if !cx.style.edged && !self.edgeless && ground.is_some_and(|token| draw.role(|colors| colors.get(token)) == cx.style.fill) {
                draw.stroke(&shape, StrokeWidth::Thin, cx.style.edge);
            }
        });
        // Outside the fade: a faded edge would fall below the non-text contrast minimum.
        if cx.style.edged {
            draw.stroke(&shape, StrokeWidth::Thin, cx.style.edge);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}
