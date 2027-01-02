use std::sync::Arc;

use super::color::{Rgb, TextColor};
use super::para_props::{Border, BorderStyle};
use super::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum Underline {
    #[default]
    None,
    Single,
    Words,
    Double,
    Thick,
    Dotted,
    Dash,
    /// A heavy dash (`w:u w:val="dashedHeavy"`, ODF `dash` at a bold width).
    DashHeavy,
    DotDash,
    DotDotDash,
    Wave,
    DoubleWave,
}

impl Underline {
    pub const ALL: [Underline; 12] = [
        Underline::None,
        Underline::Single,
        Underline::Words,
        Underline::Double,
        Underline::Thick,
        Underline::Dotted,
        Underline::Dash,
        Underline::DashHeavy,
        Underline::DotDash,
        Underline::DotDotDash,
        Underline::Wave,
        Underline::DoubleWave,
    ];
    /// The OOXML `w:u/@w:val` name.
    pub fn ooxml(self) -> &'static str {
        match self {
            Underline::None => "none",
            Underline::Single => "single",
            Underline::Words => "words",
            Underline::Double => "double",
            Underline::Thick => "thick",
            Underline::Dotted => "dotted",
            Underline::Dash => "dash",
            Underline::DashHeavy => "dashedHeavy",
            Underline::DotDash => "dotDash",
            Underline::DotDotDash => "dotDotDash",
            Underline::Wave => "wave",
            Underline::DoubleWave => "wavyDouble",
        }
    }
    pub fn from_ooxml(s: &str) -> Underline {
        Underline::ALL.iter().copied().find(|u| u.ooxml() == s).unwrap_or(match s {
            // Some Word producers serialize the generic on/off values here, although the
            // underline simple type normally uses `none`. Honor an explicit disable rather
            // than treating an unrecognized value as the default single underline.
            "off" | "false" | "0" => Underline::None,
            "thickDash" | "dashLong" | "dashLongHeavy" => Underline::Dash,
            "dottedHeavy" => Underline::Dotted,
            "wavyHeavy" => Underline::Wave,
            "dashDotHeavy" => Underline::DotDash,
            "dashDotDotHeavy" => Underline::DotDotDash,
            _ => Underline::Single,
        })
    }
}

/// The OpenType ligatures a run asks for ([MS-DOCX] `w14:ligatures`): standard (`liga`),
/// contextual (`clig`), historical (`hlig`) and discretional (`dlig`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Ligatures {
    pub standard: bool,
    pub contextual: bool,
    pub historical: bool,
    pub discretional: bool,
}

impl Ligatures {
    /// Every combination of the four flags.
    pub fn all() -> impl Iterator<Item = Ligatures> {
        (0u8..16).map(|b| Ligatures { standard: b & 1 != 0, contextual: b & 2 != 0, historical: b & 4 != 0, discretional: b & 8 != 0 })
    }
    /// The `w14:ligatures/@w14:val` name: `none`, `all`, or the set flags joined in camelCase
    /// (`standardContextual`).
    pub fn ooxml(self) -> String {
        let on: Vec<&str> =
            [(self.standard, "standard"), (self.contextual, "contextual"), (self.historical, "historical"), (self.discretional, "discretional")]
                .into_iter()
                .filter_map(|(on, n)| on.then_some(n))
                .collect();
        match on.len() {
            0 => "none".into(),
            4 => "all".into(),
            _ => on
                .iter()
                .enumerate()
                .flat_map(|(i, n)| n.chars().enumerate().map(move |(j, c)| if i > 0 && j == 0 { c.to_ascii_uppercase() } else { c }))
                .collect(),
        }
    }
    /// `None` for a name [MS-DOCX] doesn't define.
    pub fn from_ooxml(s: &str) -> Option<Ligatures> {
        Ligatures::all().find(|l| l.ooxml() == s)
    }
}

/// A theme font slot (ST_Theme, ISO/IEC 29500-1 §17.18.96): which of the theme's major
/// (headings) or minor (body) fonts, for which script. One byte, where a string took 24 in every
/// `CharProps`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ThemeFont {
    MajorEastAsia,
    MajorBidi,
    MajorAscii,
    MajorHAnsi,
    MinorEastAsia,
    MinorBidi,
    MinorAscii,
    MinorHAnsi,
}

