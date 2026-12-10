use super::{Deserialize, Serialize};

/// An sRGB colour: craft-math's, which equations and text share.
pub use craft_math::Rgb;

/// A text colour: automatic (black on light backgrounds, white on dark) or a fixed colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Default)]
pub enum TextColor {
    #[default]
    Auto,
    Rgb(Rgb),
}

impl TextColor {
    /// `auto` or `automatic` (any case), or a colour [`Rgb::parse`] reads.
    pub fn parse(s: &str) -> Option<TextColor> {
        if s.eq_ignore_ascii_case("auto") || s.eq_ignore_ascii_case("automatic") { Some(TextColor::Auto) } else { Rgb::parse(s).map(TextColor::Rgb) }
    }
}

impl<'de> Deserialize<'de> for TextColor {
    /// Reads what it writes (`"Auto"`, `{"Rgb": [r, g, b]}`) and also a string [`TextColor::parse`]
    /// reads, so `styles.modify` and `format.set` take the colours `format.color` takes.
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::{Error, Unexpected};
        #[derive(Deserialize)]
        enum Written {
            Auto,
            Rgb(Rgb),
        }
        match serde_json::Value::deserialize(d)? {
            serde_json::Value::String(s) => {
                TextColor::parse(&s).ok_or_else(|| D::Error::invalid_value(Unexpected::Str(&s), &"`auto`, `RRGGBB` or `#RRGGBB`"))
            }
            v => Ok(match serde_json::from_value(v).map_err(D::Error::custom)? {
                Written::Auto => TextColor::Auto,
                Written::Rgb(c) => TextColor::Rgb(c),
            }),
        }
    }
}

/// A theme colour slot (`ST_ThemeColor`, ECMA-376 §17.18.97).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ThemeColorSlot {
    Dark1,
    Light1,
    Dark2,
    Light2,
    Text1,
    Background1,
    Text2,
    Background2,
    Accent1,
    Accent2,
    Accent3,
    Accent4,
    Accent5,
    Accent6,
    Hyperlink,
    FollowedHyperlink,
}

impl ThemeColorSlot {
    pub const ALL: [ThemeColorSlot; 16] = [
        ThemeColorSlot::Dark1,
        ThemeColorSlot::Light1,
        ThemeColorSlot::Dark2,
        ThemeColorSlot::Light2,
        ThemeColorSlot::Text1,
        ThemeColorSlot::Background1,
        ThemeColorSlot::Text2,
        ThemeColorSlot::Background2,
        ThemeColorSlot::Accent1,
        ThemeColorSlot::Accent2,
        ThemeColorSlot::Accent3,
        ThemeColorSlot::Accent4,
        ThemeColorSlot::Accent5,
        ThemeColorSlot::Accent6,
        ThemeColorSlot::Hyperlink,
        ThemeColorSlot::FollowedHyperlink,
    ];

    /// The OOXML `ST_ThemeColor` value name.
    pub fn ooxml(self) -> &'static str {
        match self {
            ThemeColorSlot::Dark1 => "dark1",
            ThemeColorSlot::Light1 => "light1",
            ThemeColorSlot::Dark2 => "dark2",
            ThemeColorSlot::Light2 => "light2",
            ThemeColorSlot::Text1 => "text1",
            ThemeColorSlot::Background1 => "background1",
            ThemeColorSlot::Text2 => "text2",
            ThemeColorSlot::Background2 => "background2",
            ThemeColorSlot::Accent1 => "accent1",
            ThemeColorSlot::Accent2 => "accent2",
            ThemeColorSlot::Accent3 => "accent3",
            ThemeColorSlot::Accent4 => "accent4",
            ThemeColorSlot::Accent5 => "accent5",
            ThemeColorSlot::Accent6 => "accent6",
            ThemeColorSlot::Hyperlink => "hyperlink",
            ThemeColorSlot::FollowedHyperlink => "followedHyperlink",
        }
    }

    /// Parse an OOXML `ST_ThemeColor` value name.
    pub fn from_ooxml(s: &str) -> Option<ThemeColorSlot> {
        ThemeColorSlot::ALL.into_iter().find(|t| t.ooxml() == s)
    }
}

/// Theme colour metadata from `w:color` (`w:themeColor`, `w:themeTint`, `w:themeShade`), kept for
/// lossless round-trip while `CharProps::color` still holds the resolved RGB.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThemeColorRef {
    pub slot: ThemeColorSlot,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tint: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shade: Option<u8>,
    /// The resolved RGB this theme reference produced on read, so a later edit to `color` omits
    /// stale theme attributes automatically.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rgb: Option<Rgb>,
}
