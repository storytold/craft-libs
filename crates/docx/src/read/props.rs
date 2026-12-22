//! `w:rPr`, `w:pPr`, table/row/cell and section property readers.

use std::collections::HashMap;

use craft_wordmodel::para::cap_alt;
use craft_wordmodel::props::{
    Align, Border, BorderColorSources, BorderStyle, Borders, CellProps, CharProps, ColorSource, CombineBrackets, EastAsianLayout, HeightRule,
    Highlight, Kashida, LineSpacing, NumRef, ParaProps, ParagraphTextDirection, Rgb, RowProps, SHADING_PATTERNS, ShadingSource, TabAlign, TabLeader,
    TabStop, TableFloat, TableLook, TableProps, TextAlignment, TextColor, TextDirection, ThemeColor, ThemeFont, ThemeRef, Underline, VAlign, VMerge,
    VertAlign,
};
use craft_wordmodel::section::{
    Columns, DocGrid, DocGridType, LineNumberRestart, LineNumbering, MAX_CHAR_SPACE, MAX_GRID_PITCH, NotePos, NoteProps, NoteRestart, NumFormat,
    PageVAlign, SectionProps, SectionStart,
};

use super::MAX_FONT_NAME;
use crate::units::{int, line_multiple, measure, on_off, tw, tw_i16, tw_u16, u32_of};

/// A text frame (`w:framePr` without a drop cap, ECMA-376 §17.3.1.11), sizes and offsets in
/// points (clamped), names kept as OOXML writes them.
fn text_frame(k: &El) -> craft_wordmodel::props::TextFrame {
    let len = |name: &str| tw(k, name).filter(|v| v.is_finite()).map(|v| v.clamp(-1584.0, 1584.0));
    let word = |name: &str, allowed: &[&str], default: &str| k.attr(name).filter(|v| allowed.contains(v)).unwrap_or(default).to_string();
    let align = |name: &str, allowed: &[&str]| k.attr(name).filter(|v| allowed.contains(v)).map(str::to_string);
    craft_wordmodel::props::TextFrame {
        w: len("w:w").filter(|v| *v >= 0.0),
        h: len("w:h").map(f32::abs),
        h_exact: k.attr("w:hRule") == Some("exact"),
        x: len("w:x").unwrap_or(0.0),
        y: len("w:y").unwrap_or(0.0),
        x_align: align("w:xAlign", &["left", "center", "right", "inside", "outside"]),
        y_align: align("w:yAlign", &["top", "center", "bottom", "inside", "outside"]),
        h_anchor: word("w:hAnchor", &["text", "margin", "page"], "page"),
        v_anchor: word("w:vAnchor", &["text", "margin", "page"], "page"),
        wrap: word("w:wrap", &["around", "auto", "notBeside", "none", "tight", "through"], "auto"),
        anchor_lock: k.attr("w:anchorLock").map(|v| !matches!(v.trim(), "0" | "false" | "off" | "False" | "FALSE")),
        h_space: len("w:hSpace").unwrap_or(0.0).max(0.0),
        v_space: len("w:vSpace").unwrap_or(0.0).max(0.0),
    }
}
use crate::xml::El;

/// Context for property reading: theme fonts and colours, and style id aliases.
#[derive(Default)]
pub struct PropCtx {
    pub major_font: String,
    pub minor_font: String,
    /// The theme's complex-script fonts (`a:cs`), which the `…Bidi` theme slots fall back on.
    pub major_cs: String,
    pub minor_cs: String,
    /// The theme's per-script fonts (`a:font script="Arab" typeface="…"`).
    pub major_scripts: Vec<(String, String)>,
    pub minor_scripts: Vec<(String, String)>,
    /// The script (ISO 15924) of `w:themeFontLang/@w:bidi`, which picks the font a `…Bidi` theme
    /// slot names. `None` = the settings name no bidi language.
    pub bidi_script: Option<&'static str>,
    /// The theme's colour scheme (dk1, lt1, dk2, lt2, accent1..6, hlink, folHlink); empty when the
    /// package has none, and then `w:themeColor` falls back to the fixed colour.
    pub theme_colors: Vec<Rgb>,
    /// `w:clrSchemeMapping`: the scheme slot each of text1, background1, text2, background2,
    /// accent1..6, hyperlink and followedHyperlink uses. `None` = the default (same order).
    pub color_map: Option<[u8; 12]>,
    /// Keep no record of the theme colours colours come from ([`CharProps::color_sources`]): set
    /// where the save would give the references other colours (no theme colour scheme, or a
    /// nested `altChunk` document whose theme isn't its container's). The colours stay as shown.
    /// Only a shading that paints nothing keeps its record ([`PropCtx::shading`]).
    pub drop_color_sources: bool,
    /// Style id renames (e.g. a localized default paragraph style id → `Normal`).
    pub alias: HashMap<String, String>,
    /// The theme's colours (for WordArt effects in theme colours).
    pub theme: Vec<Rgb>,
}

/// The colours a document resolves theme colours through: its theme's twelve and its colour
/// scheme mapping ([`PropCtx::theme_key`]).
pub(crate) type ThemeKey = ([Rgb; 12], [u8; 12]);

/// A `w:numPr` that gives a level (`w:ilvl`) and no list (`w:numId`): the list is the one the
/// paragraph's style chain uses (ECMA-376 §17.3.1.19). A placeholder while reading, never left in
/// a document (`resolve_list_levels`).
pub(crate) const LEVEL_ONLY: u32 = u32::MAX;

/// The font Word draws a `minorBidi`/`majorBidi` theme slot in when the settings name no bidi
/// language, or the theme has no font for it.
const BIDI_THEME_FALLBACK_FONT: &str = "Times New Roman";

/// The script a language tag is written in, as a theme's `a:font script` names it (ISO 15924, and
/// Office's own `Uigh` for Uyghur and `Viet` for Vietnamese): an explicit script subtag
/// (`ku-Arab`), else the language's usual script. Languages not listed are taken as Latin.
pub fn lang_script(tag: &str) -> &'static str {
    const SCRIPTS: &[&str] = &[
        "Arab", "Armn", "Beng", "Cans", "Cher", "Cyrl", "Deva", "Ethi", "Geor", "Grek", "Gujr", "Guru", "Hang", "Hans", "Hant", "Hebr", "Jpan",
        "Khmr", "Knda", "Laoo", "Latn", "Mlym", "Mong", "Mymr", "Orya", "Sinh", "Syrc", "Taml", "Telu", "Tfng", "Thaa", "Thai", "Tibt", "Uigh",
        "Viet", "Yiii",
    ];
    let mut parts = tag.trim().split(['-', '_']).filter(|p| !p.is_empty());
    let lang = parts.next().unwrap_or_default().to_ascii_lowercase();
    let rest: Vec<&str> = parts.take(8).collect();
    if let Some(s) = rest.iter().find_map(|p| SCRIPTS.iter().find(|s| s.eq_ignore_ascii_case(p))) {
        return s;
    }
    match lang.as_str() {
        "ar" | "fa" | "ur" | "ps" | "sd" | "ckb" | "prs" => "Arab",
        "ug" => "Uigh",
        "vi" => "Viet",
        "he" | "yi" => "Hebr",
        "syr" => "Syrc",
        "dv" => "Thaa",
        "th" => "Thai",
        "hi" | "mr" | "ne" | "sa" | "kok" => "Deva",
        "bn" | "as" => "Beng",
        // Measured in Word: Punjabi takes the Arabic-script font in Pakistan, Gurmukhi elsewhere.
        "pa" if rest.iter().any(|p| p.eq_ignore_ascii_case("pk")) => "Arab",
        "pa" => "Guru",
        "gu" => "Gujr",
        "or" => "Orya",
        "ta" => "Taml",
        "te" => "Telu",
        "kn" => "Knda",
        "ml" => "Mlym",
        "si" => "Sinh",
        "lo" => "Laoo",
        "km" => "Khmr",
        "bo" => "Tibt",
        "my" => "Mymr",
        "am" | "ti" => "Ethi",
        "chr" => "Cher",
        "iu" => "Cans",
        "ii" => "Yiii",
        "ka" => "Geor",
        "hy" => "Armn",
        "el" => "Grek",
        "ja" => "Jpan",
        "ko" => "Hang",
        "zh" if rest.iter().any(|p| ["tw", "hk", "mo"].iter().any(|r| r.eq_ignore_ascii_case(p))) => "Hant",
        "zh" => "Hans",
        _ => "Latn",
    }
}