impl ThemeFont {
    const ALL: [ThemeFont; 8] = [
        ThemeFont::MajorEastAsia,
        ThemeFont::MajorBidi,
        ThemeFont::MajorAscii,
        ThemeFont::MajorHAnsi,
        ThemeFont::MinorEastAsia,
        ThemeFont::MinorBidi,
        ThemeFont::MinorAscii,
        ThemeFont::MinorHAnsi,
    ];

    /// The slot's OOXML name (`minorHAnsi`…).
    pub fn as_str(self) -> &'static str {
        match self {
            ThemeFont::MajorEastAsia => "majorEastAsia",
            ThemeFont::MajorBidi => "majorBidi",
            ThemeFont::MajorAscii => "majorAscii",
            ThemeFont::MajorHAnsi => "majorHAnsi",
            ThemeFont::MinorEastAsia => "minorEastAsia",
            ThemeFont::MinorBidi => "minorBidi",
            ThemeFont::MinorAscii => "minorAscii",
            ThemeFont::MinorHAnsi => "minorHAnsi",
        }
    }

    /// The slot named `s` (`None` for any other value).
    pub fn parse(s: &str) -> Option<ThemeFont> {
        ThemeFont::ALL.into_iter().find(|t| t.as_str() == s)
    }

    /// Whether the slot picks one of the theme's major (heading) fonts.
    pub fn is_major(self) -> bool {
        matches!(self, ThemeFont::MajorEastAsia | ThemeFont::MajorBidi | ThemeFont::MajorAscii | ThemeFont::MajorHAnsi)
    }

    /// Whether the slot is one of Latin text's (`w:asciiTheme`, `w:hAnsiTheme`).
    pub fn is_latin(self) -> bool {
        matches!(self, ThemeFont::MajorAscii | ThemeFont::MajorHAnsi | ThemeFont::MinorAscii | ThemeFont::MinorHAnsi)
    }
}

/// A hyperlink's `w:history` when a .docx file didn't have it on. Only the .docx reader sets one.
/// A link with none, whether made in the app, read from another format or read with history on,
/// is written with history on, so it reads back the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LinkHistory {
    /// `w:history` was off.
    Off,
    /// The hyperlink had no `w:history`, so none is written back.
    Omitted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum VertAlign {
    #[default]
    Baseline,
    Superscript,
    Subscript,
}

/// Word's 16 highlighter colours (plus none).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum Highlight {
    #[default]
    None,
    Yellow,
    BrightGreen,
    Turquoise,
    Pink,
    Blue,
    Red,
    DarkBlue,
    Teal,
    Green,
    Violet,
    DarkRed,
    DarkYellow,
    Gray50,
    Gray25,
    Black,
    White,
}

impl Highlight {
    pub const ALL: [Highlight; 17] = [
        Highlight::None,
        Highlight::Yellow,
        Highlight::BrightGreen,
        Highlight::Turquoise,
        Highlight::Pink,
        Highlight::Blue,
        Highlight::Red,
        Highlight::DarkBlue,
        Highlight::Teal,
        Highlight::Green,
        Highlight::Violet,
        Highlight::DarkRed,
        Highlight::DarkYellow,
        Highlight::Gray50,
        Highlight::Gray25,
        Highlight::Black,
        Highlight::White,
    ];
    pub fn rgb(self) -> Option<Rgb> {
        Some(match self {
            Highlight::None => return None,
            Highlight::Yellow => Rgb(255, 255, 0),
            Highlight::BrightGreen => Rgb(0, 255, 0),
            Highlight::Turquoise => Rgb(0, 255, 255),
            Highlight::Pink => Rgb(255, 0, 255),
            Highlight::Blue => Rgb(0, 0, 255),
            Highlight::Red => Rgb(255, 0, 0),
            Highlight::DarkBlue => Rgb(0, 0, 128),
            Highlight::Teal => Rgb(0, 128, 128),
            Highlight::Green => Rgb(0, 128, 0),
            Highlight::Violet => Rgb(128, 0, 128),
            Highlight::DarkRed => Rgb(128, 0, 0),
            Highlight::DarkYellow => Rgb(128, 128, 0),
            Highlight::Gray50 => Rgb(128, 128, 128),
            Highlight::Gray25 => Rgb(192, 192, 192),
            Highlight::Black => Rgb(0, 0, 0),
            Highlight::White => Rgb(255, 255, 255),
        })
    }
    /// OOXML `w:highlight/@w:val`.
    pub fn ooxml(self) -> &'static str {
        match self {
            Highlight::None => "none",
            Highlight::Yellow => "yellow",
            Highlight::BrightGreen => "green",
            Highlight::Turquoise => "cyan",
            Highlight::Pink => "magenta",
            Highlight::Blue => "blue",
            Highlight::Red => "red",
            Highlight::DarkBlue => "darkBlue",
            Highlight::Teal => "darkCyan",
            Highlight::Green => "darkGreen",
            Highlight::Violet => "darkMagenta",
            Highlight::DarkRed => "darkRed",
            Highlight::DarkYellow => "darkYellow",
            Highlight::Gray50 => "darkGray",
            Highlight::Gray25 => "lightGray",
            Highlight::Black => "black",
            Highlight::White => "white",
        }
    }
    pub fn from_ooxml(s: &str) -> Highlight {
        Highlight::ALL.iter().copied().find(|h| h.ooxml() == s).unwrap_or(Highlight::None)
    }
    pub fn name(self) -> &'static str {
        match self {
            Highlight::None => "No Color",
            Highlight::Yellow => "Yellow",
            Highlight::BrightGreen => "Bright Green",
            Highlight::Turquoise => "Turquoise",
            Highlight::Pink => "Pink",
            Highlight::Blue => "Blue",
            Highlight::Red => "Red",
            Highlight::DarkBlue => "Dark Blue",
            Highlight::Teal => "Teal",
            Highlight::Green => "Green",
            Highlight::Violet => "Violet",
            Highlight::DarkRed => "Dark Red",
            Highlight::DarkYellow => "Dark Yellow",
            Highlight::Gray50 => "Gray-50%",
            Highlight::Gray25 => "Gray-25%",
            Highlight::Black => "Black",
            Highlight::White => "White",
        }
    }
}

