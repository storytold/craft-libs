//! `SelectFace`: the closed box of a dropdown picker, the text and a trailing chevron.

use crate::contract::{Common, Component, Cx, MeasureCx, PaintUi, Pointer as _, PopupHandle, Props as _, Role, Styled as _};
use crate::controls::disclosure::DropdownArrow;
use crate::list::{RowThumb, ThumbAspect, ThumbPaint, ThumbSize};
use crate::primitives::{ContentPainterCx, IconSpec, Span, TextRun};
use crate::runtime::env::Label;
use crate::style::{ComponentStyle, IconLook, Ink, PopupLook, StyleCx, TextLook, TypeRole};
use crate::text::{Adornment, FieldStyle, place, reserve};
use craft_behavior::{Flow, Insets, Metrics, Proposal, Sense};
use craft_theme::{Stateful, States};
use egui::{Pos2, Rect, Response, Vec2};

/// The style of a select face: the field's metrics, the text, the faint placeholder, the thumbnail's height and its
/// caption, and the chevron. The host owns the
/// surface (the field well), so a face paints only its content.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct SelectFaceStyle {
    #[style(metrics)]
    metrics: Metrics,
    /// The picked option's text.
    #[style(text)]
    text: TextLook,
    /// The text shown when nothing is picked.
    #[style(text)]
    placeholder: TextLook,
    /// The chevron.
    #[style(icon)]
    chevron: IconLook,
    /// The height of the thumbnail: `size.thumb.sm`, a chip's `size.icon.sm`, or the face's `thumb_size`; its width
    /// follows the aspect.
    thumb: f32,
    /// The line under the thumbnail.
    #[style(text)]
    caption: TextLook,
    /// The gap between the thumbnail and its caption: `gap.tight`.
    caption_gap: f32,
    /// The field look the chevron is placed by.
    field: FieldStyle,
    /// The field look a mark is placed by: its glyph at `size.icon.md`, the size of the icons beside it in an app's
    /// header, where the chevron keeps the control's glyph size.
    marked: FieldStyle,
}

/// How a select face is sized.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FaceKind {
    /// A field: the field's height and padding, a thumbnail at `size.thumb.sm`.
    #[default]
    Field,
    /// A chip on a bar's line: a thumbnail at `size.icon.sm` over its caption and the chevron beside them, with the
    /// field's padding at the start and end only.
    Chip,
    /// A card: a thumbnail at `size.thumb.sm`, the name over a muted elided detail, and no chevron.
    Card,
}

/// How far the triangle of a filled button stands past the padding at its side, in points.
const BUTTON_ARROW_OUT: f32 = 1.5;

/// The room a filled button adds between its text and its triangle, in points.
const BUTTON_ARROW_GAP: f32 = 5.5;

/// How much closer a plain text value stands to its arrow, and to the value beside it, than a box's does, in points.
const PLAIN_CLOSER: f32 = 2.5;

/// From the start edge of a box joined to its list ([`PopupLook::Joined`]) to its text, in points.
const JOINED_TEXT: f32 = 7.0;

/// How far the text of a box joined to its list is set below the middle of its line, in points.
const JOINED_TEXT_DROP: f32 = 0.5;

/// From the end edge of a box joined to its list to the middle of its chevron, in points.
const JOINED_ARROW: f32 = 11.0;

/// How far a filled button's text is set above the middle of its line, in points, level with the triangle.
const BUTTON_TEXT_LIFT: f32 = 0.5;