/// The list a level-only `numPr` refers to: the nearest numbering in style `style`'s based-on chain
/// (its own included) that names a list. `None` when no style in the chain has one.
pub(crate) fn chain_list(sheet: &craft_wordmodel::styles::StyleSheet, style: &str) -> Option<u32> {
    sheet.chain(style).iter().rev().filter_map(|s| s.para.numbering).map(|n| n.num).find(|n| *n != LEVEL_ONLY)
}

/// Resolve level-only numbering in `p` against its style chain (`style` when it has none).
pub(crate) fn resolve_level_only(sheet: &craft_wordmodel::styles::StyleSheet, p: &mut ParaProps, style: &str) {
    if let Some(n) = p.numbering.as_mut().filter(|n| n.num == LEVEL_ONLY) {
        match chain_list(sheet, p.style.as_deref().unwrap_or(style)) {
            Some(num) => n.num = num,
            None => p.numbering = None,
        }
    }
}

/// A `w:rFonts` value as the document keeps it: `None` when it names no family, else its leading
/// families up to [`MAX_FONT_NAME`] bytes, cut at a `;` so no name is split. A LibreOffice file
/// names its Latin font as a semicolon-separated fallback list, and a real list names a few
/// families; a longer value is corrupt or hostile, and every piece of text drawn in it would pay
/// for its whole length as the list is classified and resolved. Keeping the leading families keeps
/// the family such a list picks, and the rest of the value is dropped like `w:cs`/`w:eastAsia`
/// drop an over-long name.
fn bounded_font_list(v: &str) -> Option<String> {
    if v.len() <= MAX_FONT_NAME {
        return (!v.is_empty()).then(|| v.to_string());
    }
    let mut end = 0usize;
    for part in v.split_inclusive(';') {
        let next = end + part.len();
        if next > MAX_FONT_NAME {
            break;
        }
        end = next;
    }
    let kept = v.get(..end)?.trim_end_matches(';');
    (!kept.is_empty()).then(|| kept.to_string())
}

impl PropCtx {
    pub fn style_id(&self, id: &str) -> String {
        self.alias.get(id).cloned().unwrap_or_else(|| id.to_string())
    }

    fn theme_font(&self, t: &str) -> Option<String> {
        let major = t.starts_with("major");
        let latin = if major { &self.major_font } else { &self.minor_font };
        if t.ends_with("Bidi") {
            return Some(self.bidi_theme_font(major));
        }
        (!latin.is_empty()).then(|| latin.clone())
    }

    /// The font a `majorBidi`/`minorBidi` theme slot names. Measured in Word for Mac: the theme's
    /// font for the script of the settings' `w:themeFontLang/@w:bidi` (its `a:latin` for a Latin
    /// language), else the theme's `a:cs`, else Times New Roman; with no bidi language there,
    /// Times New Roman whatever the theme says. The run's own `w:lang` plays no part.
    fn bidi_theme_font(&self, major: bool) -> String {
        let (latin, cs, scripts) =
            if major { (&self.major_font, &self.major_cs, &self.major_scripts) } else { (&self.minor_font, &self.minor_cs, &self.minor_scripts) };
        let named = |f: &String| (!f.is_empty()).then(|| f.clone());
        let Some(script) = self.bidi_script else { return BIDI_THEME_FALLBACK_FONT.to_string() };
        let by_script = if script == "Latn" { named(latin) } else { scripts.iter().find(|(s, _)| s == script).and_then(|(_, f)| named(f)) };
        by_script.or_else(|| named(cs)).unwrap_or_else(|| BIDI_THEME_FALLBACK_FONT.to_string())
    }

    /// The theme colour `e` names in `attr` (`w:themeColor`, `w:themeFill`), through the colour
    /// scheme mapping, with its `tint` or else its `shade` (hex bytes) applied to the HSL
    /// luminance as Word does: given both, Word applies the tint alone (MS-OI29500 17.3.2.6 b,
    /// 17.4.32 a; [`ThemeRef::resolve`]). When given it supersedes the fixed colour; `None` leaves
    /// the fixed one.
    fn theme_color(&self, e: &El, attr: &str, tint: &str, shade: &str) -> Option<Rgb> {
        theme_ref(e, attr, tint, shade)?.resolve(&self.theme_colors, self.color_map.as_ref())
    }

    /// The theme colour `e` gives its colour (`w:themeColor` and its tint and shade), with the
    /// fixed colour it stores in `value` and the colour the property is `shown` in: kept so saving
    /// writes them back (`ECMA-376` §17.3.2.6, §17.3.2.40, §17.3.4). `None` when it gives none.
    fn color_source(&self, e: &El, value: &str, shown: Option<TextColor>) -> Option<ColorSource> {
        if self.drop_color_sources {
            return None;
        }
        let theme = theme_ref(e, "w:themeColor", "w:themeTint", "w:themeShade")?;
        Some(ColorSource { theme, value: e.attr(value).and_then(TextColor::parse), shown })
    }

    /// What theme colours resolve through ([`ThemeKey`]); `None` without a theme.
    pub(crate) fn theme_key(&self) -> Option<ThemeKey> {
        let colors: [Rgb; 12] = self.theme_colors.as_slice().try_into().ok()?;
        Some((colors, self.color_map.unwrap_or([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11])))
    }

    /// `w:background`: its colour, a theme colour first as for text (`w:color` is the fixed one;
    /// `auto` is none), and the record of that theme colour.
    pub fn background(&self, e: &El) -> (Option<Rgb>, Option<ColorSource>) {
        let color = self.theme_color(e, "w:themeColor", "w:themeTint", "w:themeShade").or_else(|| e.attr("w:color").and_then(Rgb::parse));
        (color, self.color_source(e, "w:color", color.map(TextColor::Rgb)))
    }

