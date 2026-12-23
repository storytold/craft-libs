//! Colours a spec can store ([`ColorSpec`]), and the contrast rule for label text.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A colour stored in a spec: a theme colour, optionally lighter or darker, or a fixed sRGB
/// colour. The app maps it to its own colour type with the document's theme.
///
/// JSON: `{"type": "theme", "slot": "accent2", "tint": 0.4}` (`tint` left out when 0) or
/// `{"type": "rgb", "hex": "#C00000"}`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase", tag = "type")]
pub enum ColorSpec {
    /// A colour of the document's theme, so another theme recolours it.
    Theme {
        /// Which theme colour.
        slot: ThemeColor,
        /// Lighter or darker, `-1..=1`: above 0 moves the lightness toward white by that share
        /// (0.4 is "40% lighter"), below 0 toward black (−0.25 is "25% darker"), as the theme
        /// palettes of office apps do (luminance modulation and offset, or a spreadsheet tint).
        /// Default 0.
        #[serde(default, skip_serializing_if = "is_zero")]
        tint: f64,
    },
    /// A fixed colour.
    Rgb {
        /// The colour, written `#RRGGBB`.
        hex: Rgb,
    },
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

impl ColorSpec {
    /// Theme accent `n` (1..=6; other values are taken modulo 6, so 7 is accent 1), untinted.
    pub fn accent(n: u8) -> Self {
        Self::Theme { slot: ThemeColor::accent(n), tint: 0.0 }
    }

    /// True when [`crate::layout`] accepts it: a theme colour's `tint` is finite and in
    /// `-1..=1`.
    pub fn is_valid(&self) -> bool {
        match self {
            Self::Theme { tint, .. } => (-1.0..=1.0).contains(tint),
            Self::Rgb { .. } => true,
        }
    }

    /// The sRGB colour, with `theme` giving the theme's colours. A tint is applied in HSL as
    /// described at `tint`; one out of range is clamped.
    pub fn to_rgb(&self, theme: impl Fn(ThemeColor) -> Rgb) -> Rgb {
        match self {
            Self::Theme { slot, tint } => theme(*slot).tinted(*tint),
            Self::Rgb { hex } => *hex,
        }
    }
}

/// The twelve colours of a document theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ThemeColor {
    /// Dark 1, usually the text colour.
    Dark1,
    /// Light 1, usually the background colour.
    Light1,
    /// Dark 2.
    Dark2,
    /// Light 2.
    Light2,
    /// Accent 1.
    Accent1,
    /// Accent 2.
    Accent2,
    /// Accent 3.
    Accent3,
    /// Accent 4.
    Accent4,
    /// Accent 5.
    Accent5,
    /// Accent 6.
    Accent6,
    /// Hyperlink.
    Hyperlink,
    /// Followed hyperlink.
    FollowedHyperlink,
}

impl ThemeColor {
    /// Accent `n`: 1..=6, other values taken modulo 6 (0 and 6 are accent 6).
    pub fn accent(n: u8) -> Self {
        match n % 6 {
            1 => Self::Accent1,
            2 => Self::Accent2,
            3 => Self::Accent3,
            4 => Self::Accent4,
            5 => Self::Accent5,
            _ => Self::Accent6,
        }
    }
}

/// An sRGB colour, 8 bits per channel. In JSON it is a string `#RRGGBB`; reading also accepts
/// it without the `#` and in either case.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgb {
    /// Red.
    pub r: u8,
    /// Green.
    pub g: u8,
    /// Blue.
    pub b: u8,
}

impl Rgb {
    /// Black.
    pub const BLACK: Rgb = Rgb::new(0, 0, 0);
    /// White.
    pub const WHITE: Rgb = Rgb::new(255, 255, 255);

