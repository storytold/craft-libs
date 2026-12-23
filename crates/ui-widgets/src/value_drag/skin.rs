//! `ControlSkin`: how angle dials and faders paint their face, track and handle, behind unchanged behaviour.
//!
//! A skin changes painting only. Hit testing, dragging, keys, the wheel, reset, the focus ring, the accessible role,
//! name and value, and automation keys stay with the control, so they are the same under every skin. An app sets a
//! skin for a scope (`with_env`) or at its root (`RootEnv::values`); the default, [`ControlSkin::Standard`], is the
//! controls' built-in look. Under high contrast every control draws its built-in look, because a skin cannot promise
//! the contrast the theme's high-contrast tokens give.

use crate::contract::{MemoProps, PaintUi};
use crate::primitives::ContentPainterCx;
use crate::runtime::env::EnvValue;
use crate::style::{UiTokens, rgba_color};
use craft_behavior::{Axis, GesturePhase};
use craft_theme::{ColorTokens, Contrast, Rgba};
use egui::{Color32, CornerRadius, Pos2, Rect, Vec2};
use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

pub(crate) mod console;

pub use console::{ConsolePalette, ConsoleSkin};

use super::SliderThumb;

/// How the angle dials and faders of a scope paint. The default is the built-in look.
#[derive(Clone, Default, EnvValue, MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum ControlSkin {
    /// The controls' own look: `DialLook`, `DialSize` and the slider's thumb shape decide it.
    #[default]
    Standard,
    /// A look the app paints in code; made by [`ControlSkin::painted`].
    #[non_exhaustive]
    Painted {
        /// The painter's [`key`](SkinPainter::key), taken when the skin is made.
        key: u64,
        /// What paints the controls.
        #[memo_props(covered_by = "key", reason = "the painter's key names everything it paints, and it cannot change")]
        painter: Arc<dyn SkinPainter>,
    },
}

impl ControlSkin {
    /// A skin painted by `painter`.
    pub fn painted(painter: impl SkinPainter) -> Self {
        ControlSkin::Painted { key: painter.key(), painter: Arc::new(painter) }
    }

    /// The console skin with its colours from the theme: see [`ConsoleSkin`].
    pub fn console() -> Self {
        ControlSkin::painted(ConsoleSkin::new())
    }

    /// The painter that draws controls under `contrast`: none for the built-in look, and none under high contrast,
    /// which always draws the built-in look.
    pub(crate) fn painter(&self, contrast: Contrast) -> Option<&dyn SkinPainter> {
        match self {
            ControlSkin::Painted { painter, .. } if contrast != Contrast::High => Some(painter.as_ref()),
            _ => None,
        }
    }

    /// The painter for a control painting in `ui`: the scope's skin, unless it is the built-in look or the scope is
    /// high contrast.
    pub(crate) fn in_paint(ui: &PaintUi<'_>) -> Option<Arc<dyn SkinPainter>> {
        let contrast = ui.with_style(craft_theme::Variant::SECONDARY, |cx| cx.contrast());
        match ui.env.get::<ControlSkin>() {
            ControlSkin::Painted { painter, .. } if contrast != Contrast::High => Some(painter),
            _ => None,
        }
    }

    fn key(&self) -> Option<u64> {
        match self {
            ControlSkin::Standard => None,
            ControlSkin::Painted { key, .. } => Some(*key),
        }
    }
}

impl fmt::Debug for ControlSkin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ControlSkin::Standard => f.write_str("Standard"),
            ControlSkin::Painted { painter, .. } => f.debug_tuple("Painted").field(&painter.name()).finish(),
        }
    }
}

/// Two skins are equal when their painters' keys are: equal keys paint alike.
impl PartialEq for ControlSkin {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}

impl Eq for ControlSkin {}

impl Hash for ControlSkin {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.key().hash(state);
    }
}