/// The floating objects a text-wrapping line break clears (`w:br/@w:clear`, ECMA-376
/// §17.18.3 ST_BrClear): the line after the break starts below those on this side.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BreakClear {
    None,
    Left,
    Right,
    All,
}

impl BreakClear {
    /// The `w:clear` value, or `None` for an unknown one.
    pub fn from_ooxml(value: &str) -> Option<Self> {
        match value.trim() {
            "none" => Some(Self::None),
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            "all" => Some(Self::All),
            _ => None,
        }
    }

    pub fn ooxml(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Left => "left",
            Self::Right => "right",
            Self::All => "all",
        }
    }
}

/// The text size, in points, of a run whose size no style or default sets.
pub const DEFAULT_FONT_SIZE: f32 = 11.0;

/// Character formatting (direct or in a style). `None` = inherit.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CharProps {
    /// The floats a text-wrapping line break in this run clears ([`BreakClear`]); read on line
    /// breaks only, and not formatting: Clear Formatting keeps it, styles never set it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub break_clear: Option<BreakClear>,
    /// Character style id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    /// The theme font slots `font` came from (`w:rFonts/@w:asciiTheme`, `@w:hAnsiTheme`:
    /// `minorHAnsi`, `majorAscii`…), kept so saving writes them back and the text keeps following
    /// the theme's fonts in Word. Layout reads `font` only. Saving writes a slot only while it
    /// still names `font` in the document's theme, so a font chosen later is never hidden by it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_ascii_theme: Option<ThemeFont>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_hansi_theme: Option<ThemeFont>,
    /// The symbol's own font (OOXML `w:sym/@w:font`, ECMA-376 §17.3.3.30), set on a symbol
    /// character from a `w:sym` or Insert › Symbol: it is shown in this font whatever `font` is,
    /// so changing the text's font keeps the symbol. `None` = the run's font.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sym_font: Option<String>,
    /// Points.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bold: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub underline: Option<Underline>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub underline_color: Option<Rgb>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strike: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub double_strike: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<TextColor>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub highlight: Option<Highlight>,
    /// Character shading (background fill).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shading: Option<Rgb>,
    /// `Some(true)`: no shading, over any the styles give (`w:shd` with an automatic fill, as
    /// Word writes to take a style's shading off a run). Overlaid, it clears the shading below.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shading_auto: Option<bool>,
    /// Character border (`w:bdr`); `style: None` = explicitly no border.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border: Option<Border>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vert_align: Option<VertAlign>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caps: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub small_caps: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
    /// Hidden in Web Layout (`w:webHidden`); distinct from `w:vanish` (`hidden`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub web_hidden: Option<bool>,
    /// Snap characters to the document grid (`w:snapToGrid`). Unset inherits; Word's default is on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snap_to_grid: Option<bool>,
    /// Character spacing (expanded/condensed), points.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spacing: Option<f32>,
    /// Horizontal scale, percent (100 = normal).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scale: Option<f32>,
    /// Raised (+) / lowered (−) position, points.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<f32>,
    /// Kerning for fonts at or above this size (points); 0 = off.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kern: Option<f32>,
    /// A mark over (or under) each character (`w:em`, Font › Emphasis mark), as East Asian text
    /// stresses words; `Some(EmphasisMark::None)` turns off one a style sets.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub emphasis: Option<EmphasisMark>,
    /// OpenType ligatures (`w14:ligatures`). `None` leaves the app's default: standard and
    /// contextual ligatures.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ligatures: Option<Ligatures>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outline: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shadow: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub emboss: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engrave: Option<bool>,
    /// WordArt text effects: fill, outline, shadow, glow, reflection ([MS-DOCX] `w14:` run
    /// properties). Overlaid effect by effect.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_effects: Option<Box<crate::wordart::TextEffects>>,
    /// BCP 47 language tag (proofing).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no_proof: Option<bool>,
    /// Right-to-left run (OOXML `w:rtl`): its characters are complex script and read right to left.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rtl: Option<bool>,
    /// Format the whole run with the complex-script properties below (OOXML `w:cs`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cs: Option<bool>,
    /// Complex-script font (Arabic, Persian, Hebrew…; OOXML `w:rFonts/@w:cs`). `None` = `font`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_cs: Option<String>,
    /// East Asian font (Chinese, Japanese and Korean text; OOXML `w:rFonts/@w:eastAsia`). `None` =
    /// inherit, then `font`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_ea: Option<String>,
    /// The theme font slot of the East Asian font (`w:rFonts/@w:eastAsiaTheme`: `minorEastAsia`,
    /// `majorEastAsia`…), kept so saving writes it back. Word picks the East Asian font through it
    /// (over `font_ea`); losing it changes which font Word uses for CJK and East Asian punctuation,
    /// and so the line breaks. Layout doesn't read it: `font_ea` and inheritance decide there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_ea_theme: Option<ThemeFont>,
    /// The theme font slot of the complex-script font (`w:rFonts/@w:cstheme`: `minorBidi`…), kept
    /// so saving writes it back, like `font_ea_theme`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_cs_theme: Option<ThemeFont>,
    /// Complex-script size, points (`w:szCs`). `None` leaves the inherited value unchanged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size_cs: Option<f32>,
    /// Complex-script bold / italic (`w:bCs`, `w:iCs`). `None` leaves the inherited value unchanged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bold_cs: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub italic_cs: Option<bool>,
    /// BCP 47 language of complex-script text (`w:lang/@w:bidi`, e.g. `fa-IR`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lang_bidi: Option<String>,
    /// BCP 47 language of East Asian text (`w:lang/@w:eastAsia`, e.g. `zh-CN`, `ja-JP`, `ko-KR`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lang_ea: Option<String>,
    /// East Asian typography: two lines in one and horizontal in vertical (`w:eastAsianLayout`).
    /// Kept for round trip; layout doesn't apply it yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub east_asian_layout: Option<EastAsianLayout>,
    /// Hyperlink target: a URL, or `#bookmark` for an internal link.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// Destination location in the hyperlink's target document (`w:docLocation`), kept for round trip.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link_location: Option<String>,
    /// Optional ScreenTip for the hyperlink. Runs from one link can share its text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link_tooltip: Option<Arc<str>>,
    /// The hyperlink's `w:history` when a .docx file had it off or left it out. `None` writes it
    /// on, as Word does for a new link.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link_history: Option<LinkHistory>,
    /// Tracked insertion: index into `Document::revisions`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ins: Option<u32>,
    /// Tracked deletion: index into `Document::revisions`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub del: Option<u32>,
    /// Tracked formatting change (`w:rPrChange`): the formatting before it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fmt_change: Option<Box<PropChange<CharProps>>>,
}