/// The closed box of a picker: `text` elided to the room left of a trailing chevron. The box is as wide as the text
/// and the chevron need, at least a field wide; a [fitted](SelectFace::fit) box is at most a field wide and has no
/// floor; a thumbnail alone takes only its own width. A host shows it as the look of one of its parts with
/// `ui.face(part, SelectFace::new(text))` over the field well it paints itself, and gives the box the width of its
/// widest text so the width does not change with the pick. A thumbnail goes before the text, or alone. The face is
/// no node of its own: its text is the pick, which every host reports as its own node's value.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(sample = SelectFace::sample)]
pub struct SelectFace<'a> {
    #[common]
    common: Common,
    /// The text is a placeholder, not a pick: it shows in the faint ink.
    #[prop(flag)]
    placeholder: bool,
    thumb: Option<(ThumbAspect, ThumbPaint<'a>)>,
    /// The picked entry's icon, drawn before the text in the chevron's ink.
    #[prop]
    leading: Option<IconSpec<'static>>,
    /// A glyph in place of the chevron, in the chevron's ink and place: a select whose face reads as a label with a
    /// mark of what it picks (`SelectLook::Mark`).
    #[prop]
    mark: Option<IconSpec<'static>>,
    /// A short line centred under the thumbnail (a brush's size), in tabular figures, so a number's width follows its
    /// digit count only; it shows only with a thumbnail.
    #[prop(into)]
    thumb_caption: Option<Label>,
    /// Whether the text shows beside the thumbnail; `false` shows the thumbnail alone, as wide as the thumbnail and
    /// the chevron need. The text stays the host's accessible value either way.
    #[style_key]
    #[prop]
    name: bool,
    /// Whether the box fits its text: as wide as the text and the chevron need, up to a field length, where a longer
    /// text elides. A content-sized select, and a select in a bar, fit their faces.
    #[style_key]
    #[prop]
    fit: bool,
    /// How the face is sized: a field, a chip on a bar's line, or a card.
    #[style_key]
    #[prop]
    kind: FaceKind,
    /// A muted line of text under the name, elided to the room; it shows on a [`FaceKind::Card`] face only.
    #[prop(into)]
    detail: Option<Label>,
    /// The thumbnail's side in place of the one `kind` gives: a field whose picture is the point of the pick (a
    /// pattern's tile). `ThumbSize::None` keeps the kind's side.
    #[style_key]
    #[prop]
    thumb_size: Option<ThumbSize>,
    /// The type role of the text and the placeholder: `TypeRole::Body` unless the host's look names another.
    #[style_key]
    #[prop]
    role: TypeRole,
    /// The text and the arrow read in the muted ink.
    #[style_key]
    #[prop]
    quiet_ink: bool,
    /// The arrow reads in the strong ink: the triangle of a filled button.
    #[style_key]
    strong_arrow: bool,
    /// The arrow in place of the scope's.
    arrow: Option<DropdownArrow>,
    /// The list of the box is open: under [`PopupLook::Joined`] the chevron points up.
    list_open: bool,
}

impl<'a> SelectFace<'a> {
    /// A face showing `text`, which is also its name.
    pub fn new(text: impl Into<Label>) -> Self {
        SelectFace {
            common: Common::new(),
            placeholder: false,
            thumb: None,
            leading: None,
            mark: None,
            thumb_caption: None,
            name: true,
            fit: false,
            kind: FaceKind::Field,
            detail: None,
            thumb_size: None,
            role: TypeRole::Body,
            quiet_ink: false,
            strong_arrow: false,
            arrow: None,
            list_open: false,
        }
        .label(text)
    }

    /// A picture `aspect` times as wide as high before the text; `paint` draws into the picture's rect through the
    /// content painter, which is clipped to it. The picture's height comes from the style.
    #[must_use]
    pub fn thumb(mut self, aspect: ThumbAspect, paint: impl FnOnce(&ContentPainterCx, Rect) + 'a) -> Self {
        self.thumb = Some((aspect, Box::new(paint)));
        self
    }

    /// Shows `arrow` in place of the scope's.
    #[must_use]
    pub(crate) fn arrow(mut self, arrow: Option<DropdownArrow>) -> Self {
        self.arrow = arrow;
        self.strong_arrow = arrow.is_some();
        self
    }

    /// Says whether the box's list is open.
    #[must_use]
    pub(crate) fn list_open(mut self, open: bool) -> Self {
        self.list_open = open;
        self
    }