    /// `w:shd`: the shading shown ([`Self::shd_fill`]) and, when the element gives either of its
    /// colours as a theme colour, all of it as the file gives it (§17.3.5), kept for saving. A
    /// clear pattern over an automatic fill paints nothing but replaces the inherited shading, so
    /// it is kept where theme colours are dropped too ([`Self::drop_color_sources`]): its theme
    /// colour is on the pattern colour, which it doesn't paint.
    pub fn shading(&self, e: &El) -> (Option<Rgb>, Option<ShadingSource>) {
        let shown = self.shd_fill(e);
        let color_theme = theme_ref(e, "w:themeColor", "w:themeTint", "w:themeShade");
        let fill_theme = theme_ref(e, "w:themeFill", "w:themeFillTint", "w:themeFillShade");
        let paints_nothing = e.attr("w:val") == Some("clear") && shown.is_none() && fill_theme.is_none();
        if (self.drop_color_sources && !paints_nothing) || (color_theme.is_none() && fill_theme.is_none()) {
            return (shown, None);
        }
        let source = ShadingSource {
            pattern: e.attr("w:val").filter(|v| SHADING_PATTERNS.contains(v)).map(str::to_string),
            color: e.attr("w:color").and_then(TextColor::parse),
            color_theme,
            fill: e.attr("w:fill").and_then(TextColor::parse),
            fill_theme,
            shown,
        };
        (shown, Some(source))
    }

    /// `w:shd`: its fill colour (a theme fill first), or a solid pattern's colour.
    pub fn shd_fill(&self, e: &El) -> Option<Rgb> {
        // `nil` counts as no shading, whatever fill it carries (MS-OI29500 17.18.78).
        if e.attr("w:val") == Some("nil") {
            return None;
        }
        if let Some(c) = self.theme_color(e, "w:themeFill", "w:themeFillTint", "w:themeFillShade") {
            return Some(c);
        }
        // A solid pattern without a fill is painted in its pattern colour, a theme one first.
        if e.attr("w:val") == Some("solid")
            && e.attr("w:fill").and_then(Rgb::parse).is_none()
            && let Some(c) = self.theme_color(e, "w:themeColor", "w:themeTint", "w:themeShade")
        {
            return Some(c);
        }
        shd_fill(e)
    }

    /// Paragraph shading has a presence state in addition to its fixed color. In Word,
    /// paragraph nil is ignored (MS-OI29500 §2.1.553); invalid input is not automatic shading.
    fn paragraph_shading(&self, e: &El) -> Option<(Option<Rgb>, bool)> {
        // A colour the base reader applies (theme fill first, then a fixed fill; `nil` gives none)
        // stays applied whatever the pattern spelling.
        if let Some(color) = self.shd_fill(e) {
            return Some((Some(color), false));
        }
        // Automatic only for a `clear` pattern whose fill is absent or `auto` and that names no
        // theme: a failed theme lookup or an invalid fill must not turn into automatic shading.
        // The valid none sentinel instead leaves the plain fill in charge.
        let theme_named = e.attr("w:themeFill").is_some_and(|theme| theme != "none");
        let fill = e.attr("w:fill").map(str::trim);
        if e.attr("w:val") == Some("clear") && !theme_named && matches!(fill, None | Some("auto")) {
            return Some((None, true));
        }
        None
    }

