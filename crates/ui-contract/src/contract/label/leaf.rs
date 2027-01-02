//! The side label as a leaf component: its node, press state, reset dot and colon.

use super::place::with_tolerance;
use super::props::{
    AfterInk, CaptionInk, FieldLayout, Glyph, GlyphColon, LabelKind, LabelScheme, LinkLabelInk, LinkLabelLook, LinkLabelUnderline, SideLabel,
};
use crate::contract::InBar;
use crate::contract::Tooltip;
use crate::contract::{Component, Props};
use crate::contract::{Cx, MeasureCx, Meta as _, PaintUi, PartsCx, Pointer as _, Styled as _};
use crate::primitives::{DataWidth, IconSpec, PaintShape, StrokeWidth, TextRun, Wrap};
use crate::runtime::access::{Access, Name};
use crate::runtime::env::{Env, Label};
use crate::runtime::words::CommonWords;
use crate::style::{ComponentStyle, Hue, ResetMarkLook, Stateful, StyleColor, StyleCx, SurfaceKind, TextLook, TypeRole};
use craft_behavior::{Flow, IconId, Insets, Metrics, PartKey, PressState, Sense};
use craft_theme::States;
use egui::{Rect, Response, Vec2};
use std::cell::Cell;

/// The part key of the reset dot.
const DOT: PartKey = PartKey::new("reset");

/// The part key of the info mark.
const INFO: PartKey = PartKey::new("info");

/// The style of a control's side label ([`SideLabel`]): no padding, and the look of the reset dot.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct LabelStyle {
    /// Padding, the least size and the gap between parts.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The dot at the label's end that resets the value: filled while the value differs from its default, else a ring. Its
    /// place is `size.handle.sm` wide, which a larger `diameter` leaves.
    pub reset: ResetMarkLook,
    /// The side of the icon before the text.
    pub icon: f32,
    /// The gap between the icon, the text and the detail.
    #[style(closed = "the label step keeps the reset dot's room from the same token; a `TokenAdjust` changes both")]
    gap: f32,
    /// The detail: `text.muted`, `text.disabled` with a disabled control.
    pub detail: Stateful<StyleColor>,
    /// The name: `TypeRole::Label` in the [`CaptionInk`]; after a check box, a radio or a switch, `TypeRole::Body` in
    /// `text.normal` (`text.muted` under [`AfterInk::Muted`] where it passes text contrast). `text.disabled` with a disabled control.
    #[style(text)]
    pub name: TextLook,
    /// The glyph and icon: their own ink (`None`), `text.disabled` with a disabled control.
    pub glyph: Stateful<Option<StyleColor>>,
    /// The width (`stroke.thin`) of a one-line link's underline where the label draws it inside its rect
    /// ([`LinkLabelUnderline::Inside`]); `None` where egui draws it with the text.
    pub underline: Option<f32>,
    /// Whether a link label's underline shows only while hovered, including while it holds a drag outside its bounds.
    /// Applies under [`LinkLabelLook::Hovered`] at standard contrast.
    pub hides_underline: bool,
    /// The width (`stroke.thin`) of the line under an access key's letter.
    #[style(closed = "a label with room under its text shows the text's own underline, which the same token gives; a `TokenAdjust` changes both")]
    key_line: f32,
    /// Whether a disabled link label shows no underline: at high contrast.
    pub drops_underline: bool,
}

impl LabelStyle {
    /// The style of the caption before or above a control, as the app adjusts it: for a component whose measure keeps room for
    /// its caption. Not the style of a link's label, nor of the text after a check box.
    pub fn caption(cx: &StyleCx<'_>) -> LabelStyle {
        cx.adjusted_style(LabelLeaf::style(cx, LabelLeaf::new(Label::default(), 0.0).style_key()))
    }
}

/// What the label leaf reports.
pub(super) struct LabelOutput {
    response: Response,
    pub(super) press: PressState,
    pub(super) hovered: bool,
    pub(super) double_click: bool,
    pub(super) dot_click: bool,
    pub(super) activated: bool,
}

