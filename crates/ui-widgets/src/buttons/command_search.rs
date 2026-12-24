//! `CommandSearch`: the command-search opener, a search field's face that fires its command.

use super::ButtonOutput;
use super::face::{self, Arrangement, FaceLook, FaceSpec};
use crate::contract::{Common, Component, Cx, MeasureCx, PaintUi, PartsCx, Pointer as _, Props as _, Role};
use crate::display::{Kbd, KbdStyle};
use crate::primitives::{HAlign, IconSpec};
use crate::runtime::commands::CommandRef;
use crate::runtime::env::Label;
use crate::style::{ComponentStyle, FocusLook, IconLook, StyleCx, SurfaceLook, TextLook, TypeRole};
use crate::text::FieldStyle;
use craft_behavior::{Flow, IconId, Metrics, PartKey, Sense};
use craft_theme::{Flags, Stateful, States};
use egui::{Rect, Vec2};

/// The part the opener shows its command's chord in.
const CHORD: PartKey = PartKey::new("chord");

/// The style of the command-search opener: a text field's surface, padding and glyph, and the placeholder in the
/// colour a field's placeholder takes.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct CommandSearchStyle {
    /// The surface: fill, border and corners.
    #[style(surface)]
    pub surface: SurfaceLook,
    /// Padding, the least size and the gap between parts.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// The placeholder.
    #[style(text)]
    pub text: TextLook,
    /// The search glyph.
    #[style(icon)]
    pub icon: IconLook,
    /// What the shared button face takes. The chord takes its ink from [`Kbd`]'s style.
    #[style(closed = "the sizes of a stacked face and of a trailing arrow, which the opener has none of")]
    face: FaceLook,
    /// The height of the chord where an adjustment made it higher than the tokens do, else 0.
    #[style(closed = "it is the chord's; an `Adjust` of `KbdStyle` changes both")]
    chord: f32,
}

/// The command-search opener: a search field's face showing the search glyph, a placeholder and the chord of its
/// command at the reading end. It takes no text: a click, Enter or Space fires the command, which opens the search.
/// The placeholder is its name; cut to fit, it shows whole in the tooltip, and the chord keeps its width.
#[derive(crate::contract::Component, crate::contract::Props)]
pub struct CommandSearch {
    #[common]
    common: Common,
    glyph: IconSpec<'static>,
    /// The command whose chord the face shows; the opener is bound to it.
    chord: CommandRef,
}

impl CommandSearch {
    /// An opener showing `placeholder` that fires `command`.
    pub fn new(command: impl Into<CommandRef>, placeholder: impl Into<Label>) -> Self {
        let command = command.into();
        CommandSearch { common: Common::new(), glyph: IconSpec::svg(IconId::new("search")), chord: command.clone() }
            .command(command)
            .label(placeholder)
    }

    /// The room the glyph and placeholder take: the content less the chord's slot, `chord` wide, and the gap before it.
    fn face_area(content: Rect, rtl: bool, chord: f32, gap: f32) -> Rect {
        if chord > 0.0 { Flow::new(content, rtl).take_end(chord + gap).1.rect() } else { content }
    }

    fn spec<'s>(&'s self, label: &'s str, style: &CommandSearchStyle) -> FaceSpec<'s> {
        FaceSpec {
            arrangement: Arrangement::Inline,
            label,
            detail: None,
            chord: None,
            role: Some(style.text.role),
            lead: Some(&self.glyph),
            picture: None,
            trail: None,
            loading: false,
            mnemonic: None,
            align: HAlign::Start,
        }
    }
}

impl Component for CommandSearch {
    const ROLE: Role = Role::BUTTON;
    const OVERLAYS: bool = false;
    type Style = CommandSearchStyle;
    type Output = ButtonOutput;

    fn style(cx: &StyleCx<'_>, _: CommandSearchStyleKey) -> CommandSearchStyle {
        let field = cx.adjusted_style(FieldStyle::at(cx));
        // The opener carries no value, so it is never invalid or recording: the field's surface without those edges.
        let mut surface = field.surface;
        if let Some(edge) = &mut surface.border {
            edge.when.retain(|(flags, _)| !flags.0.intersects(Flags::INVALID | Flags::RECORDING));
        }
        surface.inner = None;
        let text = &cx.tokens.color.text;
        let (faint, off) = (cx.color(text.faint), cx.color(text.disabled));
        CommandSearchStyle {
            surface,
            metrics: field.metrics,
            focus: face::focus(cx),
            text: TextLook::new(TypeRole::Body, Stateful::new(faint).off(States::new(faint, faint, faint, off))),
            icon: field.glyph,
            face: FaceLook::of(cx),
            chord: KbdStyle::grown_height(cx, None),
        }
    }

    /// The chord's room is kept at the least width too: the placeholder is cut first.
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let size = face::measure(cx, &self.spec(cx.resolved.label, cx.style), cx.style.icon.side);
        let chord = cx.face(Kbd::command(self.chord.clone())).x;
        if chord > 0.0 { Vec2::new(size.x + cx.style.metrics.gap + chord, size.y.max(cx.style.chord)) } else { size }
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS
    }

    /// The chord's slot at the reading end, taken before the placeholder's room; it paints as the face of its part.
    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let chord = cx.face(Kbd::command(self.chord.clone())).x;
        if chord > 0.0 {
            let (slot, _) = Flow::new(cx.content_rect, cx.flow.is_rtl()).take_end(chord);
            cx.part(CHORD, slot);
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        cx.join_roving();
    }

    fn activated(&self, cx: &Cx<'_, Self>) -> bool {
        cx.activation().is_some()
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let chord = cx.part_if_declared(CHORD).map_or(0.0, |part| part.rect.width());
        let area = Self::face_area(cx.content_rect, cx.flow.is_rtl(), chord, cx.style.metrics.gap);
        face::paint(ui, cx, (&cx.style.text, &cx.style.icon), &cx.style.face, &self.spec(cx.resolved.label, cx.style), area);
        if chord > 0.0 {
            ui.face(CHORD, Kbd::command(self.chord.clone()));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> ButtonOutput {
        ButtonOutput::of(&cx, self.activated(&cx))
    }
}
