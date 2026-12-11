//! The style layer: the state set and its resolver, style parts and `ComponentStyle`, tokens (`UiTokens`,
//! `StyleCx`), the token-group cache and the style cache.

mod app_icons;
pub(crate) mod cache;
pub(crate) mod cx;
mod icon_packs;
mod key;
mod look;
mod paint;
mod replacements;
mod span;
mod state;
mod surface;
mod surround;
pub(crate) mod text_measure;
mod tokens;
mod trace;

pub use app_icons::{AppIconArt, AppIconDrawing, AppIconSet, AppIconSets};
pub(crate) use app_icons::{Art, SetEntry, small_index};
pub(crate) use cache::resolve_trace;
pub use cache::{Accepted, accepted_variant};
pub use craft_behavior::{ControlMetrics, Insets, Metrics};
#[doc(hidden)]
pub use craft_theme::GroupValues;
pub use craft_theme::LetterCase;
pub use craft_theme::{FlagMask, Flags, Mix, Resolve, State, StateMix, Stateful, States, TokenGroup, Tokens, TypeRole, Variant};
pub use craft_ui_macros::{ComponentStyle, StyleColors, TokenGroup};
pub(crate) use cx::control_metrics;
pub use cx::{GlyphRole, StyleCx, VariantParts};
pub(crate) use icon_packs::PackIcon;
pub use icon_packs::{IconPack, IconPacks, Icons};
pub use key::{EnvKey, Ink, StyleKey, TextInk};
pub(crate) use look::StyleView;
pub use look::{
    ColorSlot, ColorWalk, ComponentStyle, Corners, DataColor, DisabledSolidLook, FieldLook, FocusLook, HandleHover, IconLook, InlineHover,
    ModalBackdrop, ScrollBarRest, ScrollFades, SlotPath, SlotState, StyleColor, StyleColors, SurfaceKind, SurfaceLook, TextLook, TrackFill,
    TrackLook, ZoomEnds,
};
pub use paint::{
    AutoScrollMarkLook, HandleLook, MarkerLook, ResetMarkLook, ResizeLineLook, RuleKind, RuleLook, RuleWidth, ScrollBarKind, ScrollBarLook,
    resize_line_look,
};
pub(crate) use paint::{auto_scroll_mark_look, min_thumb, scroll_bar_look, scroll_bar_thickness};
pub use replacements::{DuplicateStyle, StyleReplacements};
pub use span::Span;
pub use state::StateSet;
pub use surface::{BandFill, SurfaceEdge, SurfaceStyle};
pub use surround::SurroundLook;
pub use tokens::UiTokens;
pub(crate) use tokens::log_once;
pub(crate) use trace::PropSurfaces;
pub use trace::{Drawn, SlotSource, StyleTrace, TraceSlot, Traced, decode};

#[doc(hidden)]
pub use cache::resolve_style;
#[doc(hidden)]
pub use paint::color as rgba_color;
#[doc(hidden)]
pub use paint::ink_color;
pub(crate) use paint::{rule_look, scrim_color, state_layer_look};
pub(crate) use surface::{band_color, surface_style};
