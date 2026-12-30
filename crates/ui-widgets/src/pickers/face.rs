//! `SelectFace`: the closed box of a dropdown picker, the text and a trailing chevron.

use crate::contract::{Common, Component, Cx, MeasureCx, PaintUi, Pointer as _, PopupHandle, Props as _, Role, Styled as _};
use crate::list::{RowThumb, ThumbAspect, ThumbPaint, ThumbSize};
use crate::primitives::{ContentPainterCx, IconSpec, Span, TextRun};
use crate::runtime::env::Label;
use crate::style::{ComponentStyle, IconLook, Ink, StyleCx, TextLook, TypeRole};
use crate::text::{Adornment, FieldLine, FieldStyle, adorned_height_in, place_in, reserve_in};
use craft_behavior::{Flow, Metrics, Proposal, Sense};
use craft_theme::{Stateful, States};
use egui::{Pos2, Rect, Response, Vec2};
use std::borrow::Cow;

/// The style of a select face: the field's metrics, the text, the faint placeholder, the thumbnail's height and its
/// caption, and the chevron. The host owns the
/// surface (the field well), so a face paints only its content.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct SelectFaceStyle {
    /// Padding, the least size and the gap between the thumbnail or the icon, the text and the chevron. The `ideal_width`
    /// of a fitted box is 0, and it is as wide as its text, at most a field's length: set, it is the box's width.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The picked option's text. In a picker's box its ink starts as the box's (`SelectStyle::text`). A text
    /// longer than a fitted box may be (`metrics`) elides.
    #[style(text)]
    pub text: TextLook,
    /// The text shown when nothing is picked.
    #[style(text)]
    pub placeholder: TextLook,
    /// The chevron, or the mark in its place, and the icon before the text. Beside a mark the icon is as large as the mark
    /// (`mark`). The side is that of the icon and of the chevron's place: the chevron in it keeps the size every dropdown
    /// arrow has.
    #[style(icon)]
    pub chevron: IconLook,
    /// The height of the thumbnail: `size.thumb.sm`, a chip's `size.icon.sm`, or the face's `thumb_size`; its width
    /// follows the aspect.
    pub thumb: f32,
    /// The line under the thumbnail.
    #[style(text)]
    pub caption: TextLook,
    /// The gap between the thumbnail and its caption: `gap.tight`.
    pub caption_gap: f32,
    /// The side of a mark in the chevron's place: `size.icon.md`, the size of the icons beside it in an app's header,
    /// where the chevron keeps the control's glyph size.
    pub mark: f32,
    /// `size.icon.md`.
    #[style(closed = "it is what `mark` starts from, which tells a mark an adjustment enlarged")]
    own_mark: f32,
    /// The field look the text and the glyphs are placed by.
    #[style(
        closed = "`metrics`, `chevron` and `mark` set its gap and glyph; an `Adjust` of `FieldStyle` sets the length a fitted box without an `ideal_width` stops at"
    )]
    field: FieldStyle,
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
    /// The look the host gives the text (`set_in`).
    host: Option<TextLook>,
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
            host: None,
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

    fn sample() -> SelectFace<'static> {
        SelectFace::new("Multiply")
    }

    /// The width of the thumbnail's column, as wide as the picture and its caption `caption` wide, and its gap to the
    /// text; nothing without a thumbnail.
    fn lead(&self, style: &SelectFaceStyle, caption: f32) -> f32 {
        self.thumb.as_ref().map_or(0.0, |(aspect, _)| aspect.of(style.thumb).max(caption) + if self.name { style.metrics.gap } else { 0.0 })
    }

    /// The face as the look of a host whose own text look is `look`: its text or placeholder is in the look's role and
    /// takes its letter case, weight and size on top of the face's own. The colour reaches it as every face's does.
    // design: allow[style/instance-setter](the look of the host's text, which the host's own style holds)
    pub(crate) fn set_in(mut self, look: &TextLook) -> Self {
        // design: allow[style/text-role](the role is the style key, and `text_look` takes the rest)
        self.role = look.role;
        self.host = Some(look.clone());
        self
    }

    /// The look the text shows in: the face's own for a pick or a placeholder, with what the host's adds.
    fn text_look<'s>(&self, style: &'s SelectFaceStyle) -> Cow<'s, TextLook> {
        let own = if self.placeholder { &style.placeholder } else { &style.text };
        self.host.as_ref().map_or(Cow::Borrowed(own), |host| Cow::Owned(own.set_in(host)))
    }

    /// The caption's run, when there is a thumbnail to show it under.
    fn caption_run<'s>(&'s self, look: &TextLook) -> Option<TextRun<'s>> {
        self.thumb.as_ref().and(self.thumb_caption.as_ref()).map(|caption| TextRun::spans(vec![Span::new(caption.as_str()).tabular()]).look(look))
    }

    /// The detail's run, on a card that shows its name.
    fn detail_run<'s>(&'s self, look: &TextLook) -> Option<TextRun<'s>> {
        self.detail.as_ref().filter(|_| self.kind == FaceKind::Card && self.name).map(|detail| TextRun::new(detail.as_str()).look(look).elide())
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

    /// The field look the text and the glyphs are placed by, its glyph the size of the mark, else of the chevron.
    fn placed_by(&self, style: &SelectFaceStyle) -> FieldLine {
        let mut line = FieldLine::of(&style.field);
        if self.mark.is_some() {
            (line.glyph, line.own[0]) = (style.mark, style.own_mark);
        } else {
            line.glyph = style.chevron.side;
        }
        line.metrics.gap = style.metrics.gap;
        line
    }

    /// The trailing glyph: the mark, else the chevron.
    fn chevron(&self, arrow: crate::controls::disclosure::DropdownArrow) -> Adornment {
        match &self.mark {
            Some(mark) => Adornment::glyph(mark.clone()),
            None => Adornment::glyph(crate::controls::disclosure::DisclosureGlyph::dropdown_of(arrow)),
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
        let field = cx.adjusted_style(FieldStyle::at(cx));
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
        let off = cx.color(cx.tokens.color.text.disabled);
        let (ink, muted) = (cx.ink(Ink::OnPanel), cx.color(cx.tokens.color.text.faint));
        let caption = cx.color(cx.tokens.color.text.muted);
        let ink = Stateful::new(ink).off(States::new(ink, ink, ink, off));
        SelectFaceStyle {
            metrics,
            text: TextLook::new(key.role, cx.host_ink(ink.clone())),
            placeholder: TextLook::new(key.role, cx.host_muted_ink(Stateful::new(muted).off(States::new(muted, muted, muted, off)))),
            chevron: IconLook::new(field.glyph().side, cx.host_ink(ink)),
            thumb: match key.thumb_size.filter(|size| *size != ThumbSize::None) {
                Some(size) => size.pick([cx.tokens.size.thumb.sm, cx.tokens.size.thumb.md, cx.tokens.size.thumb.lg]),
                None if chip => cx.tokens.size.icon.sm,
                None => cx.tokens.size.thumb.sm,
            },
            caption: TextLook::new(TypeRole::Caption, cx.host_muted_ink(Stateful::new(caption).off(States::new(caption, caption, caption, off)))),
            caption_gap: cx.tokens.space.gap.tight,
            mark: cx.tokens.size.icon.md,
            own_mark: cx.tokens.size.icon.md,
            field,
        }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        // At its least the face elides its name to its readable least.
        let run = TextRun::new(cx.resolved.label).look(&self.text_look(cx.style)).elide();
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
        let chevron = [self.chevron(cx.env.get())];
        let (line, leading, trailing) = (self.placed_by(cx.style), self.leading_glyphs(), self.trailing(&chevron));
        let beside = self.lead(cx.style, caption.x) + reserve_in(&line, &leading, trailing);
        if self.fit && self.name {
            // A fitted box is at most a field length, padding included; a longer text elides, down to its readable
            // least.
            let metrics = &cx.style.metrics;
            let length = if metrics.ideal_width > 0.0 { metrics.ideal_width } else { cx.style.field.metrics.ideal_width };
            let room = length - metrics.padding.start - metrics.padding.end - beside;
            text.x = text.x.min(room.max(least));
        }
        Vec2::new(beside + text.x, text.y.max(picture).max(adorned_height_in(&line, &leading, trailing)))
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let chevron = [self.chevron(cx.env.get())];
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
            flow = if self.name { rest.take_start(cx.style.metrics.gap).1 } else { rest };
        }
        let leading = self.leading_glyphs();
        let trailing = self.trailing(&chevron);
        let placed = place_in(flow.rect(), &self.placed_by(cx.style), &leading, trailing, rtl);
        let look = self.text_look(cx.style);
        if let (Some(rect), Some(icon)) = (placed.leading.first(), leading.first()) {
            // design: allow[style/text-role](a glyph takes no text look)
            icon.paint(ui, *rect, cx.resolve(&cx.style.chevron.color), look.role);
        }
        if self.name {
            let run = TextRun::new(cx.resolved.label).look(&look).elide().color(cx.resolve(&look.color));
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
                    ui.draw().text(placed.text, &run);
                }
            }
        }
        if let (Some(rect), Some(chevron)) = (placed.trailing.first(), trailing.first()) {
            // design: allow[style/text-role](a glyph takes no text look)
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
    if cx.activation().is_some_and(|activation| activation.by_key && !activation.repeat) {
        if popup.is_open(cx) {
            popup.close(cx);
        } else {
            popup.open(cx);
        }
    }
}