impl crate::contract::Outcome for LabelOutput {
    type Value = crate::contract::NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The side label as a leaf: its own node, press state and reset dot.
#[derive(crate::contract::Component)]
#[component(sample = LabelLeaf::sample)]
pub(super) struct LabelLeaf {
    #[common]
    common: crate::contract::Common,
    pub(super) scrub: bool,
    /// The control behind the label has a reset value.
    pub(super) resettable: bool,
    /// The dot shows: the value differs from the reset value.
    pub(super) differs: bool,
    /// The reset value as the control words it, which the dot's tooltip names; `None` names no default.
    pub(super) default: Option<String>,
    /// The width the dot's slot takes at the end of the label ([`reset_slot`]), 0 without one.
    slot: f32,
    pub(super) icon: Option<IconSpec<'static>>,
    /// The colour the name and the glyph read in, in place of their tone; a disabled control keeps `text.disabled`.
    pub(super) hue: Option<Hue>,
    /// What the info mark at the label's start explains; `None` shows no mark. Only a named text label carries one.
    pub(super) info: Option<Tooltip>,
    /// A glyph shown in place of the name, icon and detail.
    pub(super) glyph: Option<Glyph>,
    /// The detail, resolved in the scope's language.
    pub(super) detail: Option<Label>,
    /// The colon drawn after the name or the glyph text, in the scope's language; a separate run, so the name stays
    /// the one text a narrow room elides.
    pub(super) colon: Option<String>,
    pub(super) baseline: Cell<f32>,
    /// The height of the label's first line: the name's line, the icon and the trailing content, with the padding over it
    /// on both sides, so half of it is where the line's middle lies. A control placed after the label is centred on it.
    pub(super) first_line: Cell<f32>,
    /// The padding of the style the label measured with.
    padding: Cell<Insets>,
    /// The label sits after its control, as a check box's or a radio's text: the name reads in body type at full ink
    /// and wraps in its room instead of eliding.
    #[style_key]
    pub(super) after: bool,
    /// A beside label in a bounded shared column wraps at the column's width.
    pub(super) wrap_name: bool,
    /// The label is a link (`LabelPress::Link`): its name reads in the link look and is underlined.
    #[style_key]
    pub(super) link: bool,
    /// The control the label names takes the label into its own hit target: the label senses nothing itself.
    pub(super) claimed: bool,
    /// The size of the content the label step shows after the text, inside the label: 0 without one.
    pub(super) trailing: Vec2,
    /// The name shows; false for a label that shows only its content (`SideLabel::content_only`).
    pub(super) named: bool,
    /// The words a short label stands for: its accessible name; `None` names it by the text it shows.
    pub(super) words: Option<String>,
    /// The access key the name underlines while Alt is held (`SideLabel::access_key`).
    pub(super) access_key: Option<(char, Option<usize>)>,
    double_click: bool,
    dot_click: bool,
    activated: bool,
}

impl LabelLeaf {
    fn detail_run<'a>(&self, detail: &'a Label, ink: StyleColor) -> TextRun<'a> {
        TextRun::new(detail.as_str()).color(ink).wrap(Wrap::Wrap)
    }

    /// The character of the name its access key underlines in this pass: only while Alt is held, never on macOS, whose
    /// Option types characters. The given index where the character there types the letter, else the first that does.
    fn shown_access_key(&self, cx: &Cx<'_, Self>) -> Option<usize> {
        let (letter, at) = self.access_key?;
        let ctx = &cx.core.ctx;
        if !crate::runtime::pointer::mods(ctx).alt || crate::runtime::windows::os_of(ctx).is_mac() {
            return None;
        }
        let types = |c: char| c.to_uppercase().eq(letter.to_uppercase());
        let text = cx.core.resolved.label;
        at.filter(|at| text.chars().nth(*at).is_some_and(types)).or_else(|| text.chars().position(types))
    }

    /// Whether a name `name` wide wraps in `room`. A name with a detail wraps as soon as the room is narrower, so the
    /// detail starts under it rather than in no room beside it.
    fn name_wraps(&self, ctx: &egui::Context, name: f32, room: f32) -> bool {
        name > if self.detail.is_some() { room } else { with_tolerance(ctx, room) }
    }

    /// The width the trailing content and its gap take at the end of the label.
    fn trailing_width(&self, gap: f32) -> f32 {
        if self.trailing.x > 0.0 { gap + self.trailing.x } else { 0.0 }
    }

    /// The width the info mark and the icon take before the name, each `side` wide and followed by `gap`: the mark
    /// counts in the width the label column reads, so rows with and without one share the control's start edge.
    fn lead_width(&self, side: f32, gap: f32) -> f32 {
        let one = side + gap;
        let mark = if self.info.is_some() { one } else { 0.0 };
        let icon = if self.icon.is_some() { one } else { 0.0 };
        mark + icon
    }

    /// Whether an icon-sized mark (the info mark or the icon) sits on the label's first line.
    fn has_lead(&self) -> bool {
        self.info.is_some() || self.icon.is_some()
    }

    /// The rect `label` the measured label is placed at, less its padding: its text, trailing content and reset dot.
    pub(super) fn content(&self, label: Rect, rtl: bool) -> Flow {
        Flow::new(Flow::new(label, rtl).inset(self.padding.get()), rtl)
    }

    /// The width at the end of the label that is the reset dot's own to press, from its `cell` ([`reset_cell`]).
    pub(super) fn dot_width(&self, cell: f32) -> f32 {
        if cell > 0.0 { cell + self.padding.get().end } else { cell }
    }

    /// Notes the first line of a label whose content has it `first` high with its text's baseline at `baseline`. `least`
    /// is the least height of a label that stands its one line in the middle of it.
    fn note_line(&self, baseline: f32, first: f32, least: f32) {
        let pad = self.padding.get();
        let spare = (least - first - pad.top - pad.bottom).max(0.0);
        self.baseline.set(baseline + pad.top + spare / 2.0);
        self.first_line.set(first + 2.0 * pad.top + spare);
    }

    /// The cell of the dot in `flow`, the label's content: the slot without the `gap` that sets it off the text.
    fn mark_cell(&self, flow: Flow, gap: f32) -> Rect {
        flow.take_end((self.slot - gap).max(0.0)).0
    }

    fn sample() -> Self {
        LabelLeaf::new(Label::from("Opacity"), 0.0)
    }

    pub(super) fn new(text: Label, slot: f32) -> Self {
        LabelLeaf {
            common: crate::contract::Common::new(),
            scrub: false,
            resettable: false,
            differs: false,
            default: None,
            slot,
            icon: None,
            hue: None,
            info: None,
            glyph: None,
            detail: None,
            colon: None,
            baseline: Cell::new(0.0),
            first_line: Cell::new(0.0),
            padding: Cell::new(Insets::uniform(0.0)),
            after: false,
            wrap_name: false,
            link: false,
            claimed: false,
            trailing: Vec2::ZERO,
            named: true,
            words: None,
            access_key: None,
            double_click: false,
            dot_click: false,
            activated: false,
        }
        .label(text)
    }
}