    fn sample() -> SelectFace<'static> {
        SelectFace::new("Multiply")
    }

    /// The width of the thumbnail's column, as wide as the picture and its caption `caption` wide, and its gap to the
    /// text; nothing without a thumbnail.
    fn lead(&self, style: &SelectFaceStyle, caption: f32) -> f32 {
        self.thumb.as_ref().map_or(0.0, |(aspect, _)| aspect.of(style.thumb).max(caption) + if self.name { style.field.metrics().gap } else { 0.0 })
    }

    /// The caption's run, when there is a thumbnail to show it under.
    fn caption_run<'s>(&'s self, look: &TextLook) -> Option<TextRun<'s>> {
        self.thumb
            .as_ref()
            .and(self.thumb_caption.as_ref())
            .map(|caption| TextRun::spans(vec![Span::new(caption.as_str()).tabular()]).role(look.role))
    }

    /// The detail's run, on a card that shows its name.
    fn detail_run<'s>(&'s self, look: &TextLook) -> Option<TextRun<'s>> {
        self.detail.as_ref().filter(|_| self.kind == FaceKind::Card && self.name).map(|detail| TextRun::new(detail.as_str()).role(look.role).elide())
    }

    /// The rects of a card's name over its detail, of sizes `name` and `detail`: each as wide as `room`, the pair
    /// centred on its height.
    fn stack(name: Vec2, detail: Vec2, room: Rect) -> (Rect, Rect) {
        let top = room.center().y - (name.y + detail.y) / 2.0;
        let name_rect = Rect::from_min_size(Pos2::new(room.left(), top), Vec2::new(room.width(), name.y));
        let detail_rect = Rect::from_min_size(name_rect.left_bottom(), Vec2::new(room.width(), detail.y));
        (name_rect, detail_rect)
    }

    /// The trailing adornments of the face out of `chevron`: a card has none.
    fn trailing<'c>(&self, chevron: &'c [Adornment; 1]) -> &'c [Adornment] {
        if self.kind == FaceKind::Card { &chevron[..0] } else { &chevron[..] }
    }

    fn leading_glyphs(&self) -> Vec<Adornment> {
        self.leading.iter().map(|icon| Adornment::glyph(icon.clone())).collect()
    }

    /// The field look the trailing glyph is placed by: the mark's, else the chevron's.
    fn trailing_field<'s>(&self, style: &'s SelectFaceStyle) -> &'s FieldStyle {
        if self.mark.is_some() { &style.marked } else { &style.field }
    }

    /// The trailing glyph: the mark, else the scope's `arrow`, or the joined chevron in a scope whose lists are joined
    /// to their fields.
    fn chevron(&self, arrow: DropdownArrow, popup: PopupLook) -> Adornment {
        match &self.mark {
            Some(mark) => Adornment::glyph(mark.clone()),
            None if self.arrow.is_none() && !self.quiet_ink && popup == PopupLook::Joined => {
                Adornment::glyph(crate::controls::disclosure::DisclosureGlyph::joined(self.list_open))
            }
            None => Adornment::glyph(crate::controls::disclosure::DisclosureGlyph::dropdown_of(self.arrow.unwrap_or(arrow))),
        }
    }
}