    /// The colour `r`, `g`, `b`.
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// WCAG 2 relative luminance: 0 for black, 1 for white.
    pub fn luminance(self) -> f64 {
        let lin = |c: u8| {
            let c = f64::from(c) / 255.0;
            if c <= 0.040_45 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * lin(self.r) + 0.7152 * lin(self.g) + 0.0722 * lin(self.b)
    }

    /// WCAG 2 contrast ratio between two colours: 1 (the same) to 21 (black on white).
    pub fn contrast(self, other: Rgb) -> f64 {
        let (a, b) = (self.luminance(), other.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// This colour lighter (`tint` > 0) or darker (`tint` < 0), as [`ColorSpec::Theme`]'s
    /// `tint` describes: HSL lightness `L` becomes `L·(1 − t) + t` or `L·(1 + t)`. `tint` is
    /// clamped to `-1..=1`; NaN leaves the colour as it is.
    pub fn tinted(self, tint: f64) -> Rgb {
        if tint == 0.0 || tint.is_nan() {
            return self;
        }
        let t = tint.clamp(-1.0, 1.0);
        let (h, s, l) = to_hsl(self);
        let l = if t > 0.0 { l * (1.0 - t) + t } else { l * (1.0 + t) };
        from_hsl(h, s, l)
    }

    /// `#RRGGBB`, upper case.
    pub fn to_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }
}

/// Hue (0..6, in sixths of a turn), saturation and lightness (0..=1).
fn to_hsl(c: Rgb) -> (f64, f64, f64) {
    let [r, g, b] = [c.r, c.g, c.b].map(|v| f64::from(v) / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    let d = max - min;
    if d == 0.0 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h, s, l)
}

fn from_hsl(h: f64, s: f64, l: f64) -> Rgb {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - (h.rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match h {
        h if h < 1.0 => (c, x, 0.0),
        h if h < 2.0 => (x, c, 0.0),
        h if h < 3.0 => (0.0, c, x),
        h if h < 4.0 => (0.0, x, c),
        h if h < 5.0 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    // In 0..=255 after the clamp, so the cast cannot truncate.
    let byte = |v: f64| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    Rgb::new(byte(r), byte(g), byte(b))
}

/// Of `dark` and `light`, the text colour that reads better on `fill`: the one with the higher
/// WCAG 2 contrast ratio against it, `dark` on a tie. This is the rule for
/// [`crate::Paint::TextOn`]: an app passes the fill's colour and its own dark and light text
/// colours (usually the theme's Dark 1 and Light 1).
pub fn contrasting_text(fill: Rgb, dark: Rgb, light: Rgb) -> Rgb {
    if light.contrast(fill) > dark.contrast(fill) { light } else { dark }
}

/// Why a string is not a `#RRGGBB` colour.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BadRgb(String);

impl fmt::Display for BadRgb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} is not a colour of the form #RRGGBB", self.0)
    }
}

impl std::error::Error for BadRgb {}

impl FromStr for Rgb {
    type Err = BadRgb;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let bad = || BadRgb(s.chars().take(16).collect());
        let hex = s.strip_prefix('#').unwrap_or(s);
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(bad());
        }
        let byte = |i: usize| hex.get(i..i + 2).and_then(|p| u8::from_str_radix(p, 16).ok()).ok_or_else(bad);
        Ok(Rgb::new(byte(0)?, byte(2)?, byte(4)?))
    }
}

impl fmt::Display for Rgb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl Serialize for Rgb {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for Rgb {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::float_cmp)]
mod tests {
    use super::*;

    #[test]
    fn hex_parses_and_prints() {
        assert_eq!("#C00000".parse(), Ok(Rgb::new(0xC0, 0, 0)));
        assert_eq!("1f77b4".parse(), Ok(Rgb::new(0x1F, 0x77, 0xB4)));
        for bad in ["", "#", "#12345", "#1234567", "#GG0000", "+12345", "#12 345", "#é1234"] {
            assert!(bad.parse::<Rgb>().is_err(), "{bad:?}");
        }
        assert_eq!(Rgb::new(1, 0xAB, 255).to_hex(), "#01ABFF");
    }

    #[test]
    fn tints_move_lightness_like_office_palettes() {
        let blue = Rgb::new(0x44, 0x72, 0xC4);
        assert_eq!(blue.tinted(0.0), blue);
        assert_eq!(blue.tinted(1.0), Rgb::WHITE);
        assert_eq!(blue.tinted(-1.0), Rgb::BLACK);
        assert_eq!(blue.tinted(f64::NAN), blue);
        // Office's "Accent 1, Lighter 40%" and "Darker 25%" for this blue.
        assert_eq!(blue.tinted(0.4), Rgb::new(0x8F, 0xAA, 0xDC));
        assert_eq!(blue.tinted(-0.25), Rgb::new(0x2F, 0x55, 0x97));
        // Greys stay grey.
        let g = Rgb::new(128, 128, 128).tinted(0.5);
        assert!(g.r == g.g && g.g == g.b && g.r > 128);
    }