/// East Asian typography settings of a run (ISO/IEC 29500-1 §17.3.2.10, `w:eastAsianLayout`):
/// *two lines in one* sets the run's text on two sub-lines inside one line (warichu), *horizontal
/// in vertical* turns it 90° to read across a vertical line (tate-chu-yoko). Each attribute is
/// `None` when the file doesn't say.
#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EastAsianLayout {
    /// East Asian typography run id (`w:id`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<i32>,
    /// Two lines in one (`w:combine`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub combine: Option<bool>,
    /// Brackets around two lines in one (`w:combineBrackets`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub combine_brackets: Option<CombineBrackets>,
    /// Horizontal in vertical (`w:vert`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vert: Option<bool>,
    /// Compress horizontal-in-vertical text to the line height (`w:vertCompress`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vert_compress: Option<bool>,
}

/// A mark over or under each character (`ST_Em`, ECMA-376 §17.18.24): Word's Font › Emphasis
/// mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum EmphasisMark {
    #[default]
    None,
    /// A dot above.
    Dot,
    /// A comma (sesame) above.
    Comma,
    /// A hollow circle above.
    Circle,
    /// A dot below.
    UnderDot,
}

impl EmphasisMark {
    pub const ALL: [EmphasisMark; 5] = [EmphasisMark::None, EmphasisMark::Dot, EmphasisMark::Comma, EmphasisMark::Circle, EmphasisMark::UnderDot];
    /// OOXML `w:em` value.
    pub fn ooxml(self) -> &'static str {
        match self {
            EmphasisMark::None => "none",
            EmphasisMark::Dot => "dot",
            EmphasisMark::Comma => "comma",
            EmphasisMark::Circle => "circle",
            EmphasisMark::UnderDot => "underDot",
        }
    }
    /// The mark an OOXML `w:em` value names; unknown values are none.
    pub fn from_ooxml(v: &str) -> EmphasisMark {
        EmphasisMark::ALL.into_iter().find(|m| m.ooxml() == v.trim()).unwrap_or_default()
    }
}