impl Component for SelectFace<'_> {
    const ROLE: Role = Role::None;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const INPUT: craft_behavior::Input = craft_behavior::Input::Display;
    const OVERLAYS: bool = false;
    type Style = SelectFaceStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, key: SelectFaceStyleKey) -> SelectFaceStyle {
        let field = FieldStyle::at(cx);
        // A thumbnail alone, and a fitted box, keep the field's padding and height, not the widths a field keeps for
        // its text; `measure` caps a fitted box at the field length.
        let metrics = field.metrics();
        let chip = key.kind == FaceKind::Chip;
        let metrics = if key.name && !key.fit && !chip {
            metrics
        } else {
            metrics.ideal_width(0.0).min_size(Vec2::new(0.0, if chip { 0.0 } else { metrics.min_size.y }))
        };
        // A chip's thumbnail and caption take the bar's line: no padding above or below them.
        let metrics = if chip {
            let mut padding = metrics.padding;
            (padding.top, padding.bottom) = (0.0, 0.0);
            metrics.padding(padding)
        } else {
            metrics
        };
        // The face of a filled button keeps a push button's room at its sides.
        let (metrics, field) = if key.strong_arrow {
            let side = cx.tokens.space.pad.regular;
            (metrics.padding(Insets::new(side, side - BUTTON_ARROW_OUT, 0.0, 0.0)), field.more_gap(BUTTON_ARROW_GAP))
        } else if key.quiet_ink {
            // Plain text has no box to stand clear of: its arrow and its neighbours come closer.
            let mut padding = metrics.padding;
            (padding.start, padding.end) = ((padding.start - PLAIN_CLOSER / 2.0).max(0.0), (padding.end - PLAIN_CLOSER / 2.0).max(0.0));
            (metrics.padding(padding), field.more_gap(-PLAIN_CLOSER))
        } else if cx.env::<PopupLook>() == PopupLook::Joined && !chip {
            let padding = Insets::new(JOINED_TEXT, JOINED_ARROW - field.glyph().side / 2.0, metrics.padding.top, metrics.padding.bottom);
            let least = Vec2::new(metrics.min_size.x, metrics.min_size.y + cx.tokens.stroke.thin);
            (metrics.padding(padding).min_size(least), field)
        } else {
            (metrics, field)
        };
        let off = cx.color(cx.tokens.color.text.disabled);
        let (ink, muted) = (cx.ink(Ink::OnPanel), cx.color(cx.tokens.color.text.faint));
        let caption = cx.color(cx.tokens.color.text.muted);
        let ink = if key.quiet_ink { muted } else { ink };
        let strong = cx.color(cx.tokens.color.text.normal);
        let ink = Stateful::new(ink).off(States::new(ink, ink, ink, off));
        SelectFaceStyle {
            metrics,
            text: TextLook::new(key.role, cx.host_ink(ink.clone())),
            placeholder: TextLook::new(key.role, cx.host_muted_ink(Stateful::new(muted).off(States::new(muted, muted, muted, off)))),
            chevron: IconLook::new(
                field.glyph().side,
                if key.strong_arrow { Stateful::new(strong).off(States::new(strong, strong, strong, off)) } else { cx.host_ink(ink) },
            ),
            thumb: match key.thumb_size.filter(|size| *size != ThumbSize::None) {
                Some(size) => size.pick([cx.tokens.size.thumb.sm, cx.tokens.size.thumb.md, cx.tokens.size.thumb.lg]),
                None if chip => cx.tokens.size.icon.sm,
                None => cx.tokens.size.thumb.sm,
            },
            caption: TextLook::new(TypeRole::Caption, cx.host_muted_ink(Stateful::new(caption).off(States::new(caption, caption, caption, off)))),
            caption_gap: cx.tokens.space.gap.tight,
            marked: field.clone().glyph_side(cx.tokens.size.icon.md),
            field,
        }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        // At its least the face elides its name to its readable least.
        let run = TextRun::new(cx.resolved.label).role(cx.style.text.role).elide();
        // A fitted box also needs the least to cap its text at.
        let (mut text, least) = if !self.name {
            (Vec2::ZERO, 0.0)
        } else if cx.proposal == Proposal::Min || self.fit {
            let least = cx.least(&run);
            (if cx.proposal == Proposal::Min { least.size() } else { least.whole.size() }, least.width)
        } else {
            (cx.layout_at(&run, f32::INFINITY).size(), 0.0)
        };
        // A card's detail sits under the name, elided as the name is.
        if let Some(run) = self.detail_run(&cx.style.caption) {
            let detail = if cx.proposal == Proposal::Min { cx.least(&run).size() } else { cx.layout_at(&run, f32::INFINITY).size() };
            let room = Rect::from_min_size(Pos2::ZERO, Vec2::new(text.x.max(detail.x), 0.0));
            let (name_rect, detail_rect) = Self::stack(text, detail, room);
            text = name_rect.union(detail_rect).size();
        }
        let caption = self.caption_run(&cx.style.caption).map_or(Vec2::ZERO, |run| cx.layout(&run).size());
        let picture = match (&self.thumb, caption.y > 0.0) {
            (None, _) => 0.0,
            (Some(_), false) => cx.style.thumb,
            (Some(_), true) => cx.style.thumb + cx.style.caption_gap + caption.y,
        };
        let chevron = [self.chevron(cx.env.get(), cx.env.get())];
        let beside = self.lead(cx.style, caption.x) + reserve(self.trailing_field(cx.style), &self.leading_glyphs(), self.trailing(&chevron));
        if self.fit && self.name {
            // A fitted box is at most a field length, padding included; a longer text elides, down to its readable
            // least.
            let field = cx.style.field.metrics();
            let room = field.ideal_width - cx.style.metrics.padding.start - cx.style.metrics.padding.end - beside;
            text.x = text.x.min(room.max(least));
        }
        Vec2::new(beside + text.x, text.y.max(picture))
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let chevron = [self.chevron(cx.env.get(), cx.env.get())];
        let rtl = cx.flow.is_rtl();
        let mut flow = Flow::new(cx.content_rect, rtl);
        let caption = self.caption_run(&cx.style.caption).map(|run| ui.draw().layout(&run.color(cx.resolve(&cx.style.caption.color)), f32::INFINITY));
        let caption_size = caption.as_ref().map_or(Vec2::ZERO, |caption| caption.size());
        if let Some((aspect, paint)) = self.thumb.take() {
            let (cell, rest) = flow.take_start(aspect.of(cx.style.thumb).max(caption_size.x));
            let below = if caption.is_some() { cx.style.caption_gap + caption_size.y } else { 0.0 };
            let top = cell.center().y - (cx.style.thumb + below) / 2.0;
            let picture = Rect::from_min_size(
                Pos2::new(cell.center().x - aspect.of(cx.style.thumb) / 2.0, top),
                Vec2::new(aspect.of(cx.style.thumb), cx.style.thumb),
            );
            let _ = ui.child("thumb", picture, RowThumb::new(paint));
            if let Some(caption) = &caption {
                ui.draw().galley(Pos2::new(cell.center().x - caption_size.x / 2.0, picture.bottom() + cx.style.caption_gap), caption);
            }
            flow = if self.name { rest.take_start(cx.style.field.metrics().gap).1 } else { rest };
        }
        let leading = self.leading_glyphs();
        let trailing = self.trailing(&chevron);
        let placed = place(flow.rect(), self.trailing_field(cx.style), &leading, trailing, rtl);
        let look = if self.placeholder { &cx.style.placeholder } else { &cx.style.text };
        if let (Some(rect), Some(icon)) = (placed.leading.first(), leading.first()) {
            icon.paint(ui, *rect, cx.resolve(&cx.style.chevron.color), look.role);
        }
        if self.name {
            let run = TextRun::new(cx.resolved.label).role(look.role).elide().color(cx.resolve(&look.color));
            match self.detail_run(&cx.style.caption) {
                Some(detail) => {
                    let detail = detail.color(cx.resolve(&cx.style.caption.color));
                    let width = placed.text.width();
                    let name_size = ui.draw().layout(&run, width).size();
                    let detail_size = ui.draw().layout(&detail, width).size();
                    let (name_rect, detail_rect) = Self::stack(name_size, detail_size, placed.text);
                    ui.draw().text(name_rect, &run);
                    ui.draw().text(detail_rect, &detail);
                }
                None => {
                    let shift = match cx.env.get::<PopupLook>() {
                        _ if self.strong_arrow => -BUTTON_TEXT_LIFT,
                        PopupLook::Joined => JOINED_TEXT_DROP,
                        _ => 0.0,
                    };
                    ui.draw().text(placed.text.translate(Vec2::new(0.0, shift)), &run);
                }
            }
        }
        if let (Some(rect), Some(chevron)) = (placed.trailing.first(), trailing.first()) {
            chevron.paint(ui, *rect, cx.resolve(&cx.style.chevron.color), look.role);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// Opens the popup of a picker whose face part toggles it, from the keyboard: Enter and Space (an activation by key)
/// toggle it. A click on the face reaches the popup through the part's `toggles`, so the pointer is not read here.
///
/// A custom picker face calls it from `update` with the popup it declares, so it opens and closes from the keyboard
/// as the built-in faces do. Escape and a press outside close the popup through its dismissal rule.
pub fn toggle_on_key<C: Component>(cx: &mut Cx<'_, C>, popup: PopupHandle) {
    if cx.activation().is_some_and(|activation| activation.by_key) {
        if popup.is_open(cx) {
            popup.close(cx);
        } else {
            popup.open(cx);
        }
    }
}