    /// The character properties `e` (a `w:rPr`) sets: direct formatting, plus the fonts, size,
    /// weight and posture of the complex-script and East Asian text beside them.
    pub fn rpr(&self, e: &El) -> CharProps {
        let mut c = CharProps::default();
        for k in e.els() {
            match k.name.as_str() {
                "w:rStyle" => c.style = k.attr("w:val").filter(|v| !v.is_empty()).map(|v| self.style_id(v)),
                "w:rFonts" => {
                    // A theme font supersedes the fixed font beside it (`w:asciiTheme` over
                    // `w:ascii`, `w:hAnsiTheme` over `w:hAnsi`).
                    // A LibreOffice file names the Latin font as a semicolon-separated fallback
                    // list. Names are bounded like `w:cs`/`w:eastAsia` below: a longer one is
                    // corrupt or hostile, and every piece of text drawn in it would pay for its
                    // whole length as the list is classified (see `bounded_font_list`).
                    let named = |a: &str| k.attr(a).and_then(bounded_font_list);
                    let themed = |a: &str| k.attr(a).and_then(|t| self.theme_font(t));
                    // `w:eastAsia` and `w:cs` name fonts for other scripts and stay in `font_ea` /
                    // `font_cs`: `w:hint` only picks between them for ambiguous characters, never for
                    // Latin letters. A Normal style with only `w:eastAsia`/`w:cs` keeps the
                    // `docDefaults` font, and so does a hinted run, as in Word.
                    c.font = themed("w:asciiTheme").or_else(|| named("w:ascii")).or_else(|| themed("w:hAnsiTheme")).or_else(|| named("w:hAnsi"));
                    // The complex-script font (Persian, Arabic, Hebrew text). A `w:cstheme` font is
                    // left to inherit: the theme's per-script fonts aren't read.
                    c.font_cs = k.attr("w:cs").filter(|f| !f.is_empty() && f.len() < 256).map(str::to_string);
                    // The East Asian font (Chinese, Japanese, Korean text). A `w:eastAsiaTheme` font
                    // is left to inherit, like `w:cstheme`.
                    c.font_ea = k.attr("w:eastAsia").filter(|f| !f.is_empty() && f.len() < 256).map(str::to_string);
                    // The theme slots themselves are kept for saving: Word resolves them (over the
                    // named fonts) when it lays the text out, and dropping them changes its line
                    // breaks in a document with an East Asian language.
                    c.font_ea_theme = k.attr("w:eastAsiaTheme").and_then(ThemeFont::parse);
                    c.font_cs_theme = k.attr("w:cstheme").and_then(ThemeFont::parse);
                    // The Latin slots too, when `font` came from them: saving writes them back while
                    // they still name `font`, so the text keeps following the theme in Word.
                    if c.font.is_some() {
                        let latin = |a: &str| k.attr(a).and_then(ThemeFont::parse).filter(|t| t.is_latin());
                        c.font_ascii_theme = latin("w:asciiTheme");
                        c.font_hansi_theme = latin("w:hAnsiTheme");
                    }
                }
                "w:b" => c.bold = Some(on_off(k)),
                "w:bCs" => c.bold_cs = Some(on_off(k)),
                "w:i" => c.italic = Some(on_off(k)),
                "w:iCs" => c.italic_cs = Some(on_off(k)),
                "w:cs" => c.cs = Some(on_off(k)),
                "w:caps" => c.caps = Some(on_off(k)),
                "w:smallCaps" => c.small_caps = Some(on_off(k)),
                "w:em" => c.emphasis = Some(k.attr("w:val").map(craft_wordmodel::props::EmphasisMark::from_ooxml).unwrap_or_default()),
                "w:strike" => c.strike = Some(on_off(k)),
                "w:dstrike" => c.double_strike = Some(on_off(k)),
                "w:outline" => c.outline = Some(on_off(k)),
                "w:shadow" => c.shadow = Some(on_off(k)),
                "w:emboss" => c.emboss = Some(on_off(k)),
                "w:imprint" => c.engrave = Some(on_off(k)),
                "w:noProof" => c.no_proof = Some(on_off(k)),
                "w:vanish" => c.hidden = Some(on_off(k)),
                "w:webHidden" => c.web_hidden = Some(on_off(k)),
                "w:snapToGrid" => c.snap_to_grid = Some(on_off(k)),
                "w:rtl" => c.rtl = Some(on_off(k)),
                "w:color" => {
                    c.color = match (self.theme_color(k, "w:themeColor", "w:themeTint", "w:themeShade"), k.attr("w:val")) {
                        (Some(t), _) => Some(TextColor::Rgb(t)),
                        (None, Some(v)) if v.eq_ignore_ascii_case("auto") => Some(TextColor::Auto),
                        (None, Some(v)) => Rgb::parse(v).map(TextColor::Rgb),
                        (None, None) => None,
                    };
                    let source = self.color_source(k, "w:val", c.color);
                    c.edit_color_sources(|s| s.color = source);
                }
                "w:spacing" => c.spacing = tw(k, "w:val").map(|v| v.clamp(-1584.0, 1584.0)),
                "w:w" => c.scale = k.attr("w:val").and_then(|v| measure(v.trim_end_matches('%'), 1.0)).map(|v| v.clamp(1.0, 600.0)),
                "w:kern" => c.kern = k.attr("w:val").and_then(|v| measure(v, 2.0)).map(|v| v.clamp(0.0, 1638.0)),
                "w:position" => c.position = k.attr("w:val").and_then(|v| measure(v, 2.0)).map(|v| v.clamp(-1584.0, 1584.0)),
                "w:sz" => c.size = k.attr("w:val").and_then(|v| measure(v, 2.0)).filter(|v| *v > 0.0).map(|v| v.clamp(1.0, 1638.0)),
                "w:szCs" => c.size_cs = k.attr("w:val").and_then(|v| measure(v, 2.0)).filter(|v| *v > 0.0).map(|v| v.clamp(1.0, 1638.0)),
                "w:highlight" => c.highlight = k.attr("w:val").map(Highlight::from_ooxml),
                "w:u" => {
                    // w:val has no default in the schema: without it Word draws no underline
                    c.underline = k.attr("w:val").map(Underline::from_ooxml);
                    c.underline_color =
                        self.theme_color(k, "w:themeColor", "w:themeTint", "w:themeShade").or_else(|| k.attr("w:color").and_then(Rgb::parse));
                    let source = self.color_source(k, "w:color", c.underline_color.map(TextColor::Rgb));
                    c.edit_color_sources(|s| s.underline = source);
                }
                "w:bdr" => {
                    let (border, source) = self.border(k);
                    c.border = Some(border);
                    c.edit_color_sources(|s| s.border = source);
                }
                "w:shd" => {
                    let (shading, source) = self.shading(k);
                    c.shading = shading;
                    c.edit_color_sources(|s| s.shading = source);
                }
                "w:vertAlign" => {
                    c.vert_align = k.attr("w:val").map(|v| match v {
                        "superscript" => VertAlign::Superscript,
                        "subscript" => VertAlign::Subscript,
                        _ => VertAlign::Baseline,
                    })
                }
                "w:eastAsianLayout" => {
                    let l = east_asian_layout(k);
                    c.east_asian_layout = (l != EastAsianLayout::default()).then_some(l);
                }
                "w:lang" => {
                    c.lang = k.attr("w:val").map(str::trim).filter(|v| !v.is_empty() && v.len() < 64).map(str::to_string);
                    c.lang_bidi = k.attr("w:bidi").map(str::trim).filter(|v| !v.is_empty() && v.len() < 64).map(str::to_string);
                    c.lang_ea = k.attr("w:eastAsia").map(str::trim).filter(|v| !v.is_empty() && v.len() < 64).map(str::to_string);
                }
                "w14:ligatures" => c.ligatures = k.attr("w14:val").and_then(craft_wordmodel::props::Ligatures::from_ooxml),
                n if n.starts_with("w14:") => {
                    let fx = c.text_effects.get_or_insert_with(Default::default);
                    super::wordart::read(k, &self.theme, fx);
                    if fx.is_empty() {
                        c.text_effects = None;
                    }
                }
                _ => {}
            }
        }
        c
    }

