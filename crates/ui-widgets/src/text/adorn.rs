//! The adornment layout of a field (18.1): glyphs and buttons before and after the text, placed by one function so a
//! field's parts and its paint read the same rects.

use super::FieldStyle;
use crate::buttons::IconButton;
use crate::contract::{MeasureCx, PaintUi, Props as _};
use crate::controls::disclosure::DisclosureGlyph;
use crate::primitives::{IconSpec, Span, TextRun};
use crate::runtime::env::Label;
use crate::style::marks;
use crate::style::{StyleColor, TextLook, TypeRole, grown};
use craft_behavior::{ColumnKey, Flow, Metrics, PartKey};
use craft_theme::ControlSize;
use egui::{Rect, Vec2, vec2};
use smallvec::SmallVec;

/// The chevron of the up half of a step strip.
const UP_GLYPH: DisclosureGlyph = DisclosureGlyph { open: -1.0, ..DisclosureGlyph::dropdown_form().standing_for(marks::STEP_UP) };
/// The chevron of the down half of a step strip.
const DOWN_GLYPH: DisclosureGlyph = DisclosureGlyph::dropdown_form().standing_for(marks::STEP_DOWN);

/// Something a field draws beside its text.
pub struct Adornment {
    kind: Kind,
}

enum Kind {
    Glyph(IconSpec<'static>),
    Button(PartKey, IconSpec<'static>, Label),
    /// The up and down step halves of a number field's leading arrows, by their part keys.
    Steps(PartKey, PartKey),
    /// Text in the line, of `role`, monospace with `mono`, the gap kept before the text with `apart`; `size` is its
    /// measured run, zero until [`Adornment::measured`].
    Text {
        label: Label,
        role: TypeRole,
        mono: bool,
        apart: bool,
        /// The scale of a monospace run's size, `1.0` unless set ([`Adornment::scaled`]).
        scale: f32,
        /// The case, weight and size the text is set in ([`Adornment::set_in`]); its role is `role`.
        look: Option<TextLook>,
        size: Vec2,
    },
}

impl Adornment {
    /// A decorative icon of the style's glyph side.
    pub fn glyph(icon: impl Into<IconSpec<'static>>) -> Adornment {
        Adornment { kind: Kind::Glyph(icon.into()) }
    }

    /// An icon button, the part `part` named `name`, of the style's button side.
    pub fn button(part: PartKey, icon: impl Into<IconSpec<'static>>, name: Label) -> Adornment {
        Adornment { kind: Kind::Button(part, icon.into(), name) }
    }

    /// A strip of two step halves, `up` above `down`, flush with the box edge: the leading arrows of a number field.
    pub fn steps(up: PartKey, down: PartKey) -> Adornment {
        Adornment { kind: Kind::Steps(up, down) }
    }

    /// Whether this is a step strip.
    pub fn is_steps(&self) -> bool {
        matches!(self.kind, Kind::Steps(..))
    }

    /// The part keys and rects of a step strip's up and down halves in `rect`, one of `place`'s rects; `None` for any
    /// other adornment.
    pub fn halves(&self, rect: Rect) -> Option<[(PartKey, Rect); 2]> {
        let Kind::Steps(up, down) = &self.kind else { return None };
        let (top, bottom) = rect.split_top_bottom_at_fraction(0.5);
        Some([(*up, top), (*down, bottom)])
    }

    /// Text in the field's line, in `role`, such as a unit after a number. It takes the width of
    /// its run, which the field measures with [`Adornment::measured`] before placing it, and sits against the text
    /// with no gap between them.
    pub fn text(label: impl Into<Label>, role: TypeRole) -> Adornment {
        Adornment { kind: Kind::Text { label: label.into(), role, mono: false, apart: false, scale: 1.0, look: None, size: Vec2::ZERO } }
    }

    /// [`text`](Self::text) set in `look`: its role, case, weight and size.
    pub(crate) fn text_in(label: impl Into<Label>, look: &TextLook) -> Adornment {
        Adornment::text(label, TypeRole::Body).set_in(look, TypeRole::Body)
    }

    /// A text adornment in the monospace face, as the text of a monospace field; a glyph or a button is returned as it
    /// is.
    pub fn mono(mut self) -> Adornment {
        if let Kind::Text { mono, .. } = &mut self.kind {
            *mono = true;
        }
        self
    }

    /// A text adornment set in `role` instead, as the prefix of a field whose role changes after it; a glyph, a button
    /// or an [`apart`](Self::apart) text adornment (a unit in its own role) is returned as it is.
    pub fn in_role(mut self, role: TypeRole) -> Adornment {
        if let Kind::Text { role: own, apart: false, .. } = &mut self.kind {
            *own = role;
        }
        self
    }

    /// A text adornment in the letter case, weight and size of `look`, and in its role where the adornment is in `role`:
    /// a field's prefix follows the field's text, and one given a role of its own keeps it. A glyph or a button is
    /// returned as it is.
    pub(crate) fn set_in(mut self, look: &TextLook, role: TypeRole) -> Adornment {
        if let Kind::Text { role: own, look: set, .. } = &mut self.kind {
            if *own == role {
                // design: allow[style/text-role](an adornment that keeps a role of its own takes the rest of the look)
                *own = look.role;
            }
            *set = Some(look.clone());
        }
        self
    }

    /// A monospace text adornment drawn at `scale` times the monospace role's size, as a compact monospace field draws
    /// its text (a monospace face takes the mono role's size whatever the role); any other adornment is returned as it
    /// is. An apart unit is scaled too: the size is the face's, whatever the role. A scale that is not a positive number changes nothing.
    pub(crate) fn scaled(mut self, scale: f32) -> Adornment {
        if scale.is_finite()
            && scale > 0.0
            && let Kind::Text { scale: own, mono: true, .. } = &mut self.kind
        {
            *own = scale;
        }
        self
    }

    /// A text adornment that keeps the gap to the field's text, as a glyph does: a handle in the box, not part of what
    /// the field shows. A glyph or a button is returned as it is.
    pub fn apart(mut self) -> Adornment {
        if let Kind::Text { apart, .. } = &mut self.kind {
            *apart = true;
        }
        self
    }

    /// A text adornment that takes the width of `column` in the column group open around the field, at least its own
    /// run, so a column of fields gives it one width and its text starts at one place. Outside a group, and for a
    /// glyph or a button, it is returned as it is. Measure it first ([`Adornment::measured`]).
    pub fn in_column(mut self, ctx: &egui::Context, column: &ColumnKey) -> Adornment {
        if let Kind::Text { size, .. } = &mut self.kind
            && let Some(width) = crate::layout::ambient_width(ctx, column, size.x)
        {
            size.x = size.x.max(width);
        }
        self
    }

    /// The run of a text adornment; `None` for a glyph or a button.
    fn run(&self) -> Option<TextRun<'_>> {
        let Kind::Text { label, role, mono, scale, look, .. } = &self.kind else { return None };
        let span = Span::new(label.as_str());
        let run = TextRun::spans(vec![if *mono { span.mono() } else { span }]).size_scale(*scale);
        Some(match look {
            Some(look) => run.look(&look.in_role(*role)),
            None => run.role(*role),
        })
    }

    /// The adornment with a text adornment's run measured in `cx`; a glyph or a button is returned as it is.
    pub fn measured<C: crate::contract::Component>(mut self, cx: &MeasureCx<'_, C>) -> Adornment {
        let measured = self.run().map(|run| cx.layout(&run).size());
        if let (Kind::Text { size, .. }, Some(measured)) = (&mut self.kind, measured) {
            *size = measured;
        }
        self
    }

    /// The part key of a button; `None` for a glyph or text.
    pub fn part(&self) -> Option<PartKey> {
        match &self.kind {
            Kind::Button(part, ..) => Some(*part),
            _ => None,
        }
    }

    /// The size the adornment takes in the line: a square for a glyph or a button, the run for text.
    fn extent(&self, line: &FieldLine) -> Vec2 {
        match &self.kind {
            Kind::Glyph(_) => Vec2::splat(line.glyph),
            Kind::Button(..) => Vec2::splat(line.button),
            Kind::Steps(..) => Vec2::new(line.glyph, line.metrics.min_size.y),
            Kind::Text { size, .. } => *size,
        }
    }

    /// The gap between the adornment and its neighbour towards the text: none for text, which reads as part of it,
    /// unless it stands `apart`.
    fn gap_after(&self, line: &FieldLine, innermost: bool) -> f32 {
        if innermost && matches!(self.kind, Kind::Text { apart: false, .. }) { 0.0 } else { line.metrics.gap }
    }

    /// The icon, painted in `color` when there is one.
    fn spec(icon: &IconSpec<'static>, color: Option<StyleColor>) -> IconSpec<'static> {
        IconSpec { color: color.or(icon.color), ..icon.clone() }
    }

    /// Paints the adornment in `rect`, one of `place`'s rects: a glyph or text in `color`, a button as an icon button
    /// face over its part. Text sits on the baseline of the field's line, whose text is in `line`
    /// (`Draw::text_on_line`): a unit in a smaller role than the number shares the number's baseline.
    pub fn paint(&self, ui: &mut PaintUi<'_>, rect: Rect, color: StyleColor, line: TypeRole) {
        self.paint_at(ui, rect, color, line, 1.0);
    }

    /// [`paint`](Self::paint) beside a text set at `scale` times its role's size, whose baseline a text adornment shares.
    pub(crate) fn paint_at(&self, ui: &mut PaintUi<'_>, rect: Rect, color: StyleColor, line: TypeRole, scale: f32) {
        self.paint_in_field(ui, rect, color, line, scale, false);
    }

    pub(super) fn paint_in_field(&self, ui: &mut PaintUi<'_>, rect: Rect, color: StyleColor, line: TypeRole, scale: f32, centre_prefix: bool) {
        match &self.kind {
            Kind::Glyph(icon) => ui.draw().icon(rect, &Self::spec(icon, Some(color))),
            Kind::Button(part, icon, name) => {
                ui.face(*part, IconButton::new(Self::spec(icon, None)).label(name.clone()).focusable(false).size(ControlSize::Sm))
            }
            Kind::Steps(..) => {
                for (glyph, (_, half)) in [&UP_GLYPH, &DOWN_GLYPH].into_iter().zip(self.halves(rect).into_iter().flatten()) {
                    ui.draw().icon(half, &Self::spec(&IconSpec::glyph(glyph), Some(color)));
                }
            }
            Kind::Text { mono, apart, .. } => {
                if let Some(run) = self.run() {
                    if centre_prefix && *mono && !*apart {
                        ui.draw().text(rect, &run.color(color));
                    } else {
                        ui.draw().text_on_line_at(rect, &run.color(color), line, scale);
                    }
                }
            }
        }
    }
}

/// The sizes adornments are placed by.
#[derive(Clone, Copy)]
pub(crate) struct FieldLine {
    /// The side of a glyph.
    pub glyph: f32,
    /// The side of a button.
    pub button: f32,
    /// The sides of a glyph and a button by the tokens.
    pub own: [f32; 2],
    /// The padding at the start and the end by the tokens.
    pub own_pad: [f32; 2],
    /// The field's padding, gap and height.
    pub metrics: Metrics,
}

impl FieldLine {
    /// The line of a field in `style`.
    pub fn of(style: &FieldStyle) -> FieldLine {
        FieldLine { glyph: style.glyph.side, button: style.button, own: style.own, own_pad: style.own_pad, metrics: style.metrics }
    }

    /// The padding at the start and the end, without what an adjustment adds to the tokens'.
    pub fn own_padding(&self) -> (f32, f32) {
        let ([start, end], padding) = (self.own_pad, self.metrics.padding);
        (padding.start.min(start), padding.end.min(end))
    }
}

/// Where the text and each adornment sit.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Placed {
    /// What is left for the text.
    pub text: Rect,
    /// The rects of the leading adornments, in the order given.
    pub leading: SmallVec<[Rect; 2]>,
    /// The rects of the trailing adornments, in the order given.
    pub trailing: SmallVec<[Rect; 2]>,
}

/// The room `first`, the adornment at an end of a line, takes from the box edge, where the field's padding is `padding`
/// and by the tokens `own`. A glyph keeps the padding. A button takes `(line - side) / 2`, the same on every side, so it
/// sits in the line's square, and a step strip none: it is flush with the box edge. Both keep what an adjustment adds to
/// the padding.
fn inset(line: &FieldLine, first: Option<&Adornment>, padding: f32, own: f32) -> f32 {
    let added = (padding - own).max(0.0);
    match first {
        Some(adornment) if adornment.is_steps() => added,
        Some(adornment) if adornment.part().is_some() => ((line.metrics.min_size.y - adornment.extent(line).y) / 2.0).max(0.0) + added,
        _ => padding,
    }
}

/// The width the adornments take from the content rect (the box minus its padding), gaps included, and the change of
/// the edge inset a button makes.
pub fn reserve(style: &FieldStyle, leading: &[Adornment], trailing: &[Adornment]) -> f32 {
    reserve_in(&FieldLine::of(style), leading, trailing)
}

/// [`reserve`] in a line of other sizes than one field style's.
pub(crate) fn reserve_in(line: &FieldLine, leading: &[Adornment], trailing: &[Adornment]) -> f32 {
    let metrics = line.metrics;
    let [start, end] = line.own_pad;
    let edges = inset(line, leading.first(), metrics.padding.start, start) - metrics.padding.start
        + inset(line, trailing.last(), metrics.padding.end, end)
        - metrics.padding.end;
    // The adornment next to the text is the last leading one and the first trailing one.
    let room = |adornments: &[Adornment], innermost: usize| {
        adornments.iter().enumerate().map(|(at, adornment)| adornment.extent(line).x + adornment.gap_after(line, at == innermost)).sum::<f32>()
    };
    edges + room(leading, leading.len().saturating_sub(1)) + room(trailing, 0)
}

/// The height the glyphs and buttons an app enlarged need in the line, 0 while they are the tokens': a field's measure
/// takes the larger of it and its text's.
pub fn adorned_height(style: &FieldStyle, leading: &[Adornment], trailing: &[Adornment]) -> f32 {
    adorned_height_in(&FieldLine::of(style), leading, trailing)
}

/// [`adorned_height`] in a line of other sizes than one field style's.
pub(crate) fn adorned_height_in(line: &FieldLine, leading: &[Adornment], trailing: &[Adornment]) -> f32 {
    let [glyph, button] = line.own;
    let side = |adornment: &Adornment| match adornment.kind {
        Kind::Glyph(_) => grown(line.glyph, glyph),
        Kind::Button(..) => grown(line.button, button),
        Kind::Steps(..) | Kind::Text { .. } => 0.0,
    };
    leading.iter().chain(trailing).map(side).fold(0.0, f32::max)
}

/// Places `leading` from the reading start and `trailing` from the reading end of the field's box (`content`, the
/// content rect, with the padding added back), each `style.metrics.gap` from its neighbour and centred on the line,
/// and leaves the rest to the text; a text adornment next to the text sits against it. A glyph or text at an edge
/// sits one padding from it and a button `(line - side) / 2`, more by what an adjustment adds to the padding. `trailing` is in reading order: its last
/// adornment is at the end. Text adornments are measured first ([`Adornment::measured`]).
pub fn place(content: Rect, style: &FieldStyle, leading: &[Adornment], trailing: &[Adornment], rtl: bool) -> Placed {
    place_in(content, &FieldLine::of(style), leading, trailing, rtl)
}

/// [`place`] in a line of other sizes than one field style's.
pub(crate) fn place_in(content: Rect, line: &FieldLine, leading: &[Adornment], trailing: &[Adornment], rtl: bool) -> Placed {
    let padding = line.metrics.padding;
    let centred = |cell: Rect, height: f32| Rect::from_center_size(cell.center(), vec2(cell.width(), height));
    // A step strip is flush with the box, which an enlarged adornment beside it makes higher.
    let grown = adorned_height_in(line, leading, trailing);
    let height = |adornment: &Adornment, height: f32| if adornment.is_steps() { height.max(grown) } else { height };
    let (before, after) = if rtl { (padding.end, padding.start) } else { (padding.start, padding.end) };
    let rect = Rect::from_min_max(content.min - vec2(before, 0.0), content.max + vec2(after, 0.0));
    let mut flow = Flow::new(rect, rtl);
    let [start, end] = line.own_pad;
    flow = flow.take_start(inset(line, leading.first(), padding.start, start)).1;
    flow = flow.take_end(inset(line, trailing.last(), padding.end, end)).1;
    let mut lead = SmallVec::new();
    for (at, adornment) in leading.iter().enumerate() {
        let extent = adornment.extent(line);
        let (cell, rest) = flow.take_start(extent.x);
        lead.push(centred(cell, height(adornment, extent.y)));
        flow = rest.take_start(adornment.gap_after(line, at + 1 == leading.len())).1;
    }
    let mut trail: SmallVec<[Rect; 2]> = SmallVec::new();
    for (at, adornment) in trailing.iter().enumerate().rev() {
        let extent = adornment.extent(line);
        let (cell, rest) = flow.take_end(extent.x);
        trail.push(centred(cell, height(adornment, extent.y)));
        flow = rest.take_end(adornment.gap_after(line, at == 0)).1;
    }
    trail.reverse();
    Placed { text: flow.rect(), leading: lead, trailing: trail }
}
