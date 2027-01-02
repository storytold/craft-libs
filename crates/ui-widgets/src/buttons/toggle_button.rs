//! `ToggleButton`: a button that stays pressed while on.

use super::face::{self, Arrangement, FaceLook, FaceSpec};
use super::{SwitchMeaning, SwitchTones};
use crate::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Focus as _, MeasureCx, Name, Outcome, PaintUi, Pointer as _, Props, Role,
};
use crate::primitives::IconSpec;
use crate::runtime::commands::CommandRef;
use crate::runtime::env::Label;
use crate::runtime::focus::KeyUse;
use crate::style::{ComponentStyle, FocusLook, IconLook, StyleCx, SurfaceLook, TextLook, TypeRole, UiTokens};
use craft_behavior::{Metrics, Sense};
use craft_keymap::{Chord, Key};
use craft_theme::{Flags, Variant};
use egui::Vec2;

/// The chords an armed button keeps.
const ESCAPE: &[Chord] = &[Chord::plain(Key::Escape)];

/// The style of a toggle button.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[style(variants = [Variant::SECONDARY, Variant::GHOST])]
#[non_exhaustive]
pub struct ToggleButtonStyle {
    /// The surface: fill, border and corners.
    #[style(surface)]
    pub surface: SurfaceLook,
    /// Padding, the least size and the gap between parts.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// The label.
    #[style(text)]
    pub text: TextLook,
    /// The leading and trailing icons. The large leading icon of a stacked button takes only its ink from here.
    #[style(icon)]
    pub icon: IconLook,
    /// The sizes of a stacked button, the trailing arrow's in a ribbon, and what the gap between the parts adds to the gap
    /// of `metrics`.
    #[style(closed = "the button is measured from the tokens its sizes come from; a `TokenAdjust` changes both")]
    face: FaceLook,
}

/// A secondary-looking button that stays pressed while on: it takes the accent fill and edge, and its raised surface
/// draws pressed in. A click flips the value; AccessKit reports the button toggled. An `icon_only` button looks like an
/// `IconButton`: its icon on a ghost square, the accent plate while on, and the label as its accessible name.
/// `Variant::GHOST` draws flat: a labelled toggle has no edge at rest, and an icon-only one's on plate has an edge
/// at high contrast alone.
#[derive(crate::contract::Component, crate::contract::Props)]
pub struct ToggleButton<'a> {
    #[common]
    common: Common,
    /// `None` for a button bound to a toggle command, which owns the state.
    value: Option<Bind<'a, bool>>,
    /// A leading icon.
    #[prop(into)]
    icon: Option<IconSpec<'a>>,
    /// The leading icon while the button is on, in place of `icon`.
    #[prop(into)]
    on_icon: Option<IconSpec<'a>>,
    /// An icon at the reading end, mirrored right to left.
    #[prop(into)]
    trailing_icon: Option<IconSpec<'a>>,
    /// The text the face paints instead of its label, which remains the accessible name.
    #[prop(into)]
    painted: Option<Label>,
    /// The type role of the label, for a path or a value in `Mono`; the label role by default.
    #[style_key]
    #[prop]
    role: Option<TypeRole>,
    /// Shows only the icon, as an `IconButton` does; the label stays the accessible name.
    #[style_key]
    #[prop(flag)]
    icon_only: bool,
    /// While on, the button keeps Escape and turns itself off with it, so Escape in a dialog ends the armed mode before
    /// it closes the dialog. Off, the button keeps no Escape.
    #[prop(flag)]
    escape_disarms: bool,
    /// The name a screen reader hears when it differs from the face (a modifier key's symbol face).
    #[prop]
    spoken: Option<Label>,
    /// How the icon and label are laid out: beside each other, or the icon over the label.
    #[style_key]
    #[prop]
    arrangement: Arrangement,
    /// What the button switches (Mute, Solo, Record), for an app that lights those in their own tones
    /// (`SwitchTones::Status`); elsewhere it changes nothing.
    #[style_key]
    #[prop]
    meaning: Option<SwitchMeaning>,
    /// How the button shows that it is on, in place of the place's: a toggle otherwise takes the scope's
    /// [`ActiveLook`](super::ActiveLook), the accent's soft plate by default. A track's targeting switch that
    /// shows the track's name is a solid accent tile while on (`HeaderLayout::LabelTarget` in the timeline).
    #[style_key]
    #[prop]
    active_look: Option<super::ActiveLook>,
    /// Where the icons and the label sit in a button wider than they are: centred unless set. A full-width toggle
    /// that is a row of a list (a sort order, a version) names its item at the reading start, as the plain rows
    /// beside it do; its trailing icon then stays at the reading end. A stacked toggle (`Arrangement::Stacked`) keeps
    /// its icon and label centred whatever this says.
    #[prop]
    align: crate::primitives::HAlign,
}