    /// `w:pPr` (without `w:sectPr`; `w:rPr` is the paragraph mark, returned separately).
    pub fn ppr(&self, e: &El) -> (ParaProps, CharProps) {
        // (`w:numPr` with a level and no list sets `LEVEL_ONLY`, resolved by the caller.)
        let mut p = ParaProps::default();
        let mut mark = CharProps::default();
        for k in e.els() {
            match k.name.as_str() {
                "w:pStyle" => p.style = k.attr("w:val").filter(|v| !v.is_empty()).map(|v| self.style_id(v)),
                "w:keepNext" => p.keep_next = Some(on_off(k)),
                "w:keepLines" => p.keep_lines = Some(on_off(k)),
                "w:pageBreakBefore" => p.page_break_before = Some(on_off(k)),
                "w:widowControl" => p.widow_control = Some(on_off(k)),
                "w:contextualSpacing" => p.contextual_spacing = Some(on_off(k)),
                "w:mirrorIndents" => p.mirror_indents = Some(on_off(k)),
                "w:adjustRightInd" => p.adjust_right_indent = Some(on_off(k)),
                "w:suppressAutoHyphens" => p.suppress_hyphens = Some(on_off(k)),
                "w:suppressLineNumbers" => p.suppress_line_numbers = Some(on_off(k)),
                "w:bidi" => p.bidi = Some(on_off(k)),
                "w:textDirection" => p.text_direction = k.attr("w:val").and_then(ParagraphTextDirection::from_ooxml),
                "w:kinsoku" => p.kinsoku = Some(on_off(k)),
                "w:wordWrap" => p.word_wrap = Some(on_off(k)),
                "w:overflowPunct" => p.overflow_punct = Some(on_off(k)),
                "w:topLinePunct" => p.top_line_punct = Some(on_off(k)),
                "w:autoSpaceDE" => p.auto_space_de = Some(on_off(k)),
                "w:autoSpaceDN" => p.auto_space_dn = Some(on_off(k)),
                "w:snapToGrid" => p.snap_to_grid = Some(on_off(k)),
                "w:textAlignment" => p.text_alignment = k.attr("w:val").and_then(TextAlignment::from_ooxml),
                "w:framePr" => {
                    if let Some(kind @ ("drop" | "margin")) = k.attr("w:dropCap") {
                        p.drop_cap = Some(k.attr("w:lines").and_then(u32_of).unwrap_or(3).clamp(1, 10) as u8);
                        p.drop_cap_margin = (kind == "margin").then_some(true);
                        p.drop_cap_distance =
                            tw(k, "w:hSpace").filter(|d| d.is_finite() && *d > 0.0).map(|d| d.min(craft_wordmodel::resolve::MAX_DROP_CAP_DISTANCE));
                    } else {
                        p.frame = Some(text_frame(k));
                    }
                }
                "w:numPr" => {
                    let num = k.child_val("w:numId").and_then(u32_of);
                    let ilvl_node = k.child("w:ilvl");
                    let ilvl =
                        ilvl_node.and_then(|node| node.attr("w:val")).and_then(int).filter(|level| (0..=8).contains(level)).map(|level| level as u32);
                    // A missing level means level zero. A present but malformed/out-of-range
                    // level invalidates this numbering reference instead of silently becoming
                    // level zero; the latter can turn hostile input into a real list.
                    if ilvl_node.is_none() || ilvl.is_some() {
                        let level = ilvl.unwrap_or(0) as u8;
                        match (num, ilvl) {
                            (Some(num), _) => p.numbering = Some(NumRef { num, level }),
                            // A level without a list: the list comes from the based-on style, as in
                            // a Heading 3 that only says "level 3" of Heading 2's list. Resolved once
                            // the styles are read (`resolve_list_levels`).
                            (None, Some(_)) => p.numbering = Some(NumRef { num: LEVEL_ONLY, level }),
                            (None, None) => {}
                        }
                    }
                }
                "w:pBdr" => {
                    let (borders, sources) = self.borders(k);
                    p.borders = Some(borders);
                    p.edit_color_sources(|s| s.borders = sources);
                }
                "w:shd" => {
                    let given = self.paragraph_shading(k);
                    if let Some((color, automatic)) = given {
                        p.shading = color;
                        p.shading_auto = automatic;
                    }
                    // Invalid input gives nothing, so it keeps no record, which would set the
                    // shading to none; a `nil` shading and a pattern not shown yet keep theirs.
                    let (_, source) = self.shading(k);
                    let source = source.filter(|s| given.is_some() || s.pattern.as_deref().is_some_and(|v| v != "clear"));
                    p.edit_color_sources(|s| s.shading = source);
                }
                "w:tabs" => {
                    let tabs: Vec<TabStop> = k.children("w:tab").take(64).filter_map(tab_stop).collect();
                    p.tabs = Some(tabs);
                }
                "w:spacing" => {
                    if let Some(v) = tw_u16(k, "w:before") {
                        p.space_before = Some(v.max(0.0));
                    }
                    if let Some(v) = tw_u16(k, "w:after") {
                        p.space_after = Some(v.max(0.0));
                    }
                    // HTML-style automatic spacing; "0" switches an inherited one off.
                    let auto = |name| k.attr(name).map(|v| matches!(v.trim(), "1" | "true" | "on"));
                    if let Some(a) = auto("w:beforeAutospacing") {
                        p.space_before_auto = Some(a);
                    }
                    if let Some(a) = auto("w:afterAutospacing") {
                        p.space_after_auto = Some(a);
                    }
                    if let Some(line) = k.attr("w:line") {
                        // Word reads the rule case-insensitively (`atleast` is seen in the wild).
                        let rule = k.attr("w:lineRule").unwrap_or("auto").to_ascii_lowercase();
                        p.line_spacing = match rule.as_str() {
                            "exact" => measure(line, 20.0).map(|v| LineSpacing::Exactly(v.abs())),
                            "atleast" => measure(line, 20.0).map(|v| LineSpacing::AtLeast(v.abs())),
                            // Strict OOXML writes the height with a unit (`13.90pt`, #2329).
                            _ => line_multiple(line).map(|v| LineSpacing::Multiple(v.abs().clamp(0.06, 132.0))),
                        };
                    }
                }
                "w:ind" => {
                    if let Some(v) = tw_i16(k, "w:left").or_else(|| tw_i16(k, "w:start")) {
                        p.indent_left = Some(v);
                    }
                    if let Some(v) = tw_i16(k, "w:right").or_else(|| tw_i16(k, "w:end")) {
                        p.indent_right = Some(v);
                    }
                    if let Some(v) = tw_i16(k, "w:hanging") {
                        p.indent_first = Some(-v);
                    } else if let Some(v) = tw_i16(k, "w:firstLine") {
                        p.indent_first = Some(v);
                    }
                    // Character units (hundredths of a character), which win when non-zero.
                    let chars = |a: &str| k.attr(a).and_then(int).map(|v| v.clamp(-158_400, 158_400) as f32 / 100.0);
                    if let Some(v) = chars("w:leftChars").or_else(|| chars("w:startChars")) {
                        p.indent_left_chars = Some(v);
                    }
                    if let Some(v) = chars("w:rightChars").or_else(|| chars("w:endChars")) {
                        p.indent_right_chars = Some(v);
                    }
                    match (chars("w:hangingChars"), chars("w:firstLineChars")) {
                        (Some(h), f) if h != 0.0 || f.is_none() => p.indent_first_chars = Some(-h),
                        (_, Some(f)) => p.indent_first_chars = Some(f),
                        _ => {}
                    }
                }
                "w:jc" => {
                    if let Some(v) = k.attr("w:val") {
                        p.align = Some(align(v));
                        if let Some(kashida) = Kashida::from_jc(v) {
                            p.kashida = Some(kashida);
                        }
                    }
                }
                "w:outlineLvl" => p.outline_level = k.attr("w:val").and_then(u32_of).map(|v| v.min(9) as u8),
                "w:rPr" => mark = self.rpr(k),
                _ => {}
            }
        }
        (p, mark)
    }
}

pub fn align(v: &str) -> Align {
    match v {
        "center" => Align::Center,
        "right" | "end" => Align::Right,
        "both" | "justify" | "lowKashida" | "mediumKashida" | "highKashida" => Align::Justify,
        "distribute" | "thaiDistribute" => Align::Distribute,
        _ => Align::Left,
    }
}

fn tab_stop(t: &El) -> Option<TabStop> {
    let pos = tw(t, "w:pos")?;
    let align = match t.attr("w:val").unwrap_or("left") {
        "center" => TabAlign::Center,
        "right" | "end" => TabAlign::Right,
        "decimal" => TabAlign::Decimal,
        "bar" => TabAlign::Bar,
        "clear" => TabAlign::Clear,
        _ => TabAlign::Left,
    };
    Some(TabStop { pos, align, leader: tab_leader(t.attr("w:leader").unwrap_or("none")) })
}

/// A tab stop's or positional tab's `w:leader` (`ST_TabTlc`, `ST_PTabLeader`).
pub(crate) fn tab_leader(v: &str) -> TabLeader {
    match v {
        "dot" => TabLeader::Dot,
        "hyphen" => TabLeader::Hyphen,
        "underscore" | "heavy" => TabLeader::Underscore,
        "middleDot" => TabLeader::MiddleDot,
        _ => TabLeader::None,
    }
}

/// The theme colour `e` names in `attr` (`w:themeColor`, `w:themeFill`) with its `tint` and
/// `shade` (hex bytes, `ST_UcharHexNumber`): `None` when it names none, or one `ST_ThemeColor`
/// doesn't have (ECMA-376 §17.18.97; `none` is no theme colour).
fn theme_ref(e: &El, attr: &str, tint: &str, shade: &str) -> Option<ThemeRef> {
    let color = ThemeColor::from_ooxml(e.attr(attr)?)?;
    let byte = |a: &str| e.attr(a).and_then(|v| u8::from_str_radix(v.trim(), 16).ok());
    Some(ThemeRef { color, tint: byte(tint), shade: byte(shade) })
}

