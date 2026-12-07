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
/// The keys of `seeds.status`, in the order a file lists them.
pub(super) const STATUS_KEYS: [&str; 4] = ["good", "warn", "bad", "info"];

/// The keys of `shape.radius` but `pill`, in the order `RadiusSet` lists them.
pub(super) const RADIUS_KEYS: [&str; 5] = ["control", "surface", "window", "panel", "button"];
/// `shape.radius.pill`: optional, fully round when absent.
pub(super) const PILL: &str = "pill";
/// The keys of `shape.radius_offset`; each is optional.
pub(super) const RADIUS_OFFSET_KEYS: [&str; 4] = ["control", "surface", "window", "panel"];

/// The length that follows a shape: `"full"` in place of a number.
pub(super) const FULL: &str = "full";
/// The `edge` value without a bevel.
pub(super) const FLAT: &str = "flat";
/// The `edge` object's key and its width key: `{"bevel": {"width": n}}`.
pub(super) const BEVEL: &str = "bevel";
pub(super) const WIDTH: &str = "width";

/// `variants`: which modes a theme has.
pub const VARIANTS: [(&str, Variants); 3] = [("both", Variants::Both), ("light", Variants::LightOnly), ("dark", Variants::DarkOnly)];
/// `contrast_intent`: standard, or a theme meant to be low contrast.
pub const CONTRAST_INTENT: [(&str, ContrastIntent); 2] = [("standard", ContrastIntent::Standard), ("low", ContrastIntent::Low)];
/// `shape.knob`.
pub const KNOB: [(&str, KnobShape); 2] = [("round", KnobShape::Round), ("tab", KnobShape::Tab)];
/// `shape.wells`.
pub const WELLS: [(&str, WellShape); 2] = [("square", WellShape::Square), ("round", WellShape::Round)];
/// `apps.<id>.controls`: absent is `Preserve`.
pub const CONTROLS: [(&str, ControlDerivation); 1] = [("distinct", ControlDerivation::Distinct)];
/// The keys of `shape`, in the order a file lists them.
pub const SHAPE_FIELDS: [(&str, ShapeField); 6] = [
    ("radius", ShapeField::Radius),
    ("radius_offset", ShapeField::RadiusOffset),
    ("button_radius", ShapeField::ButtonRadius),
    ("edge", ShapeField::Edge),
    ("knob", ShapeField::Knob),
    ("wells", ShapeField::Wells),
];

/// The value a spelling names.
pub fn lookup<T: Copy>(table: &[(&str, T)], spelling: &str) -> Option<T> {
    table.iter().find(|(name, _)| *name == spelling).map(|&(_, v)| v)
}

/// The spelling of a value; every value of a table's type is in it, except the default `CONTROLS` leaves out.
pub fn spelling<T: Copy + PartialEq>(table: &[(&'static str, T)], value: T) -> Option<&'static str> {
    table.iter().find(|&&(_, v)| v == value).map(|&(name, _)| name)
}
