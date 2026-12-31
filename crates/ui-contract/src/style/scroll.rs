//! `ScrollStyle`: the look of every scroll bar and of the marks at the edges of what scrolls, which an app changes with
//! an `Adjust`.

use super::cache::shared_style;
use super::cx::StyleCx;
use super::key::StyleKey;
use super::look::{ComponentStyle, ScrollBarRest, ScrollBarSize, ScrollFades, StyleColor, ZoomEnds};
use super::paint::{ScrollBarKind, ScrollBarLook, scroll_bar_look, scroll_bar_look_at};
use craft_behavior::Metrics;
use craft_theme::Stateful;
use std::borrow::Cow;
use std::sync::Arc;

/// How a scrolling view marks an edge past which content is hidden: a fade into the surface under the content and, over
/// it, a line at the edge.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ScrollFadeLook {
    /// The fade's opacity at the edge, 0 to 1; at 0 there is no fade. It is reached once 20 points of content are hidden.
    pub opacity: f32,
    /// How far the fade reaches into the view, in points.
    pub length: f32,
    /// The colour of the line at the edge; `None` draws no line.
    pub line: Option<StyleColor>,
    /// The line's width in points.
    pub line_width: f32,
}

impl ScrollFadeLook {
    /// The soft fade alone.
    pub(crate) const SOFT: ScrollFadeLook = ScrollFadeLook { opacity: 0.5, length: 20.0, line: None, line_width: 0.0 };

    /// The slight fade, under a line `line_width` wide.
    pub(crate) const fn slight(line_width: f32, line: Option<StyleColor>) -> Self {
        ScrollFadeLook { opacity: 0.3, length: 6.0, line, line_width }
    }
}

/// The look of the scroll bars and of the marks at the edges of what scrolls: of a scroll area, a list, table or grid, a
/// canvas and a timeline. An app changes it with an [`Adjust`](super::Adjust) for the whole app or an area:
///
/// ```ignore
/// static WIDE: Adjust<ScrollStyle> = Adjust::new("myapp.wide-bar", |style, _| {
///     style.floating.thickness = 12.0;
///     style.floating.thumb_width = Stateful::new(12.0);
/// });
/// // Nothing until the pointer is over the bar.
/// static HIDDEN: Adjust<ScrollStyle> = Adjust::new("myapp.hidden-bar", |style, cx| {
///     style.floating.thumb.off.rest = cx.color(Rgba::TRANSPARENT);
/// });
/// ```
///
/// The room content leaves for a bar is the bar's `thickness`, and the thumb a press takes is the painted one. The app
/// values [`ScrollBarRest`], [`ScrollBarSize`], [`ZoomEnds`] and [`ScrollFades`] choose what an `Adjust` starts from. An
/// `Adjust` of this style reads neither [`StyleCx::scroll_style`] nor `StyleCx::scroll_bar`, which are built from it.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ScrollStyle {
    /// A bar over the content at its edge: a scroll area's, a list's, a canvas's floating bars.
    pub floating: ScrollBarLook,
    /// A bar in a lane of its own: a canvas's and a timeline's, a table's sideways bar, a list's docked bar.
    pub docked: ScrollBarLook,
    /// The round grips at the ends of a thumb whose ends zoom, on either bar: their fill and ring, and the ring's
    /// width. `None` draws no grips.
    pub zoom_grips: Option<(StyleColor, StyleColor, f32)>,
    /// The marks at the edges of a scroll area.
    pub fade: ScrollFadeLook,
    /// The marks at the edges of a list, table or grid whose rows scroll.
    pub rows_fade: ScrollFadeLook,
}

impl ComponentStyle for ScrollStyle {
    fn metrics(&self) -> Metrics {
        Metrics::new()
    }

    crate::__open_style_fields!(floating docked fade rows_fade);
}

impl ScrollStyle {
    /// The bar of `kind`.
    pub fn bar(&self, kind: ScrollBarKind) -> &ScrollBarLook {
        match kind {
            ScrollBarKind::Floating => &self.floating,
            ScrollBarKind::Docked => &self.docked,
        }
    }

    /// The bar of `kind` where the ends of its thumb can zoom: with [`zoom_grips`](Self::zoom_grips) and a thumb long
    /// enough to hold them.
    pub fn zooming(&self, kind: ScrollBarKind) -> Cow<'_, ScrollBarLook> {
        match self.zoom_grips {
            Some(grips) => Cow::Owned(self.bar(kind).clone().with_grips(grips)),
            None => Cow::Borrowed(self.bar(kind)),
        }
    }
}

/// Where a bar shows. The places start from looks that differ; an `Adjust` runs on each.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ScrollPlace {
    /// Beside or over content that scrolls.
    Body,
    /// At the edges of a canvas view, whose bars keep the thin rest and the standard size whatever the app's.
    Canvas,
    /// In the chrome of a document window.
    Document,
}

impl StyleKey for ScrollPlace {}

fn scroll_style(cx: &StyleCx<'_>, place: ScrollPlace) -> ScrollStyle {
    let tokens = cx.tokens;
    let (rest, size) = (cx.env::<ScrollBarRest>(), cx.env::<ScrollBarSize>());
    let mut docked = scroll_bar_look_at(tokens, ScrollBarKind::Docked, rest, size);
    if place != ScrollPlace::Body {
        docked.thickness = tokens.size.icon.md;
    }
    if place == ScrollPlace::Document {
        docked.track = Stateful::new(cx.color(tokens.color.surface.sunken));
    }
    ScrollStyle {
        floating: match place {
            ScrollPlace::Body => scroll_bar_look(tokens, rest),
            _ => scroll_bar_look_at(tokens, ScrollBarKind::Floating, rest, size),
        },
        docked,
        zoom_grips: (cx.env::<ZoomEnds>() == ZoomEnds::Grips).then(|| super::paint::zoom_grips(tokens)),
        fade: ScrollFadeLook::SOFT,
        rows_fade: match cx.env::<ScrollFades>() {
            ScrollFades::Soft => ScrollFadeLook::SOFT,
            ScrollFades::Slight => ScrollFadeLook::slight(tokens.stroke.thin, Some(cx.color(tokens.color.line.divider))),
        },
    }
}

impl StyleCx<'_> {
    /// The scroll bars and edge marks here, the app's adjustments of them included. Inside one of those adjustments they
    /// are as before all of them.
    pub fn scroll_style(&self) -> Arc<ScrollStyle> {
        self.scroll_style_at(ScrollPlace::Body)
    }

    pub(crate) fn scroll_style_at(&self, place: ScrollPlace) -> Arc<ScrollStyle> {
        shared_style(self, place, scroll_style)
    }

    /// The look of a canvas's scroll bar of `kind`; `document` for one in the chrome of a document window.
    #[doc(hidden)]
    pub fn canvas_scroll_bar(&self, kind: ScrollBarKind, document: bool) -> ScrollBarLook {
        let place = if document { ScrollPlace::Document } else { ScrollPlace::Canvas };
        self.scroll_style_at(place).bar(kind).clone()
    }
}