impl Component for LabelLeaf {
    const ROLE: crate::contract::Role = crate::contract::Role::LABEL;
    // A link label is a link to assistive technology too, not a second name of its control.
    const ALT_ROLES: &'static [crate::contract::Role] = &[crate::contract::Role::LINK];
    const OVERLAYS: bool = false;
    // The label is no key target: Enter and Space go to its control, which a click on the label focuses.
    const KEYS: crate::runtime::focus::KeyUse =
        crate::runtime::focus::KeyUse::of(Self::INPUT).with_activate(crate::runtime::focus::ActivateKeys::Neither);
    type Style = LabelStyle;
    type Output = LabelOutput;

    fn shows_label(&self) -> bool {
        self.glyph.is_none()
    }

    fn style(cx: &StyleCx<'_>, key: LabelLeafStyleKey) -> LabelStyle {
        LabelStyle {
            metrics: Metrics::new(),
            reset: cx.reset_mark(),
            icon: cx.control().icon,
            gap: cx.tokens.space.gap.inline,
            detail: {
                let (muted, off) = (cx.color(cx.tokens.color.text.muted), cx.color(cx.tokens.color.text.disabled));
                Stateful::new(muted).off(States::new(muted, muted, muted, off))
            },
            // A caption reads as secondary; a check box's or a radio's text after it is the control's own.
            name: {
                let text = &cx.tokens.color.text;
                let caption = match cx.env::<CaptionInk>() {
                    CaptionInk::Normal => text.normal,
                    // The faint ink only where it still reads as text on every surface a label sits on, as `AfterInk::Muted`.
                    CaptionInk::Faint if legible_on_surfaces(cx, text.faint) => text.faint,
                    _ => text.muted,
                };
                // The label stays clickable, so the muted ink must still pass text contrast on every surface a label sits on;
                // in a theme where it would not, the label keeps the full ink.
                let muted = cx.env::<AfterInk>() == AfterInk::Muted && legible_on_surfaces(cx, text.muted);
                let after = if muted { text.muted } else { text.normal };
                let (role, ink) = if key.after { (TypeRole::Body, after) } else { (TypeRole::Label, caption) };
                let neutral = cx.env::<LinkLabelInk>() == LinkLabelInk::Neutral;
                if key.link && !neutral {
                    // A link label keeps its role, so it takes the room of the caption it is, in the link's ink.
                    TextLook { role, ..cx.link_look(true) }
                } else {
                    // A neutral link label reads in the body ink; its underline still marks it.
                    let ink = if key.link { text.normal } else { ink };
                    let (ink, off) = (cx.color(ink), cx.color(text.disabled));
                    TextLook::new(role, Stateful::new(ink).off(States::new(ink, ink, ink, off)))
                }
            },
            glyph: {
                let off = Some(cx.color(cx.tokens.color.text.disabled));
                Stateful::new(None).off(States::new(None, None, None, off))
            },
            underline: (cx.env::<LinkLabelUnderline>() == LinkLabelUnderline::Inside).then_some(cx.tokens.stroke.thin),
            hides_underline: cx.env::<LinkLabelLook>() == LinkLabelLook::Hovered && cx.contrast() != craft_theme::Contrast::High,
            key_line: cx.tokens.stroke.thin,
            drops_underline: cx.contrast() == craft_theme::Contrast::High,
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let (padding, least) = (cx.style.metrics.padding, cx.style.metrics.min_size.y);
        self.padding.set(padding);
        let line = cx.layout(&TextRun::new(cx.resolved.label).look(&cx.style.name));
        let name = line.size();
        if let Some(glyph) = &self.glyph {
            let (shown, baseline) = match glyph {
                Glyph::Icon(_) => {
                    let height = cx.style.icon.max(name.y);
                    (Vec2::new(cx.style.icon, height), line.first_baseline + (height - name.y) / 2.0)
                }
                Glyph::Text(text) => {
                    let run = cx.layout(&TextRun::new(text.as_str()));
                    let colon = self.colon.as_deref().map_or(0.0, |colon| cx.layout(&TextRun::new(colon)).size().x);
                    (run.size() + Vec2::new(colon, 0.0), run.first_baseline)
                }
            };
            self.note_line(baseline, shown.y, least);
            return Vec2::new(shown.x + self.slot, shown.y);
        }
        if !self.named {
            let height = self.trailing.y.max(name.y);
            self.note_line(line.first_baseline + (height - name.y) / 2.0, height, least);
            return Vec2::new(self.trailing.x + self.slot, height);
        }
        let room = match cx.proposal {
            craft_behavior::Proposal::Width(width) => Some(width - padding.start - padding.end),
            _ => cx.room,
        };
        let colon = self.colon.as_deref().map_or(0.0, |colon| cx.layout(&TextRun::new(colon).look(&cx.style.name)).size().x);
        let icon = self.lead_width(cx.style.icon, cx.style.gap);
        let trailing = self.trailing_width(cx.style.gap);
        // A name wider than the room the icon, colon, content and slot leave wraps there. The label step proposes a width
        // only for a name that wraps in it, so the answer to one does not depend on `wrap_name`, which the step sets
        // after it measured the name's natural width.
        let proposed = matches!(cx.proposal, craft_behavior::Proposal::Width(_));
        let mut name = name;
        if (self.after || self.wrap_name || proposed)
            && let Some(room) = room
        {
            let left = (room - self.slot - icon - colon - trailing).max(0.0);
            if self.name_wraps(cx.ui.ctx(), name.x, left) {
                name = cx.layout_at(&TextRun::new(cx.resolved.label).look(&cx.style.name).wrap(Wrap::Wrap), left).size();
            }
        }
        let wrapped = name.y > line.size().y;
        let (mut width, mut height) = (name.x + colon + icon, name.y);
        let first = line.size().y.max(if self.has_lead() { cx.style.icon } else { 0.0 }).max(self.trailing.y);
        if self.has_lead() {
            height = height.max(cx.style.icon);
        }
        if let Some(detail) = &self.detail {
            let run = self.detail_run(detail, cx.style.detail.off.rest);
            if wrapped {
                // After a wrapped name the detail starts under it.
                let left = room.map_or(f32::INFINITY, |room| (room - self.slot - icon - trailing).max(0.0));
                let detail = cx.layout_at(&run, left).size();
                width = width.max(icon + detail.x);
                height += detail.y;
            } else {
                // The detail wraps in the room the name and the gap leave.
                let left = room.map_or(f32::INFINITY, |room| (room - self.slot - width - trailing - cx.style.gap).max(0.0));
                let detail = cx.layout_at(&run, left).size();
                width += cx.style.gap + detail.x;
                height = height.max(detail.y);
            }
        }
        width += trailing;
        height = height.max(self.trailing.y);
        if wrapped {
            // A wrapped name starts on the first line, which the icon and the content share.
            self.note_line(line.first_baseline + (first - line.size().y) / 2.0, first, 0.0);
        } else {
            // The text sits at the row's vertical centre, so an icon taller than the text moves the baseline down.
            self.note_line(line.first_baseline + (height - name.y) / 2.0, height, least);
        }
        Vec2::new(width + self.slot, height)
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        if self.link {
            access.role(crate::contract::Role::LINK);
        }
        if let Some(words) = &self.words {
            access.name(Name::Text(words.clone()));
        }
    }

    /// A click on the label focuses its control (the scope's `FieldLabel::activated`), so a label takes clicks; a
    /// claimed label is its control's to sense.
    fn sense(&self) -> Sense {
        if self.claimed {
            Sense::empty()
        } else if self.scrub {
            Sense::CLICK | Sense::DRAG
        } else {
            Sense::CLICK
        }
    }

    fn parts(&mut self, _rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let content = Flow::new(cx.content_rect, cx.flow.is_rtl());
        if self.slot > 0.0 && self.differs {
            let mark = self.mark_cell(content, cx.style.gap);
            let words = cx.env.words::<CommonWords>();
            let tip = match &self.default {
                Some(value) => words.reset_to_value.fill(&[("value", value.as_str())]),
                None => words.reset_to_default.as_str().to_owned(),
            };
            cx.part(DOT, mark).sense(Sense::CLICK).state_layer().tooltip(tip).pointer_only("the Reset command");
        }
        if let Some(info) = self.info.clone() {
            // A hover-only part: it shows its tooltip and senses no press, so it needs no stop of its own; the
            // control's description carries its text to the keyboard.
            let (mark, _) = content.take_start(cx.style.icon);
            cx.part(INFO, mark).tooltip(info);
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        use crate::contract::Pointer as _;
        self.double_click = cx.double_pressed() && self.resettable;
        self.dot_click = self.slot > 0.0 && self.differs && cx.part(DOT).press.phase.is_click();
        self.activated = cx.activation().is_some();
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let flow = Flow::new(cx.content_rect, cx.core.env.direction().is_rtl());
        let mark = self.mark_cell(flow, cx.style.gap);
        let mut rest = flow.take_end(self.slot).1;
        // A hue inks the name and the glyph in place of their tone, read against the surface the label sits on; a
        // disabled control keeps `text.disabled`.
        let hue = self
            .hue
            .filter(|_| cx.resolved.enabled)
            .map(|hue| ui.with_style(cx.resolved.variant, |scx| scx.hue_ink(hue, craft_theme::Rgba::from(scx.surface(cx.env.surface()).fill))));
        let draw = ui.draw();
        let ink = cx.resolve(&cx.style.glyph).or(hue);
        let icon_of = |icon: &IconSpec<'static>| IconSpec { color: ink.or(icon.color), ..icon.clone() };
        // A wrapped name starts on the first line, which the icon and the content share; a one-line label sits at the
        // row's vertical centre.
        let line = draw.layout(&TextRun::new(cx.core.resolved.label).look(&cx.style.name), f32::INFINITY).size();
        let wrapped = (self.after || self.wrap_name) && self.glyph.is_none() && {
            let colon = self.colon.as_deref().map_or(0.0, |colon| draw.layout(&TextRun::new(colon).look(&cx.style.name), f32::INFINITY).size().x);
            let icon = self.lead_width(cx.style.icon, cx.style.gap);
            self.name_wraps(ui.ui.ctx(), line.x, rest.rect().width() - self.trailing_width(cx.style.gap) - icon - colon)
        };
        let line = line.y;
        let first = line.max(if self.has_lead() { cx.style.icon } else { 0.0 }).max(self.trailing.y);
        let middle = if wrapped { cx.content_rect.top() + first / 2.0 } else { cx.content_rect.center().y };
        if self.trailing.x > 0.0 {
            rest = rest.take_end(self.trailing_width(cx.style.gap)).1;
        }
        if !self.named {
            // The content is the label: the step shows it in the label's rect.
            if self.slot > 0.0 {
                draw.reset_mark(&cx.style.reset, mark.center(), self.differs);
            }
            return;
        }
        let centred = |rect: Rect, height: f32| Rect::from_min_size(egui::pos2(rect.min.x, middle - height / 2.0), Vec2::new(rect.width(), height));
        if let Some(glyph) = &self.glyph {
            match glyph {
                Glyph::Icon(icon) => {
                    draw.icon(centred(rest.take_start(cx.style.icon).0, cx.style.icon), &icon_of(icon));
                }
                Glyph::Text(text) => {
                    let run = inked(text.as_str(), ink);
                    let size = draw.layout(&run, rest.rect().width()).size();
                    let (cell, after) = rest.take_start(size.x);
                    draw.text(centred(cell, size.y), &run);
                    if let Some(colon) = self.colon.as_deref() {
                        let run = inked(colon, ink);
                        let width = draw.layout(&run, f32::INFINITY).size().x;
                        draw.text(centred(after.take_start(width).0, size.y), &run);
                    }
                }
            }
        } else {
            if self.info.is_some() {
                // The mark reads in the detail's quiet ink, which a disabled control dims with the rest.
                let (cell, after) = rest.take_start(cx.style.icon);
                draw.icon(centred(cell, cx.style.icon), &IconSpec::svg(IconId::new("info")).color(cx.resolve(&cx.style.detail)));
                rest = after.take_start(cx.style.gap).1;
            }
            if let Some(icon) = &self.icon {
                let (cell, after) = rest.take_start(cx.style.icon);
                draw.icon(centred(cell, cx.style.icon), &icon_of(icon));
                rest = after.take_start(cx.style.gap).1;
            }
            // A name wider than its room elides, or wraps after its control; the full text stays the accessible name.
            let name_ink = hue.unwrap_or_else(|| cx.resolve(&cx.style.name.color));
            let colon = self.colon.as_deref().map(|colon| TextRun::new(colon).look(&cx.style.name).color(name_ink));
            let colon_width = colon.as_ref().map_or(0.0, |run| draw.layout(run, f32::INFINITY).size().x);
            // A disabled link is not underlined at high contrast, where its color stands only a small step from an
            // enabled one's.
            let enabled = cx.core.resolved.enabled;
            let shown = if cx.style.hides_underline { enabled && cx.hover().over } else { enabled || !cx.style.drops_underline };
            let underlined = self.link && shown;
            let underline = cx.style.underline.filter(|_| underlined && !wrapped);
            let key = self.shown_access_key(cx);
            let named = if underlined && underline.is_none() {
                // Where the line comes and goes with the pointer, the access key's letter is laid out on its own under the
                // line too, so the name has the same kerning in both states and no letter moves.
                let mut lined = TextRun::mnemonic(cx.core.resolved.label, key.filter(|_| cx.style.hides_underline));
                for span in &mut lined.spans {
                    span.apart = span.underline;
                    span.underline = true;
                }
                lined
            } else {
                TextRun::mnemonic(cx.core.resolved.label, key)
            };
            let run = named.look(&cx.style.name).color(name_ink);
            let mut run = if wrapped { run.wrap(Wrap::Wrap) } else { run.elide() };
            let room = (rest.rect().width() - colon_width).max(0.0);
            let mut name = draw.layout(&run, room).size();
            if key.is_some() && !wrapped {
                // The underlined letter is laid out on its own, without the kerning to its neighbours, so the name can
                // be a hair wider than the plain name its cell was measured for. Only the plain name's width decides
                // whether it elides and where the colon sits, so holding Alt moves and cuts nothing of a name that fits.
                let plain = draw.layout(&TextRun::new(cx.core.resolved.label).look(&cx.style.name).elide(), room);
                if !plain.elided {
                    run = run.wrap(Wrap::Line);
                    name.x = plain.size().x;
                }
            }
            let (name_rect, after) = rest.take_start(name.x);
            let name_at =
                if wrapped { Rect::from_min_size(egui::pos2(name_rect.min.x, middle - line / 2.0), name) } else { centred(name_rect, name.y) };
            let painted = draw.text(name_at, &run);
            // As a link's below: where the label's rect cuts the text box's bottom edge, the label underlines the letter
            // itself, inside the rect.
            let thin = cx.style.key_line;
            if let Some(at) = key.filter(|_| !wrapped && !underlined)
                && name_at.bottom() + thin / 2.0 > cx.rect.bottom()
                && let Some((text, row, runs)) = painted.painted_lines(ui.ui.ctx(), ui.ui.layer_id()).into_iter().next()
                && cx.core.resolved.label.chars().nth(at).is_some_and(|letter| text.chars().nth(at) == Some(letter))
                && let Some((x, width)) = runs.iter().flat_map(|run| run.positions.iter().zip(&run.widths)).nth(at)
            {
                let left = draw.text_x(name_at, &run, &painted) + row.min.x + x;
                let y = cx.rect.bottom() - thin / 2.0;
                draw.stroke(&PaintShape::Path(vec![egui::pos2(left, y), egui::pos2(left + width, y)]), StrokeWidth::Thin, name_ink);
            }
            if let Some(width) = underline {
                // egui's underline lies on the text box's bottom edge, which a rect shorter than the box would clip.
                let y = name_at.bottom().min(cx.rect.bottom()) - width / 2.0;
                draw.stroke(
                    &PaintShape::Path(vec![egui::pos2(name_at.left(), y), egui::pos2(name_at.right(), y)]),
                    DataWidth::points(width),
                    name_ink,
                );
            }
            let after = match colon {
                Some(run) => {
                    let (colon_rect, after) = after.take_start(colon_width);
                    draw.text(centred(colon_rect, if wrapped { line } else { name.y }), &run);
                    after
                }
                None => after,
            };
            if let Some(detail) = &self.detail {
                let run = self.detail_run(detail, cx.resolve(&cx.style.detail));
                if wrapped {
                    let under = Rect::from_min_max(egui::pos2(rest.rect().min.x, name_at.bottom()), rest.rect().max);
                    let size = draw.layout(&run, under.width()).size();
                    let at = Flow::new(under, cx.core.env.direction().is_rtl()).take_start(size.x).0;
                    draw.text(Rect::from_min_size(at.min, size), &run);
                } else {
                    let (_, detail_flow) = after.take_start(cx.style.gap);
                    let size = draw.layout(&run, detail_flow.rect().width()).size();
                    draw.text(centred(detail_flow.rect(), size.y), &run);
                }
            }
        }
        if self.slot > 0.0 {
            draw.reset_mark(&cx.style.reset, mark.center(), self.differs);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> LabelOutput {
        LabelOutput {
            response: cx.core.response.clone(),
            press: cx.core.press,
            hovered: cx.core.response.hovered(),
            double_click: self.double_click,
            dot_click: self.dot_click,
            activated: self.activated,
        }
    }
}

/// The width the reset dot's slot takes at the end of the label of `side`: `space.gap.inline`, which sets the dot off
/// the text, and the dot's cell. 0 for a label that shows no dot.
pub(super) fn reset_slot(env: &Env, side: &SideLabel, resettable: bool) -> f32 {
    if resettable && side.reset_dot { env.tokens.space.gap.inline + env.tokens.size.handle.sm } else { 0.0 }
}

/// The width of the reset dot's own cell in a [`reset_slot`] of `slot`: the slot without its gap, 0 without a dot.
pub(super) fn reset_cell(env: &Env, slot: f32) -> f32 {
    (slot - env.tokens.space.gap.inline).max(0.0)
}

/// The colon a beside label draws after its shown text in a form (`LabelScheme::Form`), unless that text ends in one:
/// a text label's, in a bar a glyph text's as well ("X:"), and under `GlyphColon::Form` a glyph caption's. An
/// inspector's labels draw none. The label's node and the control keep the name as given.
pub(super) fn colon(env: &Env, side: &SideLabel, text: &Label) -> Option<String> {
    if side.layout != FieldLayout::Beside || env.values.get::<LabelScheme>() == LabelScheme::Inspector {
        return None;
    }
    let text = match &side.kind {
        LabelKind::Text | LabelKind::Short(_) if env.values.get::<super::props::CaptionColon>() == super::props::CaptionColon::Bare => return None,
        LabelKind::Text | LabelKind::Short(_) => env.view().resolve(side.kind.shown(text)),
        LabelKind::Glyph(glyph) if env.values.get::<InBar>().0 || (glyph.caption && env.values.get::<GlyphColon>() == GlyphColon::Form) => {
            match glyph.resolved(env.view()) {
                Glyph::Text(text) => text,
                Glyph::Icon(_) => return None,
            }
        }
        _ => return None,
    };
    if text.as_str().is_empty() || text.as_str().ends_with([':', '\u{ff1a}']) {
        return None;
    }
    Some(colon_of(&env.words::<CommonWords>()))
}

/// Whether `ink` passes text contrast on every surface a label sits on: chrome, the bars, background, panel, dialog
/// and popup. Translucent ink is measured as it shows over each.
fn legible_on_surfaces(cx: &StyleCx<'_>, ink: craft_theme::Rgba) -> bool {
    let min = craft_theme::text_contrast_min(cx.contrast());
    let bars = [SurfaceKind::MenuBar, SurfaceKind::OptionsBar, SurfaceKind::ToolBar, SurfaceKind::StatusBar];
    let rest = [SurfaceKind::Chrome, SurfaceKind::Background, SurfaceKind::Panel, SurfaceKind::Dialog, SurfaceKind::Popup];
    bars.into_iter().chain(rest).all(|kind| {
        let fill = craft_theme::Rgba::from(cx.surface(kind).fill);
        craft_theme::contrast_ratio(craft_theme::over(ink, fill), fill) >= min
    })
}

/// `text` in `ink`, or in the run's own ink without one.
fn inked(text: &str, ink: Option<StyleColor>) -> TextRun<'_> {
    ink.map_or_else(|| TextRun::new(text), |ink| TextRun::new(text).color(ink))
}

/// The colon of the scope's language that follows a caption's name.
#[doc(hidden)]
pub fn colon_of(words: &CommonWords) -> String {
    words.caption.fill(&[("caption", "")])
}
