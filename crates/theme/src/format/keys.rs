//! The spellings a theme file uses, one list per concept. The parser, the writer and the JSON Schema all read these; the
//! enum tables are public so tools that take a theme value as text (the automation commands) spell it as the file does.

use crate::edit::ShapeField;
use crate::theme::{ContrastIntent, Variants};
use crate::tokens::{KnobShape, WellShape};
use crate::values::ControlDerivation;

/// Top-level keys in the order a file lists them; other keys follow, sorted.
pub(super) const TOP_ORDER: [&str; 19] = [
    "schema",
    "schema_version",
    "id",
    "name",
    "version",
    "based_on",
    "author",
    "description",
    "variants",
    "contrast_intent",
    "icon_pack",
    "app_icons",
    "seeds",
    "shape",
    "light",
    "dark",
    "high_contrast",
    "apps",
    "embedded",
];

pub(super) const NEUTRAL: &str = "neutral";
pub(super) const ACCENT: &str = "accent";
pub(super) const STATUS: &str = "status";
/// The keys of `seeds` and of a mode's `seeds` overrides.
pub(super) const SEED_KEYS: [&str; 3] = [NEUTRAL, ACCENT, STATUS];
/// The keys of `based_on`.
pub(super) const BASED_ON_KEYS: [&str; 2] = ["id", "version"];
/// The keys of a `high_contrast` object: one colour map per mode.
pub(super) const MODE_KEYS: [&str; 2] = ["light", "dark"];
/// The keys of an entry in `apps`. `sizes` is refused: sizes belong to the app (`AppSizes`).
pub(super) const APP_KEYS: [&str; 5] = ["light", "dark", "high_contrast", "shape", "controls"];
/// The keys of `seeds.status`, in the order a file lists them.
pub(super) const STATUS_KEYS: [&str; 4] = ["good", "warn", "bad", "info"];

/// The keys of `shape.radius`, in the order `RadiusSeed` lists them; each is optional.
pub(super) const RADIUS_KEYS: [&str; 6] = ["control", "surface", "window", "panel", "button", "pill"];
/// The keys of `shape.radius_offset`; each is optional.
pub(super) const RADIUS_OFFSET_KEYS: [&str; 4] = ["control", "surface", "window", "panel"];

/// The length that follows a shape: `"full"` in place of a number.
pub(super) const FULL: &str = "full";
/// The `edge` value without a bevel.
pub(super) const FLAT: &str = "flat";
/// The `edge` object's key and its width key: `{"bevel": {"width": n}}`.
pub(super) const BEVEL: &str = "bevel";
pub(super) const WIDTH: &str = "width";

/// A value a theme file spells as one word; every value has a spelling.
pub trait Spelled: Copy {
    /// How a theme file spells `self`.
    fn spelling(self) -> &'static str;
}

/// A public table of a type's spellings and the type's [`Spelled`] impl, from one list: the impl's `match` is
/// exhaustive, so a value without a spelling does not compile.
macro_rules! spelled {
    ($(#[$doc:meta])* $table:ident: $ty:ty { $($name:literal => $value:path),+ $(,)? }) => {
        $(#[$doc])*
        pub const $table: [(&str, $ty); [$($name),+].len()] = [$(($name, $value)),+];

        impl Spelled for $ty {
            fn spelling(self) -> &'static str {
                match self {
                    $($value => $name),+
                }
            }
        }
    };
}

spelled! {
    /// `variants`: which modes a theme has.
    VARIANTS: Variants { "both" => Variants::Both, "light" => Variants::LightOnly, "dark" => Variants::DarkOnly }
}
spelled! {
    /// `contrast_intent`: standard, or a theme meant to be low contrast.
    CONTRAST_INTENT: ContrastIntent { "standard" => ContrastIntent::Standard, "low" => ContrastIntent::Low }
}
spelled! {
    /// `shape.knob`.
    KNOB: KnobShape { "round" => KnobShape::Round, "tab" => KnobShape::Tab }
}
spelled! {
    /// `shape.wells`.
    WELLS: WellShape { "square" => WellShape::Square, "round" => WellShape::Round }
}
spelled! {
    /// The keys of `shape`, in the order a file lists them.
    SHAPE_FIELDS: ShapeField {
        "radius" => ShapeField::Radius,
        "radius_offset" => ShapeField::RadiusOffset,
        "edge" => ShapeField::Edge,
        "knob" => ShapeField::Knob,
        "wells" => ShapeField::Wells,
        "field_line" => ShapeField::FieldLine,
    }
}

/// `apps.<id>.controls` when distinct.
pub(super) const DISTINCT: &str = "distinct";
/// `apps.<id>.controls`: absent is `Preserve`.
pub const CONTROLS: [(&str, ControlDerivation); 1] = [(DISTINCT, ControlDerivation::Distinct)];

/// The value a spelling names.
pub fn lookup<T: Copy>(table: &[(&str, T)], spelling: &str) -> Option<T> {
    table.iter().find(|(name, _)| *name == spelling).map(|&(_, v)| v)
}