/// Brackets around two lines in one (`ST_CombineBrackets`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CombineBrackets {
    None,
    Round,
    Square,
    Angle,
    Curly,
}

impl CombineBrackets {
    pub const ALL: [CombineBrackets; 5] =
        [CombineBrackets::None, CombineBrackets::Round, CombineBrackets::Square, CombineBrackets::Angle, CombineBrackets::Curly];
    /// OOXML `w:combineBrackets` value.
    pub fn ooxml(self) -> &'static str {
        match self {
            CombineBrackets::None => "none",
            CombineBrackets::Round => "round",
            CombineBrackets::Square => "square",
            CombineBrackets::Angle => "angle",
            CombineBrackets::Curly => "curly",
        }
    }
    /// The value for `s`, `None` for one the schema doesn't have.
    pub fn from_ooxml(s: &str) -> Option<CombineBrackets> {
        CombineBrackets::ALL.into_iter().find(|b| b.ooxml() == s)
    }
}

/// A tracked formatting change (ECMA-376 §17.13.5: `w:rPrChange`, `w:pPrChange`,
/// `w:tblPrChange`, `w:trPrChange`, `w:tcPrChange`, `w:sectPrChange`): the properties as they
/// were before the change, and the revision (author, date) that made it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PropChange<T> {
    /// Index into `Document::revisions`.
    pub rev: u32,
    /// The properties before the change (formatting only: no revision or link marks).
    pub old: T,
}

impl<T> PropChange<T> {
    pub fn boxed(rev: u32, old: T) -> Option<Box<PropChange<T>>> {
        Some(Box::new(PropChange { rev, old }))
    }
}

/// A tracked change of a paragraph's list numbering (`w:numberingChange`, kept for round trip):
/// `original` is the number as it was shown before the change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct NumChange {
    /// Index into `Document::revisions`.
    pub rev: u32,
    pub original: String,
}

// `$out.$f = Some($v)` for each field `$self` leaves unset and `$base` sets to something else.
macro_rules! unset_as {
    ($self:ident, $base:ident, $out:ident; $($f:ident = $v:expr),* $(,)?) => {$(
        if $self.$f.is_none() && $base.$f.is_some() && $base.$f != Some($v) {
            $out.$f = Some($v);
        }
    )*};
}

impl CharProps {
    /// The same formatting outside a hyperlink: no link target, and no "Hyperlink" character
    /// style that came with it, and no break clearing (a mark of the run it sits on, not of what
    /// is typed after it). What a paragraph mark or text typed next to a link or a clearing
    /// break gets.
    pub fn unlinked(&self) -> CharProps {
        let mut c = self.clone();
        c.break_clear = None;
        if c.link.take().is_some() && c.style.as_deref() == Some("Hyperlink") {
            c.style = None;
        }
        c.link_tooltip = None;
        c.link_location = None;
        c.link_history = None;
        c
    }