    #[test]
    fn contrast_follows_wcag() {
        assert_eq!(Rgb::BLACK.contrast(Rgb::WHITE), 21.0);
        assert_eq!(Rgb::WHITE.contrast(Rgb::WHITE), 1.0);
        assert_eq!(contrasting_text(Rgb::BLACK, Rgb::BLACK, Rgb::WHITE), Rgb::WHITE);
        assert_eq!(contrasting_text(Rgb::WHITE, Rgb::BLACK, Rgb::WHITE), Rgb::BLACK);
        // Mid-blue: white reads better; light yellow: black does.
        let (dark, light) = (Rgb::new(0x0E, 0x28, 0x41), Rgb::WHITE);
        assert_eq!(contrasting_text(Rgb::new(0x15, 0x60, 0x82), dark, light), light);
        assert_eq!(contrasting_text(Rgb::new(0xFF, 0xE6, 0x99), dark, light), dark);
        // A tie goes to the dark colour.
        assert_eq!(contrasting_text(Rgb::new(9, 9, 9), Rgb::WHITE, Rgb::WHITE), Rgb::WHITE);
        let grey = Rgb::new(100, 100, 100);
        assert_eq!(contrasting_text(grey, grey, grey), grey);
    }

    #[test]
    fn color_spec_json() {
        let t = ColorSpec::Theme { slot: ThemeColor::Accent2, tint: 0.4 };
        let j = serde_json::to_value(&t).unwrap();
        assert_eq!(j, serde_json::json!({"type": "theme", "slot": "accent2", "tint": 0.4}));
        assert_eq!(serde_json::to_value(ColorSpec::accent(1)).unwrap(), serde_json::json!({"type": "theme", "slot": "accent1"}));
        let r = ColorSpec::Rgb { hex: Rgb::new(0xC0, 0, 0) };
        assert_eq!(serde_json::to_value(&r).unwrap(), serde_json::json!({"type": "rgb", "hex": "#C00000"}));
        let back: ColorSpec = serde_json::from_value(serde_json::json!({"type": "rgb", "hex": "c00000"})).unwrap();
        assert_eq!(back, r);
        for bad in [
            serde_json::json!({"type": "rgb", "hex": "red"}),
            serde_json::json!({"type": "theme", "slot": "accent7"}),
            serde_json::json!({"type": "cmyk"}),
        ] {
            assert!(serde_json::from_value::<ColorSpec>(bad).is_err());
        }
        assert_eq!(ThemeColor::accent(7), ThemeColor::Accent1, "accents cycle like series slots");
        assert_eq!(ThemeColor::accent(6), ThemeColor::Accent6);
        assert_eq!(ThemeColor::accent(0), ThemeColor::Accent6);
    }

    #[test]
    fn validity_and_resolution() {
        assert!(ColorSpec::accent(3).is_valid());
        for t in [-1.0, -0.25, 0.0, 0.8, 1.0] {
            assert!(ColorSpec::Theme { slot: ThemeColor::Dark2, tint: t }.is_valid());
        }
        for t in [-1.01, 1.5, f64::NAN, f64::INFINITY] {
            assert!(!ColorSpec::Theme { slot: ThemeColor::Dark2, tint: t }.is_valid());
        }
        let theme = |c: ThemeColor| match c {
            ThemeColor::Accent1 => Rgb::new(0x44, 0x72, 0xC4),
            _ => Rgb::BLACK,
        };
        assert_eq!(ColorSpec::Theme { slot: ThemeColor::Accent1, tint: 0.4 }.to_rgb(theme), Rgb::new(0x8F, 0xAA, 0xDC));
        assert_eq!(ColorSpec::Rgb { hex: Rgb::WHITE }.to_rgb(theme), Rgb::WHITE);
    }
}