/// What paints a skinned control. Each method has a default that leaves the built-in look, so a painter takes over
/// only the controls it says it paints: [`dial`](Self::dial) for angle dials (and pan knobs), [`slider`](Self::slider)
/// for the sliders it names (a fader's cap slider).
pub trait SkinPainter: Send + Sync + 'static {
    /// A short name for debugging.
    fn name(&self) -> &str;

    /// What this painter paints from: two painters with equal keys must paint the same, because styles cached for one
    /// serve the other. Fold in every setting the painter reads (its name, its palette).
    fn key(&self) -> u64;

    /// Whether this painter paints angle dials. When it does, the dial draws no face of its own (no round surface and
    /// no edge), and [`paint_dial`](Self::paint_dial) paints everything under the focus ring
    /// but the dots of a dial's scale.
    fn dial(&self) -> bool {
        false
    }

    /// Paints a dial this painter took over.
    fn paint_dial(&self, _cx: &SkinCx<'_>, _dial: &DialFace) {}

    /// The size of the thumb this painter draws on a slider with `thumb` running along `axis`, or `None` when it
    /// leaves that slider to the built-in look. `standard` is the thumb's built-in size. The slider sizes its thumb's
    /// hit area and its travel by the size returned, so the thumb painted is the thumb pressed. On a short track a
    /// thumb longer than `standard` is shortened along the track, to half the track but never below `standard`, so it
    /// keeps room to move; paint the rect [`SliderHandle::rect`] gives, not the size returned here.
    fn slider(&self, _thumb: SliderThumb, _axis: Axis, _standard: Vec2, _tokens: &UiTokens) -> Option<Vec2> {
        None
    }

    /// Paints the track of a slider this painter took over, before its marks.
    fn paint_slider_track(&self, _cx: &SkinCx<'_>, _track: &SliderTrack) {}

    /// Paints the thumb of a slider this painter took over, over its marks.
    fn paint_slider_thumb(&self, _cx: &SkinCx<'_>, _thumb: &SliderHandle) {}
}

/// The state a skinned control paints in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct SkinState {
    /// The control takes input: it is enabled and not read-only, as the edit guard decides. A read-only control
    /// paints as one that takes no input, and clearing read-only brings its editable look back.
    pub enabled: bool,
    /// The pointer is over the part a press would move.
    pub hovered: bool,
    /// A drag is running: from the pass it begins in through each pass it moves in. It is false on the pass that
    /// commits or cancels the drag, so the first paint after a release or a cancel is already the resting look, and
    /// false while the wheel steps the value, which is no drag.
    pub held: bool,
}

impl SkinState {
    /// Whether a drag in `phase` is still running: begun or moving, not committed or cancelled in this pass, and not
    /// a wheel run (`wheel`).
    pub(crate) fn running(phase: Option<GesturePhase>, wheel: bool) -> bool {
        !wheel && matches!(phase, Some(GesturePhase::Begin | GesturePhase::Update))
    }
}

/// An angle dial to paint: its square and the needle's direction.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct DialFace {
    /// The face's rect: the dial's, less the ring of its scale, whose dots the dial paints itself.
    pub rect: Rect,
    /// The centre of the dial.
    pub center: Pos2,
    /// Half the face's shorter side.
    pub radius: f32,
    /// The needle's screen direction (y down), a unit vector; `None` while the value is mixed.
    pub direction: Option<Vec2>,
    /// The value's share of the range, 0 at the start and 1 at the end, with or without a sweep; `None` while mixed.
    /// On a reversed sweep it counts from the other end, so it is always the needle's place on the sweep.
    pub share: Option<f32>,
    /// The place on the sweep, counted as [`share`](Self::share) is, that the dial's lit arc starts from: its `fill`
    /// setting. `None` when the dial sets no fill.
    pub fill_start: Option<f32>,
    /// The sweep in degrees either side of 12 o'clock, when the dial has one.
    pub sweep: Option<f32>,
    /// The control's state.
    pub state: SkinState,
}

/// A slider's track to paint.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct SliderTrack {
    /// The axis the track runs along.
    pub axis: Axis,
    /// The span the thumb's centre travels, its thickness the thumb's.
    pub travel: Rect,
    /// The thumb's centre on the track; `None` while the value is mixed.
    pub at: Option<Pos2>,
    /// Where the fill starts. For [`SliderFill::Start`](super::SliderFill::Start), the end of the travel the value grows
    /// from: the left end of a horizontal track, the right end in right-to-left flow, and the bottom end of a vertical
    /// track in either flow. For [`SliderFill::From`](super::SliderFill::From), the point of its value on the travel.
    pub start: Pos2,
    /// Whether the slider fills its track from [`start`](Self::start) to the thumb: its `fill` setting is not
    /// [`SliderFill::None`](super::SliderFill::None).
    pub fill: bool,
    /// The control's state.
    pub state: SkinState,
}

/// A slider's thumb to paint.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct SliderHandle {
    /// The axis the track runs along.
    pub axis: Axis,
    /// The thumb's rect, centred on the value: the size [`SkinPainter::slider`] returned, except that on a short track
    /// a thumb longer than the built-in one is shortened along the track (to half the track, never below the built-in
    /// length). It is the thumb's hit area too, so paint this rect.
    pub rect: Rect,
    /// The control's state.
    pub state: SkinState,
}

/// What a skin paints with: the control's clipped painter and the scope's theme colours.
pub struct SkinCx<'a> {
    painter: ContentPainterCx<'a>,
    tokens: &'a UiTokens,
}

impl<'a> SkinCx<'a> {
    pub(crate) fn new(painter: ContentPainterCx<'a>, tokens: &'a UiTokens) -> Self {
        SkinCx { painter, tokens }
    }

    /// The theme's thinnest line width, for hairlines a skin draws.
    pub fn hairline(&self) -> f32 {
        self.tokens.stroke.thin
    }

    /// The painter, clipped to the control's rect.
    pub fn painter(&self) -> &egui::Painter {
        &self.painter.painter
    }

    /// A colour of the scope's theme.
    pub fn color(&self, pick: impl FnOnce(&ColorTokens) -> Rgba) -> Color32 {
        rgba_color(pick(&self.tokens.color))
    }

    /// `read` run over the scope's theme colours: a painter that builds its palette from them.
    pub fn with_colors<T>(&self, read: impl FnOnce(&ColorTokens) -> T) -> T {
        read(&self.tokens.color)
    }

    /// Fills `rect`, with corners of `radius`, shading from `top` at its top edge to `bottom` at its bottom edge. A
    /// radius of half the rect's side makes a shaded disc.
    pub fn vertical_gradient(&self, rect: Rect, radius: f32, top: Color32, bottom: Color32) {
        let radius = CornerRadius::same(radius.clamp(0.0, f32::from(u8::MAX)).round() as u8);
        let stops = [(0.0, crate::style::DataColor::new(top)), (1.0, crate::style::DataColor::new(bottom))];
        self.painter.ramp(rect, radius, &stops, Axis::Y);
    }
}