    /// The fields of `self` that differ from `base` (equal ones unset): what `self` adds when
    /// overlaid on `base`.
    pub fn minus(mut self, base: &CharProps) -> CharProps {
        let font = self.font.clone();
        let color = self.color;
        self.minus_text_style(base);
        // A colour takes a text fill below it off (`overlay`): one equal to the base's still has
        // to say so where the base has a fill and `self` doesn't.
        if base.text_effects.as_deref().is_some_and(|fx| fx.fill.is_some()) && self.text_effects.as_deref().is_none_or(|fx| fx.fill.is_none()) {
            self.color = color;
        }
        self.minus_shading(base);
        self.minus_latin_theme(base, font);
        self.minus_run_visibility(base);
        self.minus_script_style(base);
        self.minus_document_marks(base);
        self
    }

    /// Direct formatting that, laid over `base`, gives `self`'s look (both the formatting of a
    /// style chain): the fields that differ, and each that `base` sets and `self` leaves unset at
    /// the value an unset field resolves to (off, [`DEFAULT_FONT_SIZE`], automatic colour, no border,
    /// snapped to the grid, standard and contextual ligatures…). What
    /// a run moved from one style to another keeps, as Word does bringing a chunk's last
    /// paragraph in on the document's style of that name. No character style, and nothing of
    /// whether the text is complex script or right to left: Word brings neither `w:cs` nor `w:rtl`
    /// of the chunk's style along, set or off, and the text keeps what the base says (measured in
    /// Word for Windows: Thai and Latin drawn at the base's complex-script size under a base
    /// `w:cs`, at the plain size under a chunk-only `w:cs`).
    pub fn against(&self, base: &CharProps) -> CharProps {
        let mut out = self.clone().minus(base);
        out.style = None;
        out.cs = None;
        out.rtl = None;
        self.unset_text_as_default(base, &mut out);
        self.unset_layout_as_default(base, &mut out);
        self.unset_look_as_none(base, &mut out);
        out
    }

    /// For [`CharProps::against`]: shading and text effects `base` gives and `self` doesn't,
    /// taken off as Word takes them off the text of a chunk's last paragraph (measured: an
    /// automatic `w:shd`, each effect at nothing, and a text fill by the text's own colour, which
    /// Word draws over a fill its styles give).
    fn unset_look_as_none(&self, base: &CharProps, out: &mut CharProps) {
        if self.shading.is_none() && self.shading_auto.is_none() && base.shading.is_some() {
            out.shading_auto = Some(true);
        }
        let Some(b) = base.text_effects.as_deref() else { return };
        let own = self.text_effects.as_deref().cloned().unwrap_or_default();
        let none = crate::wordart::TextEffects::none();
        let fx = out.text_effects.get_or_insert_with(Default::default);
        if b.glow.is_some() && own.glow.is_none() {
            fx.glow = none.glow;
        }
        if b.shadow.is_some() && own.shadow.is_none() {
            fx.shadow = none.shadow;
        }
        if b.reflection.is_some() && own.reflection.is_none() {
            fx.reflection = none.reflection;
        }
        if b.outline.is_some() && own.outline.is_none() {
            fx.outline = none.outline;
        }
        if fx.is_empty() {
            out.text_effects = None;
        }
        if b.fill.is_some() && own.fill.is_none() {
            out.color = Some(self.color.unwrap_or(TextColor::Auto));
        }
    }

    /// For [`CharProps::against`]: each text field `base` sets and `self` leaves unset, at the
    /// value an unset one resolves to.
    fn unset_text_as_default(&self, base: &CharProps, out: &mut CharProps) {
        unset_as!(self, base, out;
            bold = false,
            italic = false,
            strike = false,
            double_strike = false,
            caps = false,
            small_caps = false,
            hidden = false,
            outline = false,
            shadow = false,
            emboss = false,
            engrave = false,
            no_proof = false,
            size = DEFAULT_FONT_SIZE,
            underline = Underline::None,
            color = TextColor::Auto,
            highlight = Highlight::None,
            font = crate::styles::BODY_FONT.to_string(),
        );
        // The complex-script values fall back to the plain ones.
        unset_as!(self, base, out;
            size_cs = self.size.unwrap_or(DEFAULT_FONT_SIZE),
            bold_cs = self.bold.unwrap_or(false),
            italic_cs = self.italic.unwrap_or(false),
            font_cs = self.font.clone().unwrap_or_else(|| crate::styles::BODY_FONT.to_string()),
        );
    }