/// `w:shd/@w:fill` (a solid fill colour; `auto` = none), ignoring theme fills ([`PropCtx::shd_fill`]).
fn shd_fill(e: &El) -> Option<Rgb> {
    let fill = e.attr("w:fill").and_then(Rgb::parse);
    if fill.is_some() {
        return fill;
    }
    // A solid pattern uses the pattern colour.
    if e.attr("w:val") == Some("solid") {
        return e.attr("w:color").and_then(Rgb::parse);
    }
    None
}

impl PropCtx {
    /// One border (`CT_Border`); its theme colour supersedes `w:color`, as for text. One without
    /// `w:sz` is width 0, as `w:sz="0"`: Word draws both at its thinnest line and gives them no
    /// room, for paragraph, character and page borders (storytold/wordcraft#5065). With the theme
    /// colour it has, kept for saving ([`Self::color_source`]).
    pub fn border(&self, e: &El) -> (Border, Option<ColorSource>) {
        self.border_or(e, 0.0)
    }

    /// One border, `missing` points wide when it gives no `w:sz`.
    fn border_or(&self, e: &El, missing: f32) -> (Border, Option<ColorSource>) {
        let style = BorderStyle::from_ooxml(e.attr("w:val").unwrap_or("single"));
        let width = e.attr("w:sz").and_then(|v| measure(v, 8.0)).unwrap_or(missing).clamp(0.0, 12.0);
        let color = self.theme_color(e, "w:themeColor", "w:themeTint", "w:themeShade").or_else(|| e.attr("w:color").and_then(Rgb::parse));
        let space = e.attr("w:space").and_then(|v| measure(v, 1.0)).unwrap_or(0.0).clamp(0.0, 31.0);
        (Border { style, width, color, space }, self.color_source(e, "w:color", color.map(TextColor::Rgb)))
    }

    /// `w:pBdr`, `w:pgBorders`.
    pub fn borders(&self, e: &El) -> (Borders, BorderColorSources) {
        self.borders_or(e, 0.0)
    }

    /// `w:tblBorders`, `w:tcBorders`, and a table style's. A border without `w:sz` is width 0 here
    /// too, as `w:sz="0"`: Word gives neither any room, where `w:sz="1"` takes an eighth of a
    /// point (storytold/wordcraft#5764). Read as half a point, every row below a pandoc table's
    /// header rule moved down half a point.
    pub fn table_borders(&self, e: &El) -> (Borders, BorderColorSources) {
        self.borders_or(e, 0.0)
    }

    fn borders_or(&self, e: &El, missing: f32) -> (Borders, BorderColorSources) {
        let mut b = Borders::default();
        let mut s = BorderColorSources::default();
        for k in e.els() {
            let (side, source) = match k.local() {
                "top" => (&mut b.top, &mut s.top),
                "left" | "start" => (&mut b.left, &mut s.left),
                "bottom" => (&mut b.bottom, &mut s.bottom),
                "right" | "end" => (&mut b.right, &mut s.right),
                "between" | "insideH" => (&mut b.between, &mut s.between),
                "insideV" => (&mut b.inside_v, &mut s.inside_v),
                _ => continue,
            };
            let (border, theme) = self.border_or(k, missing);
            (*side, *source) = (Some(border), theme);
        }
        (b, s)
    }
}

/// Margins element (`w:tblCellMar`, `w:tcMar`) → [top, left, bottom, right].
pub fn margins(e: &El) -> [f32; 4] {
    margin_sides(e).map(|side| side.unwrap_or(0.0))
}

/// Word's own cell margins (the Normal Table style): 0.08" left and right, none above or below.
pub const WORD_CELL_MARGINS: [f32; 4] = [0.0, 5.4, 0.0, 5.4];

/// A table's `w:tblCellMar` over the margins it would have without one (its
/// style's, else Word's). A side the element leaves out keeps the underlying margin, as in Word:
/// a form table that sets only `w:left` keeps its style's right margin, not none.
pub fn margins_over(e: &El, base: [f32; 4]) -> [f32; 4] {
    let sides = margin_sides(e);
    std::array::from_fn(|i| sides.get(i).copied().flatten().or_else(|| base.get(i).copied()).unwrap_or(0.0))
}

fn margin_sides(e: &El) -> [Option<f32>; 4] {
    let get = |names: &[&str]| names.iter().find_map(|n| e.child(n)).and_then(|c| tw(c, "w:w")).map(|v| v.clamp(0.0, 1584.0));
    [get(&["w:top"]), get(&["w:left", "w:start"]), get(&["w:bottom"]), get(&["w:right", "w:end"])]
}

impl PropCtx {
    pub fn tblpr(&self, e: &El) -> TableProps {
        let mut t = TableProps::default();
        for k in e.els() {
            match k.name.as_str() {
                "w:tblStyle" => t.style = k.attr("w:val").filter(|v| !v.is_empty()).map(|v| self.style_id(v)),
                "w:tblW" => {
                    let ty = k.attr("w:type").unwrap_or("dxa");
                    let w = k.attr("w:w").unwrap_or("0");
                    match ty {
                        "pct" => {
                            t.width_pct = if let Some(p) = w.strip_suffix('%') { measure(p, 1.0) } else { measure(w, 50.0) }
                                .map(|v| v.clamp(0.0, 1000.0))
                                .filter(|v| *v > 0.0)
                        }
                        "auto" | "nil" => {}
                        _ => t.width = measure(w, 20.0).filter(|v| *v > 0.0),
                    }
                }
                "w:jc" => t.align = k.attr("w:val").map(align),
                "w:tblInd" => t.indent = tw(k, "w:w"),
                "w:tblBorders" => {
                    let (borders, sources) = self.table_borders(k);
                    t.borders = Some(borders);
                    t.edit_color_sources(|s| s.borders = sources);
                }
                "w:shd" => {
                    let (shading, source) = self.shading(k);
                    t.shading = shading;
                    t.edit_color_sources(|s| s.shading = source);
                }
                "w:tblLayout" => t.fixed = k.attr("w:type") == Some("fixed"),
                "w:bidiVisual" => t.bidi_visual = on_off(k),
                "w:tblCellMar" => t.cell_margins = Some(margins(k)),
                "w:tblLook" => t.look = look(k),
                "w:tblpPr" => t.float = Some(table_float(k)),
                "w:tblOverlap" => {
                    if let Some(f) = t.float.as_mut() {
                        f.overlap = k.attr("w:val") != Some("never");
                    }
                }
                "w:tblCaption" => t.caption = k.attr("w:val").map(cap_alt),
                "w:tblDescription" => t.description = k.attr("w:val").map(cap_alt),
                _ => {}
            }
        }
        t
    }
}

