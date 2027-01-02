//! `Switch`: an on/off setting that applies at once, a track with a thumb that slides to the on end, or under
//! `SwitchLook::Lamp` a lamp lit while on. Its text is the label step's, as the check box's is; a lamp shows none and
//! keeps its label as its accessible name.

use crate::contract::{
    Animate as _, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Input, MeasureCx, PaintUi, Pointer as _, Role, Styled as _, spec,
};
use crate::runtime::focus::{ActivateKeys, KeyUse};

use crate::display::lamp::{LampInks, lamp_face_unlit, lamp_mark};
use crate::style::{ComponentStyle, FocusLook, StyleColor, StyleCx, SurfaceEdge, SurfaceKind, SurfaceLook, SurfaceStyle, grown, held};
use craft_behavior::{Flow, Metrics, Sense};
use craft_theme::{Stateful, States};
use egui::{CornerRadius, Rect, Stroke, Vec2};

/// Where the thumb rests while the value is mixed: the middle of its travel.
const MIXED_AT: f32 = 0.5;
/// The track's length in track heights (the old `SWITCH_ASPECT`).
const LENGTH_IN_HEIGHTS: f32 = 2.0;

/// The style of a switch.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct SwitchStyle {
    /// The least size, and the padding around the track.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// The track. Full corners are round, whatever the height.
    pub track: SurfaceLook,
    /// The thumb: a round knob surface, with its outline and shadow.
    pub thumb: Stateful<SurfaceStyle>,
    /// The track's length, at least its height: twice the control's icon side.
    pub width: f32,
    /// The track's height: the control's icon side.
    pub height: f32,
    /// Between the track's edge and the thumb.
    pub inset: f32,
    /// The side of the square the lamp look measures, its hit area: `size.control.sm`.
    pub lamp_square: f32,
    /// The side of the lamp face inside that square: `size.icon.sm`. The square grows with a larger one.
    pub lamp_face: f32,
    /// The side of the square the field lamp measures and fills, at most as high as its rect: a control's height.
    pub field_lamp: f32,
    /// The colour the lamp look lights in: `accent.indicator`.
    pub lamp_tone: Stateful<StyleColor>,
    /// The lamp's face while off: the accent's soft tint, so an unlit lamp still reads as the accent's lamp.
    pub lamp_unlit: StyleColor,
    /// The dash inside an enabled lamp when off, made to stand out on `lamp_unlit`: change the two together.
    pub lamp_mark: StyleColor,
}

impl SwitchStyle {
    /// The size of the track, never shorter than it is high.
    fn track_size(&self) -> Vec2 {
        Vec2::new(self.width.max(self.height), self.height)
    }
}

/// How a switch is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum SwitchLook {
    /// A track with a thumb that slides to the on end.
    #[default]
    Track,
    /// A `size.control.sm` square holding a lamp, lit while on, as the lamp of a rack row. Role, keys and binding are
    /// the track's. It shows no text: its label is its accessible name only.
    Lamp,
    /// The lamp look at a field's size: a control-high square the lamp fills, as a form's on/off settings stand in the
    /// field column beside their labels (LoopCraft's dialogs). Everything else is [`SwitchLook::Lamp`]'s.
    FieldLamp,
}

impl SwitchLook {
    fn is_lamp(self) -> bool {
        matches!(self, SwitchLook::Lamp | SwitchLook::FieldLamp)
    }
}

/// A switch over a bool; a `Mixed` binding rests the thumb in the middle (half lights the lamp) and a click turns it
/// on.
#[derive(crate::contract::Component, crate::contract::Props)]
pub struct Switch<'a> {
    #[common]
    common: Common,
    value: Bind<'a, bool>,
    /// How the switch is drawn: a track (the default) or a lamp.
    #[prop]
    look: SwitchLook,
}

impl<'a> Switch<'a> {
    /// A switch of `value`.
    pub fn new(value: Bind<'a, bool>) -> Self {
        Switch { common: Common::new(), value, look: SwitchLook::Track }
    }
}