    /// For [`CharProps::against`]: the same for placement, spacing, border and the run's other
    /// switches.
    fn unset_layout_as_default(&self, base: &CharProps, out: &mut CharProps) {
        unset_as!(self, base, out;
            vert_align = VertAlign::Baseline,
            spacing = 0.0,
            scale = 100.0,
            position = 0.0,
            kern = 0.0,
            emphasis = EmphasisMark::None,
            web_hidden = false,
            snap_to_grid = true,
            ligatures = Ligatures { standard: true, contextual: true, historical: false, discretional: false },
            border = Border { style: BorderStyle::None, width: 0.0, color: None, space: 0.0 },
        );
    }

    fn minus_latin_theme(&mut self, base: &CharProps, font: Option<String>) {
        // A slot stays with a font that stays: overlaid alone, the font would clear the base's
        // slots (`overlay_latin_theme`), so dropping a slot equal to the base's would lose it.
        let keep = (self.font_ascii_theme, self.font_hansi_theme);
        drop_same_fields!(self, base; font_ascii_theme, font_hansi_theme);
        // And a font equal to the base's stays when its slots differ (a chosen font clears
        // them): without it the patch's `None` slots would inherit the base's again.
        if self.font.is_none() && font.is_some() && keep != (base.font_ascii_theme, base.font_hansi_theme) {
            self.font = font;
        }
        if self.font.is_some() {
            (self.font_ascii_theme, self.font_hansi_theme) = keep;
        }
    }

    fn minus_text_style(&mut self, base: &CharProps) {
        drop_same_fields!(self, base; style, font, sym_font, size, bold, italic, underline, underline_color, strike, double_strike, color, highlight,
            shading, border, vert_align, caps, small_caps, hidden, spacing, scale, position, kern, outline, shadow, emboss, engrave, lang, no_proof, rtl);
    }

    fn minus_shading(&mut self, base: &CharProps) {
        drop_same_fields!(self, base; shading_auto);
    }

    fn minus_run_visibility(&mut self, base: &CharProps) {
        drop_same_fields!(self, base; web_hidden, snap_to_grid, emphasis);
    }

    fn minus_script_style(&mut self, base: &CharProps) {
        // As for the Latin slots: a slot stays while its named font does.
        let keep = (self.font_ea_theme, self.font_cs_theme);
        let (ea, cs) = (self.font_ea.clone(), self.font_cs.clone());
        drop_same_fields!(self, base; cs, font_cs, font_ea, font_ea_theme, font_cs_theme, size_cs, bold_cs, italic_cs, lang_bidi, lang_ea, east_asian_layout);
        // A font equal to the base's stays when its slot differs, as for the Latin slots.
        if self.font_ea.is_none() && keep.0 != base.font_ea_theme {
            self.font_ea = ea;
        }
        if self.font_cs.is_none() && keep.1 != base.font_cs_theme {
            self.font_cs = cs;
        }
        if self.font_ea.is_some() {
            self.font_ea_theme = keep.0;
        }
        if self.font_cs.is_some() {
            self.font_cs_theme = keep.1;
        }
    }

    fn minus_document_marks(&mut self, base: &CharProps) {
        if self.link == base.link
            && self.link_tooltip == base.link_tooltip
            && self.link_location == base.link_location
            && self.link_history == base.link_history
        {
            self.link = None;
            self.link_tooltip = None;
            self.link_location = None;
            self.link_history = None;
        }
        drop_same_fields!(self, base; ins, del, ligatures, break_clear);
    }

    /// Apply every `Some` field of `patch` on top of `self`.
    ///
    /// Plain and complex-script properties inherit independently. Commands that intend to
    /// format both scripts must set both values explicitly.
    pub fn overlay(&mut self, patch: &CharProps) {
        self.overlay_text_style(patch);
        self.overlay_shading(patch);
        self.overlay_latin_theme(patch);
        self.overlay_run_visibility(patch);
        self.overlay_script_style(patch);
        self.overlay_document_marks(patch);
        if let Some(p) = &patch.text_effects {
            self.text_effects.get_or_insert_with(Default::default).overlay(p);
        }
        // Word draws a run's own colour over a text fill its styles give (measured: a style's red
        // `w14:textFill` under the run's blue or automatic `w:color`): a colour set without a fill
        // takes the fill below off.
        if patch.color.is_some()
            && patch.text_effects.as_deref().is_none_or(|fx| fx.fill.is_none())
            && let Some(fx) = self.text_effects.as_deref_mut()
        {
            fx.fill = None;
            if fx.is_empty() {
                self.text_effects = None;
            }
        }
    }