/// `w:tblLook` in either the attribute form or the legacy hex bitmask form.
pub fn look(e: &El) -> TableLook {
    let mut l = TableLook::default();
    if let Some(v) = e.attr("w:val") {
        let bits = u32::from_str_radix(v.trim(), 16).unwrap_or(0x04A0);
        l.header_row = bits & 0x0020 != 0;
        l.total_row = bits & 0x0040 != 0;
        l.first_column = bits & 0x0080 != 0;
        l.last_column = bits & 0x0100 != 0;
        l.banded_rows = bits & 0x0200 == 0;
        l.banded_columns = bits & 0x0400 == 0;
    }
    let b = |name: &str| e.attr(name).map(|v| !matches!(v, "0" | "false" | "off"));
    if let Some(v) = b("w:firstRow") {
        l.header_row = v;
    }
    if let Some(v) = b("w:lastRow") {
        l.total_row = v;
    }
    if let Some(v) = b("w:firstColumn") {
        l.first_column = v;
    }
    if let Some(v) = b("w:lastColumn") {
        l.last_column = v;
    }
    if let Some(v) = b("w:noHBand") {
        l.banded_rows = !v;
    }
    if let Some(v) = b("w:noVBand") {
        l.banded_columns = !v;
    }
    l
}

pub fn trpr(e: &El) -> RowProps {
    let mut r = RowProps::default();
    for k in e.els() {
        match k.name.as_str() {
            "w:trHeight" => {
                r.height = tw(k, "w:val").map(|v| v.abs());
                r.height_rule = match k.attr("w:hRule").map(str::to_ascii_lowercase).as_deref() {
                    Some("exact") => HeightRule::Exact,
                    Some("auto") => HeightRule::Auto,
                    _ => HeightRule::AtLeast,
                };
            }
            "w:tblHeader" => r.header = on_off(k),
            "w:cantSplit" => r.cant_split = on_off(k),
            "w:gridBefore" => r.grid_before = k.attr("w:val").and_then(u32_of).unwrap_or(0).min(63),
            "w:gridAfter" => r.grid_after = k.attr("w:val").and_then(u32_of).unwrap_or(0).min(63),
            "w:wBefore" => r.w_before = gap_width(k),
            "w:wAfter" => r.w_after = gap_width(k),
            _ => {}
        }
    }
    r
}

/// `w:wBefore`/`w:wAfter` in points: only a width in twips (`dxa`) is kept.
fn gap_width(k: &El) -> Option<f32> {
    match k.attr("w:type") {
        None | Some("dxa") => tw(k, "w:w").filter(|v| *v >= 0.0).map(|v| v.min(crate::units::MAX_LEN_PT)),
        _ => None,
    }
}

/// `w:tcPr`; returns the props and whether the cell is a legacy `hMerge` continuation.
pub fn tcpr(pc: &PropCtx, e: &El) -> (CellProps, bool) {
    let mut c = CellProps { span: 1, ..Default::default() };
    let mut hcont = false;
    for k in e.els() {
        match k.name.as_str() {
            "w:tcW" => match k.attr("w:type") {
                None | Some("dxa") => c.width = tw(k, "w:w").filter(|v| *v > 0.0),
                Some("pct") => {
                    let w = k.attr("w:w").unwrap_or("0");
                    c.width_pct = if let Some(p) = w.strip_suffix('%') { measure(p, 1.0) } else { measure(w, 50.0) }
                        .map(|v| v.clamp(0.0, 100.0))
                        .filter(|v| *v > 0.0);
                }
                _ => {}
            },
            "w:gridSpan" => c.span = k.attr("w:val").and_then(u32_of).unwrap_or(1).clamp(1, 63),
            "w:hMerge" => hcont = k.attr("w:val") != Some("restart"),
            "w:vMerge" => c.vmerge = if k.attr("w:val") == Some("restart") { VMerge::Restart } else { VMerge::Continue },
            "w:tcBorders" => {
                let (borders, sources) = pc.table_borders(k);
                c.borders = Some(borders);
                c.edit_color_sources(|s| s.borders = sources);
            }
            "w:shd" => {
                let (shading, source) = pc.shading(k);
                c.shading = shading;
                c.edit_color_sources(|s| s.shading = source);
            }
            "w:noWrap" => c.no_wrap = on_off(k),
            "w:hideMark" => c.hide_mark = on_off(k),
            "w:tcMar" => {
                let sides = margin_sides(k);
                if sides.iter().all(Option::is_some) {
                    c.margins = Some(sides.map(|side| side.unwrap_or(0.0)));
                } else {
                    c.partial_margins = Some(sides);
                }
            }
            "w:textDirection" => {
                c.text_direction = TextDirection::from_ooxml(k.attr("w:val").unwrap_or(""));
                c.text_direction_set = k.attr("w:val") == Some("lrTb");
            }
            "w:vAlign" => {
                c.valign = Some(match k.attr("w:val") {
                    Some("center") => VAlign::Center,
                    Some("bottom") => VAlign::Bottom,
                    _ => VAlign::Top,
                })
            }
            _ => {}
        }
    }
    (c, hcont)
}

/// A header/footer reference found in a `w:sectPr`: (is_footer, type, relationship id).
pub struct HfRef {
    pub footer: bool,
    pub kind: String,
    pub rid: String,
}

