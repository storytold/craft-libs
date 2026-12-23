#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
//! The Craft design system's theme model: primitives (sRGB and OKLCH colour, WCAG contrast,
//! 12-step colour ramps, fixed scales), the semantic layer built on them (themes as seeds and
//! pins, derivation with a contrast pass, Size presets, type roles and [`resolve`]), the user's selection with its resolution
//! ([`resolve_selection`]), and
//! [`explain`], which reports how each colour got its value and every contrast pair measured.
//!
//! Pure data and functions: no egui, no I/O, no threads. Theme files on disk, the suite folder
//! and change watching belong to `craft-theme-store`; `craft_ui::theme` turns tokens into egui
//! ones.
//!
//! ```
//! use craft_theme::{Appearance, Contrast, Mode, Size, TextSize, format, resolve};
//!
//! let file = br##"{"schema": "craft-design-theme", "schema_version": 1, "id": "example",
//!     "seeds": {"neutral": "#8b8d98", "accent": "#3e63dd",
//!               "status": {"good": "#30a46c", "warn": "#ffc53d", "bad": "#e5484d", "info": "#0090ff"}}}"##;
//! let theme = format::parse(file).unwrap().theme;
//! let appearance = Appearance { mode: Mode::Dark, contrast: Contrast::Standard, size: Size::Compact, text_size: TextSize::Small, reduced_motion: false };
//! let resolved = resolve(&theme, appearance, None);
//! assert!(resolved.warnings.is_empty());
//! ```
#![warn(missing_docs)]

pub mod app_icons;
mod app_sizes;
mod builtins;
pub mod code;
pub mod color;
mod color_model;
pub mod contrast;
mod derive;
pub mod dump;
pub mod edit;
mod explain;
pub mod format;
pub mod graph;
pub mod icon_pack;
mod id;
mod identify;
pub mod palettes;
mod parts;
pub mod ramp;
pub mod report;
mod resolve;
pub mod scale;
pub mod selection;
mod shows;
pub mod sizes;
mod stateful;
mod theme;
mod token_group;
mod tokens;
mod values;
pub mod variant;

#[cfg(test)]
mod app_icons_tests;
#[cfg(test)]
mod app_sizes_tests;
#[cfg(test)]
mod code_tests;
#[cfg(test)]
mod color_model_tests;
#[cfg(test)]
mod edit_tests;
#[cfg(test)]
mod explain_tests;
#[cfg(test)]
mod format_names_tests;
#[cfg(test)]
mod format_tests;
#[cfg(test)]
mod graph_tests;
#[cfg(test)]
mod icon_pack_tests;
#[cfg(test)]
mod palettes_tests;
#[cfg(test)]
mod semantic_tests;
#[cfg(test)]
mod sizes_tests;
#[cfg(test)]
mod stateful_tests;
#[cfg(test)]
mod tests;

pub use app_sizes::{AppSizes, SizeMap, SizeValue};
pub use builtins::builtins;
pub use color::{Hsb, Lab, Oklab, Oklch, Rgba, Srgba};
pub use color_model::{
    Channel, ChannelPrecision, ColorModel, DefaultOn, FloatRgbModel, HsbModel, LabModel, MAX_CHANNELS, ModelValues, OklchModel, RgbModel,
    builtin_models, kept_or_converted,
};
pub use contrast::{contrast_ratio, ensure_contrast, extreme_ink, non_text_contrast_min, relative_luminance, text_contrast_min};
pub use derive::{Anchoring, ContrastCheck, PassMove, Ramps, over};
pub use explain::{ColorOrigin, Explained, PairReport, SizeLayer, SizeOrigin, explain, explain_sized};
pub use id::{
    APP_DEFAULT, AppIconSetId, AppId, IconPackId, IdError, RESERVED_PREFIX, SUITE_APPS, SUITE_DEFAULT, ThemeId, suite_app_name, suite_apps,
};
pub use identify::{Identify, identifiable_outline, visible_hover};
pub use parts::{
    BadgeColors, BadgeStyle, BadgeTone, BorderColors, ButtonColors, ButtonVariant, BySize, CheckOffColors, CheckOnColors, CheckSwitchColors,
    ControlSize, Dimmed, FieldPart, ItemColors, LabelColor, MenuTint, State, States, ThumbColors,
};
pub use ramp::{Mode, Ramp, RampKind};
pub use resolve::{Resolved, resolve, resolve_sized};
pub use scale::{Duration, Easing, Elevation, Opacity, Radius, Space, Stroke};
pub use selection::{
    AppDefaults, ComponentSet, ContrastChoice, Fallback, ModeChoice, MotionChoice, Selection, Shown, SuiteChoice, SystemAppearance, ThemePair,
    resolve_selection, theme_for,
};
pub use shows::where_it_shows;
pub use stateful::{FlagMask, Flags, Mix, Resolve, StateMix, Stateful};
pub use theme::{
    AccentSeeds, AppOverrides, Appearance, BasedOn, Contrast, ContrastIntent, EdgeSeed, InterfaceFont, ModePins, ModeSeeds, PinLayer, Pins,
    RadiusOffset, RadiusSeed, SeedOverrides, Seeds, ShapeSeed, Size, TextSize, TextSizeSteps, ThemeDef, Variants,
};
pub use token_group::{GroupValues, TokenGroup};
pub use tokens::{
    AccentColors, BarSizes, BevelColors, CaptionColors, CardSizes, ColorToken, ColorTokens, ControlSizes, DataColors, DialogSizes, DockColumnSizes,
    DropSizes, Edge, ElevationTokens, FaderSizes, FloatSizes, FontSlot, Gaps, HandleSizes, HitSizes, IconSizes, Insets, KnobShape, LengthSizes,
    LetterCase, LineColors, Motion, MotionTokens, OverlayColors, Pads, PageGaps, PageSizes, PaletteSizes, PaneSizes, PlotHeight, PlotSizes,
    RadiusSet, RailSizes, RampSizes, RowSizes, ShapeTokens, SizeTokens, SpaceTokens, StateColors, Status, StatusColors, StatusKind, StrokeTokens,
    SurfaceColors, TagSizes, TextColors, ThumbFits, ThumbSamples, ThumbSizes, Tokens, TypeRole, TypeStyle, TypeTokens, WellShape, WindowSizes,
};
pub use values::{ColorSource, ControlDerivation};
pub use variant::{CustomVariant, Emphasis, RadiusStep, Variant, VariantLook};

#[cfg(test)]
extern crate self as craft_theme;

#[cfg(test)]
#[path = "../tests/main.rs"]
mod integration;