    fn overlay_latin_theme(&mut self, patch: &CharProps) {
        // A font set replaces both slots with its own, `None` included (as for `font_ea_theme`):
        // a slot left from the base would name another font, and Word reads it over `font`.
        if patch.font.is_some() {
            (self.font_ascii_theme, self.font_hansi_theme) = (patch.font_ascii_theme, patch.font_hansi_theme);
        } else {
            overlay_fields!(self, patch; font_ascii_theme, font_hansi_theme);
        }
    }

    fn overlay_text_style(&mut self, patch: &CharProps) {
        overlay_fields!(self, patch; style, font, sym_font, size, bold, italic, underline, underline_color, strike, double_strike, color, highlight,
            shading, border, vert_align, caps, small_caps, hidden, spacing, scale, position, kern, outline, shadow, emboss, engrave, lang, no_proof, rtl);
    }

    /// A shading and "no shading" replace each other.
    fn overlay_shading(&mut self, patch: &CharProps) {
        if patch.shading.is_some() {
            self.shading_auto = None;
        } else if patch.shading_auto == Some(true) {
            self.shading = None;
            self.shading_auto = Some(true);
        }
    }

    fn overlay_run_visibility(&mut self, patch: &CharProps) {
        overlay_fields!(self, patch; web_hidden, snap_to_grid, emphasis);
    }

    fn overlay_script_style(&mut self, patch: &CharProps) {
        // A font set without a theme slot replaces the slot too: in Word the slot wins over the
        // named font, so keeping it would hide the font just chosen.
        if patch.font_ea.is_some() && patch.font_ea_theme.is_none() {
            self.font_ea_theme = None;
        }
        if patch.font_cs.is_some() && patch.font_cs_theme.is_none() {
            self.font_cs_theme = None;
        }
        overlay_fields!(self, patch; cs, font_cs, font_ea, font_ea_theme, font_cs_theme, size_cs, bold_cs, italic_cs, lang_bidi, lang_ea, east_asian_layout);
    }

    fn overlay_document_marks(&mut self, patch: &CharProps) {
        if let Some(link) = &patch.link {
            self.link = Some(link.clone());
            self.link_tooltip = patch.link_tooltip.clone();
            self.link_location = patch.link_location.clone();
            self.link_history = patch.link_history;
        }
        overlay_fields!(self, patch; ins, del, fmt_change, ligatures, break_clear);
    }
    pub fn overlaid(mut self, patch: &CharProps) -> CharProps {
        self.overlay(patch);
        self
    }
    pub fn is_empty(&self) -> bool {
        *self == CharProps::default()
    }
    /// The font a character of this run is shown in: the symbol's own font when it has one
    /// ([`Self::sym_font`]), else the run's font.
    pub fn shown_font(&self) -> Option<&str> {
        self.sym_font.as_deref().filter(|f| !f.trim().is_empty()).or(self.font.as_deref())
    }
    /// The same formatting for text typed or painted next to a symbol: without the symbol's own
    /// font.
    pub fn without_symbol(mut self) -> CharProps {
        self.sym_font = None;
        self
    }
    /// Clear direct formatting but keep what isn't "formatting" (links, revisions, character style
    /// is cleared too, as Word's Clear Formatting does).
    pub fn cleared(&self) -> CharProps {
        CharProps {
            link: self.link.clone(),
            link_location: self.link_location.clone(),
            link_tooltip: self.link_tooltip.clone(),
            link_history: self.link_history,
            ins: self.ins,
            del: self.del,
            fmt_change: self.fmt_change.clone(),
            // A symbol stays the symbol it is, and a break clears what it cleared.
            sym_font: self.sym_font.clone(),
            break_clear: self.break_clear,
            ..Default::default()
        }
    }
    /// Just the formatting: without the link, revision marks, tracked formatting change and
    /// break clearing.
    pub fn formatting(&self) -> CharProps {
        CharProps {
            break_clear: None,
            link: None,
            link_location: None,
            link_tooltip: None,
            link_history: None,
            ins: None,
            del: None,
            fmt_change: None,
            ..self.clone()
        }
    }
}