/// `w:sectPr` (header/footer references are returned for the caller to resolve).
pub fn sectpr(pc: &PropCtx, e: &El) -> (SectionProps, Vec<HfRef>) {
    let mut s = SectionProps::default();
    let mut refs = Vec::new();
    for k in e.els() {
        match k.name.as_str() {
            "w:headerReference" | "w:footerReference" => {
                if let Some(rid) = k.attr("r:id") {
                    refs.push(HfRef {
                        footer: k.name == "w:footerReference",
                        kind: k.attr("w:type").unwrap_or("default").to_string(),
                        rid: rid.to_string(),
                    });
                }
            }
            "w:type" => {
                s.start = match k.attr("w:val") {
                    Some("continuous") => SectionStart::Continuous,
                    Some("evenPage") => SectionStart::EvenPage,
                    Some("oddPage") => SectionStart::OddPage,
                    Some("nextColumn") => SectionStart::NextColumn,
                    _ => SectionStart::NextPage,
                }
            }
            "w:pgSz" => {
                if let Some(w) = tw(k, "w:w").filter(|v| *v >= 36.0) {
                    s.page_w = w;
                }
                if let Some(h) = tw(k, "w:h").filter(|v| *v >= 36.0) {
                    s.page_h = h;
                }
                s.landscape = match k.attr("w:orient") {
                    Some("landscape") => true,
                    Some(_) => false,
                    None => s.page_w > s.page_h,
                };
            }
            "w:pgMar" => {
                let m = |n: &str, d: f32| tw(k, n).map(f32::abs).unwrap_or(d).min(s.page_w.max(s.page_h));
                s.margin_top = m("w:top", s.margin_top);
                s.margin_bottom = m("w:bottom", s.margin_bottom);
                s.margin_left = m("w:left", s.margin_left);
                s.margin_right = m("w:right", s.margin_right);
                s.header = m("w:header", s.header);
                s.footer = m("w:footer", s.footer);
                s.gutter = m("w:gutter", s.gutter);
            }
            "w:cols" => {
                let mut c = Columns { count: k.attr("w:num").and_then(u32_of).unwrap_or(1).clamp(1, 45), ..Columns::default() };
                if let Some(sp) = tw(k, "w:space") {
                    c.space = sp.max(0.0);
                }
                c.separator = k.attr("w:sep").is_some_and(|v| !matches!(v, "0" | "false" | "off"));
                let equal = k.attr("w:equalWidth").is_none_or(|v| !matches!(v, "0" | "false" | "off"));
                if !equal {
                    c.widths = k
                        .children("w:col")
                        .take(45)
                        .map(|col| (tw(col, "w:w").unwrap_or(0.0).max(0.0), tw(col, "w:space").unwrap_or(0.0).max(0.0)))
                        .collect();
                    if !c.widths.is_empty() {
                        c.count = c.widths.len() as u32;
                    }
                }
                s.columns = c;
            }
            "w:footnotePr" => s.footnote_pr = note_pr(k, true),
            "w:endnotePr" => s.endnote_pr = note_pr(k, true),
            "w:formProt" => s.form_prot = Some(on_off(k)),
            "w:titlePg" => s.title_page = on_off(k),
            "w:bidi" => s.rtl = on_off(k),
            "w:textDirection" => {
                s.text_direction = craft_wordmodel::props::TextDirection::from_ooxml(k.attr("w:val").unwrap_or(""));
                s.text_direction_set = k.attr("w:val") == Some("lrTb");
            }
            "w:pgNumType" => {
                s.page_num_start = k.attr("w:start").and_then(u32_of);
                if let Some(f) = k.attr("w:fmt") {
                    s.page_num_format = NumFormat::from_ooxml(f);
                }
                s.chapter_style = k.attr("w:chapStyle").and_then(u32_of).filter(|v| *v <= u8::MAX as u32).map(|v| v as u8);
                s.chapter_sep = k.attr("w:chapSep").and_then(craft_wordmodel::section::ChapterSep::from_ooxml);
                s.page_num_set = s.page_num_start.is_none() && s.page_num_format == NumFormat::Decimal;
            }
            "w:paperSrc" => {
                let tray = |name| {
                    let value = k.attr(name)?.trim();
                    let digits = value.strip_prefix('+').unwrap_or(value);
                    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                        return None;
                    }
                    u32_of(digits).filter(|v| *v <= u16::MAX as u32).map(|v| v as u16)
                };
                s.paper_src_first = tray("w:first");
                s.paper_src_other = tray("w:other");
            }
            "w:noEndnote" => s.no_endnote = Some(on_off(k)),
            "w15:footnoteColumns" => {
                s.footnote_columns = k.attr("w:val").and_then(u32_of).filter(|v| (1..=45).contains(v));
            }
            "w:lnNumType" => {
                // Word leaves line numbering off unless `w:countBy` gives an interval above 0,
                // whatever `w:start`, `w:distance` and `w:restart` say (#6209, observed in Word).
                if let Some(count_by) = k.attr("w:countBy").and_then(u32_of).filter(|&v| v > 0) {
                    let mut l = LineNumbering { count_by: count_by.clamp(1, 100), ..LineNumbering::default() };
                    if let Some(v) = k.attr("w:start").and_then(int) {
                        l.start = (v.clamp(0, 32_767) + 1) as u32;
                    }
                    l.distance = tw(k, "w:distance").unwrap_or(0.0).max(0.0);
                    l.restart = match k.attr("w:restart") {
                        Some("newSection") => LineNumberRestart::Section,
                        Some("continuous") => LineNumberRestart::Continuous,
                        _ => LineNumberRestart::Page,
                    };
                    s.line_numbers = Some(l);
                }
            }
            "w:vAlign" => {
                s.valign = match k.attr("w:val") {
                    Some("center") => PageVAlign::Center,
                    Some("both") => PageVAlign::Justify,
                    Some("bottom") => PageVAlign::Bottom,
                    _ => PageVAlign::Top,
                }
            }
            "w:pgBorders" => {
                let (borders, sources) = pc.borders(k);
                s.page_borders = Some(borders);
                s.edit_page_border_sources(|s| *s = sources);
            }
            "w:docGrid" => {
                let mut g = DocGrid::default();
                if let Some(t) = k.attr("w:type").and_then(DocGridType::from_ooxml) {
                    g.kind = t;
                }
                if let Some(p) = tw(k, "w:linePitch").filter(|v| v.is_finite() && *v > 0.0) {
                    g.line_pitch = p.min(MAX_GRID_PITCH);
                }
                if let Some(c) = k.attr("w:charSpace").and_then(int) {
                    g.char_space = c.clamp(-(MAX_CHAR_SPACE as i64), MAX_CHAR_SPACE as i64) as i32;
                }
                s.doc_grid = Some(g);
            }
            _ => {}
        }
    }
    (s, refs)
}

/// `w:footnotePr` / `w:endnotePr` (ECMA-376 §17.11): placement, number format (only kept when
/// `fmt`: the document's goes to its own setting), start and restart. A start out of range is
/// clamped; unknown values are left unset.
pub fn note_pr(e: &El, fmt: bool) -> NoteProps {
    NoteProps {
        pos: e.child_val("w:pos").and_then(NotePos::from_ooxml),
        num_fmt: if fmt { e.child_val("w:numFmt").map(NumFormat::from_ooxml) } else { None },
        num_start: e.child_val("w:numStart").and_then(int).map(|v| v.clamp(1, craft_wordmodel::section::MAX_NOTE_START as i64) as u32),
        num_restart: e.child_val("w:numRestart").and_then(NoteRestart::from_ooxml),
    }
}

/// `w:tblpPr`: a floating table's anchors, offsets or alignments and distances from text.
fn table_float(e: &El) -> TableFloat {
    use craft_wordmodel::para::{Anchor, FloatAlign};
    let pt = |n: &str| e.attr(n).and_then(|v| measure(v, 20.0)).map(|v| v.clamp(-31_680.0, 31_680.0)).unwrap_or(0.0);
    let dist = |n: &str| pt(n).clamp(0.0, 1584.0);
    let rel = |n: &str, text: Anchor| match e.attr(n) {
        Some("page") => Anchor::Page,
        Some("margin") => Anchor::Margin,
        _ => text,
    };
    let align = |n: &str| e.attr(n).and_then(FloatAlign::from_ooxml);
    TableFloat {
        h_rel: rel("w:horzAnchor", Anchor::Column),
        v_rel: rel("w:vertAnchor", Anchor::Paragraph),
        x: pt("w:tblpX"),
        y: pt("w:tblpY"),
        h_align: align("w:tblpXSpec"),
        v_align: align("w:tblpYSpec"),
        dist: [dist("w:leftFromText"), dist("w:topFromText"), dist("w:rightFromText"), dist("w:bottomFromText")],
        overlap: true,
    }
}

/// `w:eastAsianLayout` (ISO/IEC 29500-1 §17.3.2.10). Attributes the schema doesn't allow (an id
/// out of `xsd:int`, an unknown bracket, an on/off that isn't one) are left unset.
fn east_asian_layout(e: &El) -> EastAsianLayout {
    let flag = |name: &str| {
        e.attr(name).and_then(|v| match v.trim() {
            "1" | "true" | "on" => Some(true),
            "0" | "false" | "off" => Some(false),
            _ => None,
        })
    };
    EastAsianLayout {
        id: e.attr("w:id").and_then(int).and_then(|v| i32::try_from(v).ok()),
        combine: flag("w:combine"),
        combine_brackets: e.attr("w:combineBrackets").and_then(|v| CombineBrackets::from_ooxml(v.trim())),
        vert: flag("w:vert"),
        vert_compress: flag("w:vertCompress"),
    }
}
