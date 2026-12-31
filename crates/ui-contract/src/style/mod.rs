//! The style layer: the state set and its resolver, style parts and `ComponentStyle`, tokens (`UiTokens`,
//! `StyleCx`), the token-group cache and the style cache.

mod added_icons;
mod adjust;
mod app_icons;
pub(crate) mod cache;
pub(crate) mod cx;
mod focus;
mod icon_packs;
mod key;
mod look;
mod own_icons;
mod paint;
mod replacements;
mod scroll;
mod span;
mod state;
mod surface;
mod surround;
pub(crate) mod text_measure;
mod tokens;

pub(crate) use added_icons::{AddedDrawing, IconClass};
pub use added_icons::{AddedIcon, AddedIcons};
pub use adjust::{Adjust, AnyAdjust, TokenAdjust, TokenCx, grown, held, within};
pub(crate) use adjust::{Adjustments, TokenChange};
pub use app_icons::{AppIconArt, AppIconDrawing, AppIconSet, AppIconSets};
pub(crate) use app_icons::{Art, SetEntry, small_index};
pub use cache::{Accepted, accepted_variant};
pub use craft_behavior::{ControlMetrics, Insets, Metrics};
#[doc(hidden)]
pub use craft_theme::GroupValues;
pub use craft_theme::LetterCase;
pub use craft_theme::{FlagMask, Flags, Mix, Resolve, State, StateMix, Stateful, States, TokenGroup, Tokens, TypeRole, Variant};
pub use craft_ui_macros::{ComponentStyle, TokenGroup};
pub(crate) use cx::control_metrics;
pub use cx::{GlyphRole, StyleCx, VariantParts};
pub(crate) use focus::lacks_focus;
#[doc(hidden)]
pub use focus::{FocusMark, GuardFocus};
pub use icon_packs::{IconPack, IconPacks, Icons};
pub(crate) use icon_packs::{OwnLists, PackIcon};
pub use key::{EnvKey, Ink, StyleKey, TextInk};
pub use look::{
    ComponentStyle, Corners, DataChannel, DataColor, DisabledSolidLook, FieldLook, FocusLook, HAlign, HandleHover, Hue, IconLook, InlineHover,
    ModalBackdrop, ScrollBarRest, ScrollBarSize, ScrollFades, StyleColor, SurfaceKind, SurfaceLook, TextLook, TextWeight, TrackFill, TrackLook,
    ZoomEnds,
};
pub(crate) use look::{StyleView, usable_factor};
pub use own_icons::{OwnIcons, marks};
#[doc(hidden)]
pub use paint::BarRules;
pub use paint::{
    AutoScrollMarkLook, HandleLook, HandleShape, MarkerLook, PanelRuleLook, PanelRules, RULE_GLOW_REACH, ResetMarkLook, ResizeLineLook, RuleGlow,
    RuleKind, RuleLook, RuleWidth, ScrollBarKind, ScrollBarLook, bar_rule_look, panel_rule_look, resize_line_look,
};
pub(crate) use paint::{auto_scroll_mark_look, focus_look, min_thumb, scroll_bar_thickness};
pub(crate) use replacements::Frozen;
pub use replacements::{DuplicateStyle, StyleReplacements};
pub use scroll::{ScrollFadeLook, ScrollStyle};
pub use span::Span;
pub use state::StateSet;
pub use surface::{BandFill, BevelRing, SurfaceEdge, SurfaceStyle};
pub use surround::SurroundLook;
pub use tokens::UiTokens;
pub(crate) use tokens::log_once;

#[doc(hidden)]
pub use cache::{resolve_style, shared_style};
#[doc(hidden)]
pub use paint::color as rgba_color;
#[doc(hidden)]
pub use paint::ink_color;
pub(crate) use paint::{rule_look, scrim_color, state_layer_look};
pub(crate) use surface::{band_color, ring_width, surface_style};

#[cfg(all(feature = "testing", feature = "suite"))]
#[crate::testing::trial]
fn visible_focus_paint_fades_only_for_keyboard_focus() {
    let look = Stateful::new(0.0_f32).when(Flags::FOCUSED | Flags::FOCUS_VISIBLE, 1.0);
    let keyboard = StateSet::default().focus_paint(0.5, 0.5, (true, None));
    assert!(keyboard.flags.is_empty());
    assert!(keyboard.resolve(&look) > 0.0 && keyboard.resolve(&look) < 1.0);
    assert_eq!(keyboard.ring_opacity(), keyboard.resolve(&look));
    let pointer = StateSet::default().focus_paint(0.5, 0.0, (false, None));
    assert_eq!(pointer.resolve(&look), 0.0);
    assert_eq!(pointer.ring_opacity(), 0.0);
    let held = StateSet::new(State::Rest, Flags::FOCUSED | Flags::FOCUS_VISIBLE, StateMix::REST).focus_paint(1.0, 0.3, (true, None));
    assert_eq!(held.ring_opacity(), 0.3);
    assert!(held.flags.contains(Flags::FOCUS_VISIBLE));
}