impl<'a> ToggleButton<'a> {
    /// A button named `label` that edits `value`.
    pub fn new(label: impl Into<Label>, value: Bind<'a, bool>) -> Self {
        ToggleButton {
            common: Common::new(),
            value: Some(value),
            icon: None,
            on_icon: None,
            trailing_icon: None,
            painted: None,
            role: None,
            icon_only: false,
            escape_disarms: false,
            spoken: None,
            arrangement: Arrangement::default(),
            meaning: None,
            active_look: None,
            align: crate::primitives::HAlign::Center,
        }
        .label(label)
    }

    /// A button bound to a toggle `command`: its label, enabled state and checked state follow the command.
    pub fn command(command: impl Into<CommandRef>) -> Self {
        let button = ToggleButton {
            common: Common::new(),
            value: None,
            icon: None,
            on_icon: None,
            trailing_icon: None,
            painted: None,
            role: None,
            icon_only: false,
            escape_disarms: false,
            spoken: None,
            arrangement: Arrangement::default(),
            meaning: None,
            active_look: None,
            align: crate::primitives::HAlign::Center,
        };
        <ToggleButton as Props>::command(button, command)
    }

    fn spec<'s>(&'s self, label: &'s str, text: &'s TextLook, on: bool) -> FaceSpec<'s> {
        let lead = if on { self.on_icon.as_ref().or(self.icon.as_ref()) } else { self.icon.as_ref() };
        FaceSpec {
            arrangement: self.arrangement,
            label: if self.icon_only { "" } else { self.painted.as_ref().map_or(label, Label::as_str) },
            text,
            lead,
            picture: None,
            trail: self.trailing_icon.as_ref(),
            loading: false,
            mnemonic: None,
            align: self.align,
            chord: None,
            detail: None,
        }
    }
}