impl Component for Switch<'_> {
    const ROLE: Role = Role::SWITCH;
    const PARTS: bool = false;
    const LABELLED_AFTER: bool = true;
    const OVERLAYS: bool = false;
    const KEYS: KeyUse = KeyUse::of(Input::Pointer).with_activate(ActivateKeys::Space);
    type Style = SwitchStyle;
    type Output = EditResponse<bool>;

    /// A lamp shows no text beside it: its label names it for assistive tech only, as a rack row's lamp shows none.
    fn shows_label(&self) -> bool {
        !self.look.is_lamp()
    }

    fn style(cx: &StyleCx<'_>, _: SwitchStyleKey) -> SwitchStyle {
        let control = cx.control();
        let colors = &cx.tokens.color;
        let radius = super::round();
        let knob = SurfaceStyle { radius: CornerRadius::same(u8::MAX), ..cx.surface(SurfaceKind::Knob) };
        let states = |knob: SurfaceStyle| States::new(knob, knob, knob, cx.disabled_surface(&knob, colors.line.divider));
        // Under the bare well the knob is the panel's colour: ringed in the muted ink on the dark track while off, flat
        // on the lit track while on.
        let (track, thumb) = if cx.env::<super::ChoiceLook>() == super::ChoiceLook::Well {
            let panel = SurfaceStyle { fill: cx.color(colors.surface.panel).egui(), edge: SurfaceEdge::None, shadow: None, ..knob };
            let ring = Stroke::new(cx.tokens.stroke.medium, cx.color(colors.text.muted).egui());
            let ringed = SurfaceStyle { edge: SurfaceEdge::Border(ring), ..panel };
            (super::lit_track(cx, radius), Stateful::new(ringed).off(states(ringed)).on(states(panel)))
        } else {
            (super::indicator(cx, radius), Stateful::new(knob).off(states(knob)))
        };
        SwitchStyle {
            metrics: Metrics::new().min_size(Vec2::new(0.0, control.height)),
            focus: cx.focus_look(),
            track,
            thumb,
            width: control.icon * LENGTH_IN_HEIGHTS,
            height: control.icon,
            inset: cx.tokens.space.gap.tight,
            lamp_square: cx.tokens.size.control.sm,
            lamp_face: cx.tokens.size.icon.sm,
            field_lamp: control.height,
            lamp_tone: cx.track_fill(cx.color(colors.accent.indicator)),
            lamp_unlit: cx.color(colors.accent.soft),
            lamp_mark: lamp_mark(cx, colors.accent.soft),
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        match self.look {
            SwitchLook::Lamp => Vec2::splat(cx.style.lamp_square.max(grown(cx.style.lamp_face, cx.tokens.size.icon.sm))),
            SwitchLook::FieldLamp => Vec2::splat(cx.style.field_lamp),
            SwitchLook::Track => cx.style.track_size(),
        }
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS
    }

    fn bind(&mut self) -> Option<BindMut<'_, bool>> {
        Some(self.value.reborrow())
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        cx.join_roving();
        if cx.activation().is_some() {
            let on = cx.value().copied().unwrap_or(false);
            cx.set(!on);
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let style = cx.style;
        let on = cx.value().copied().unwrap_or(false);
        if cx.enabled_changed() {
            cx.jump("on", if cx.mixed { MIXED_AT } else { f32::from(u8::from(on)) });
        }
        let at = if cx.mixed { MIXED_AT } else { cx.anim_bool("on", on, spec::CHECK) };
        if self.look.is_lamp() {
            // The face sits in the middle of the square the switch measures, which stays its hit area. A field lamp
            // fills its square at the start of the field column, however wide a filling cell makes its rect.
            let area = cx.content_rect;
            let face = if self.look == SwitchLook::FieldLamp {
                let side = style.field_lamp.min(area.height());
                let start = Flow::new(area, cx.flow.is_rtl()).span(0.0, side);
                Rect::from_center_size(start.center(), Vec2::splat(side))
            } else {
                // A host's cell of a fixed size, as a timeline's track header has, does not grow with the lamp.
                let own = ui.with_style(cx.resolved.variant, |scx| scx.tokens.size.icon.sm);
                Rect::from_center_size(area.center(), Vec2::splat(held(style.lamp_face, own, area.size().min_elem())))
            };
            let mark = (cx.resolved.enabled && !cx.mixed).then_some(style.lamp_mark);
            let draw = ui.draw();
            let inks = LampInks { mark, disabled: draw.disabled_ink() };
            lamp_face_unlit(&draw, face, at, cx.resolve(&style.lamp_tone), style.lamp_unlit, cx.state(), inks);
            return;
        }
        let track = Rect::from_center_size(cx.content_rect.center(), style.track_size());
        let draw = ui.draw();
        draw.surface_look(track, &super::rounded(&style.track, style.height), cx.state());
        let slot = Flow::new(track, cx.flow.is_rtl()).span(at * (track.width() - style.height), style.height);
        let size = style.height - style.inset * 2.0;
        ui.draw().surface_styled(Rect::from_center_size(slot.center(), Vec2::splat(size)), &cx.resolve(&style.thumb));
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<bool> {
        cx.edit_response()
    }
}

#[cfg(feature = "suite")]
pub(crate) mod stories;