impl Component for ToggleButton<'_> {
    const ROLE: Role = Role::BUTTON;
    const PARTS: bool = false;
    const OVERLAYS: bool = false;
    type Style = ToggleButtonStyle;
    type Output = ToggleButtonOutput;

    fn shows_label(&self) -> bool {
        !self.icon_only
    }

    fn style(cx: &StyleCx<'_>, key: ToggleButtonStyleKey) -> ToggleButtonStyle {
        // An icon-only toggle draws as an icon button: the ghost square, with the on plate while on. A labelled one in a
        // ribbon is flat at rest as the ribbon's push buttons are (`placed`): no edge until the pointer is over it, and
        // the on plate while on. Over a picture both are flat in the scrim's ink (`over_picture`).
        // A switch whose meaning has a tone of its own lights in it where the app asks for that (`SwitchTones`); a
        // labelled one is then a small filled tile at rest.
        let tone = match cx.env::<SwitchTones>() {
            SwitchTones::Status => key.meaning,
            SwitchTones::RecordOnly if cx.contrast() == craft_theme::Contrast::Standard => {
                key.meaning.filter(|meaning| *meaning == SwitchMeaning::Record)
            }
            _ => None,
        }
        .map(SwitchMeaning::tone);
        // A labelled switch that lights only its glyph (`ActiveLook::Ink`) keeps its face and lights the glyph in the
        // tone, its label unchanged: a labelled Record pill with its dot lit.
        let lit_glyph = tone.filter(|_| !key.icon_only && key.active_look == Some(super::ActiveLook::Ink));
        let tile = tone.is_some() && !key.icon_only && lit_glyph.is_none();
        let ghost = cx.variant == Variant::GHOST;
        // A labelled secondary toggle in an app whose labelled toggles are flat while off draws as the ghost.
        let labelled = !key.icon_only && cx.variant == Variant::SECONDARY;
        let look = cx.env::<super::TextToggleLook>();
        let flat = labelled && look.flat;
        let filled = labelled
            && look.filled
            && cx.contrast() == craft_theme::Contrast::Standard
            && !matches!(cx.env::<super::ControlPlace>(), super::ControlPlace::Ribbon | super::ControlPlace::OverPicture);
        let cx = &if key.icon_only {
            super::over_picture(&cx.with_variant(Variant::GHOST))
        } else if tile || filled {
            cx.with_variant(super::FILLED)
        } else if flat {
            super::over_picture(&cx.with_variant(Variant::GHOST))
        } else {
            super::placed(cx)
        };
        let off = face::arranged_look(cx, key.arrangement);
        let on = match (tone, key.active_look) {
            (Some(tone), _) if lit_glyph.is_some() => face::tone_glyph_parts(&off, cx, tone),
            (Some(tone), _) => face::tone_parts(cx, tone),
            (None, Some(look)) => face::active_parts(cx, look),
            // A toggle shows on as the scope's toggles do: the accent's soft plate by default, the pressed fill in an app
            // whose toggles had it (FilmCraft's `ActiveLook::Pressed`); a labelled one as the app's labelled toggles
            // where it names their own look (`TextToggleLook`).
            (None, None) => {
                let own = (!key.icon_only).then(|| cx.env::<super::TextToggleLook>().look).flatten();
                face::active_parts(cx, own.unwrap_or_else(|| cx.env::<super::ActiveLook>()))
            }
        };
        let (mut text, mut icon) = face::ink(cx);
        text.role = key.role.unwrap_or(text.role);
        let (mut surface, metrics) = if key.icon_only {
            let face = match (tone, key.active_look) {
                // An explicitly solid switch moves the tone from its glyph onto its tile,
                // so a sequencer's record key changes shape as well as colour when armed.
                (Some(_), Some(super::ActiveLook::Solid)) => {
                    let mut face = face::icon_face_on(cx, &on);
                    let ink = on.fill.off.rest;
                    face.glyph.color.off.rest = ink;
                    face.glyph.color.off.hover = ink;
                    face.glyph.color.off.pressed = ink;
                    face
                }
                (Some(tone), _) => face::tone_icon_face(cx, tone),
                (None, Some(_)) => face::icon_face_on(cx, &on),
                (None, None) => face::icon_face(cx),
            };
            icon = face.glyph;
            let mut surface = face.surface;
            // At high contrast the on plate keeps the edge of its look, which shows its bounds.
            if ghost && (cx.contrast() == craft_theme::Contrast::Standard || on.edge.is_none()) {
                surface.border = None;
            }
            (surface, face.metrics)
        } else if tile {
            icon.color = icon.color.on(on.text.off);
            (face::on_surface(cx, &off, &on).radius(UiTokens::corner(cx.tokens.shape.radius.control)), face::tile_metrics(cx))
        } else {
            icon.color = icon.color.on(on.text.off);
            // A labelled switch that is a solid tile while on is a tile at rest too: as tight as one, its label centred.
            let metrics =
                if key.active_look == Some(super::ActiveLook::Solid) { face::tile_metrics(cx) } else { face::metrics_of(cx, &off, key.arrangement) };
            (face::on_surface(cx, &off, &on), metrics)
        };
        // A mixed value shows the off look, as Photoshop's style toggles do; the access state tells it from off.
        surface.fill = surface.fill.when(Flags::MIXED, off.fill.off.rest);
        surface.border = surface.border.map(|border| {
            let rest = border.off.rest;
            border.when(Flags::MIXED, rest)
        });
        let label_on = if lit_glyph.is_some() { off.text.off } else { on.text.off };
        text.color = text.color.on(label_on).when(Flags::MIXED, off.text.off.rest);
        icon.color = icon.color.when(Flags::MIXED, off.text.off.rest);
        // The parts stand a control's gap apart in every toggle, whose metrics keep less where it is a square or a tile.
        let face = FaceLook { extra_gap: cx.control().gap - metrics.gap, ..FaceLook::of(cx) };
        ToggleButtonStyle { surface, metrics, focus: face::focus(cx), text, icon, face }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        face::measure_spaced(cx, &self.spec(cx.resolved.label, &cx.style.text, true), cx.style.icon.side, cx.style.face.gap(&cx.style.metrics))
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS
    }

    fn keys(&self) -> KeyUse {
        let armed = self.escape_disarms && self.value.as_ref().is_some_and(|value| value.holds(&true));
        if armed { Self::KEYS.with_claims(ESCAPE) } else { Self::KEYS }
    }

    fn bind(&mut self) -> Option<BindMut<'_, bool>> {
        self.value.as_mut().map(Bind::reborrow)
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        if let Some(spoken) = &self.spoken {
            access.name(Name::Text(cx.env.resolve(spoken).as_str().to_owned()));
        }
    }

    /// A toggle that binds no value flips what its host keeps.
    fn flips_on_activation(&self, _: &Cx<'_, Self>, _: Option<craft_behavior::PartRef>) -> bool {
        true
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        cx.join_roving();
        if self.escape_disarms && cx.value().copied() == Some(true) && cx.take_claimed(ESCAPE[0]) {
            cx.set(false);
        }
        if cx.activation().is_some() && self.value.is_some() {
            let on = cx.value().copied().unwrap_or(false);
            cx.set(!on);
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let on = cx.value().copied().unwrap_or(false);
        face::paint(ui, cx, &cx.style.icon, &cx.style.face, &self.spec(cx.resolved.label, &cx.style.text, on), cx.content_rect);
    }

    fn finish(self, cx: Cx<'_, Self>) -> ToggleButtonOutput {
        let pressed = super::ButtonOutput::of(&cx, cx.activation().is_some());
        ToggleButtonOutput { edit: cx.edit_response(), clicks: pressed.clicks, mods: pressed.mods }
    }
}

/// The toggle's edit and the press count of the click that activated it this pass.
#[derive(Debug)]
#[non_exhaustive]
pub struct ToggleButtonOutput {
    /// The toggle's edit response.
    pub edit: EditResponse<bool>,
    /// Two for a double click, one for a click, key or accessibility activation, and zero otherwise. Each pass
    /// reports only its own input.
    pub clicks: u32,
    /// The modifiers held at this pass's activation; `Mods::NONE` when the toggle was not activated.
    pub mods: craft_keymap::Mods,
}

impl std::ops::Deref for ToggleButtonOutput {
    type Target = EditResponse<bool>;

    fn deref(&self) -> &Self::Target {
        &self.edit
    }
}

impl Outcome for ToggleButtonOutput {
    type Value = bool;

    fn response(&self) -> &egui::Response {
        self.edit.response()
    }

    fn unshown(response: egui::Response) -> Option<Self> {
        EditResponse::unshown(response).map(|edit| Self { edit, clicks: 0, mods: craft_keymap::Mods::NONE })
    }

    fn value_text(&self) -> Option<&str> {
        self.edit.value_text()
    }

    #[cfg(feature = "testing")]
    fn story_facts(&self) -> crate::testing::StoryOutput {
        self.edit.story_facts()
    }
}
