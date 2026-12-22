//! Property writers, in ECMA-376 schema element order.

use craft_wordmodel::Rgb;
use craft_wordmodel::props::{
    Align, BlockColorSources, Border, BorderColorSources, BorderStyle, Borders, CellProps, CharProps, ColorSource, EastAsianLayout, HeightRule,
    Highlight, Kashida, LineSpacing, ParaProps, RowProps, SHADING_PATTERNS, ShadingSource, TabAlign, TabLeader, TableFloat, TableLook, TableProps,
    TextColor, ThemeFont, ThemeRef, VAlign, VMerge, VertAlign,
};

use crate::read::PropCtx;
use crate::units::{n, twips};
use crate::xml::{El, W};

thread_local! {
    /// The theme of the document being saved, as the reader takes it: what the theme fonts and
    /// colours written give once the file is read again ([`latin_slot`], [`held`]).
    static SAVED_THEME: std::cell::RefCell<PropCtx> = std::cell::RefCell::new(PropCtx::default());
}

/// Holds the document's theme while a package is written; restores the previous one on drop (a
/// nested write, as for an embedded document, gets its own).
pub(crate) struct ThemeGuard(PropCtx);

impl ThemeGuard {
    pub(crate) fn set(settings: &craft_wordmodel::Settings) -> ThemeGuard {
        let theme = PropCtx {
            major_font: settings.major_font.clone(),
            minor_font: settings.minor_font.clone(),
            theme_colors: settings.theme_colors.clone(),
            color_map: settings.theme_color_map,
            ..PropCtx::default()
        };
        ThemeGuard(SAVED_THEME.with(|t| t.replace(theme)))
    }
}

impl Drop for ThemeGuard {
    fn drop(&mut self) {
        let prev = std::mem::take(&mut self.0);
        SAVED_THEME.with(|t| *t.borrow_mut() = prev);
    }
}

thread_local! {
    /// Whether theme colour references are written (`w:themeColor`…): off while a package is
    /// written for a format without them (Word 2003 XML), which then gets the colours shown.
    static THEME_COLORS: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

/// Writes colours as they are shown, without their theme colours, while held; restores the
/// previous setting on drop.
pub(crate) struct ShownColorsGuard(bool);

impl ShownColorsGuard {
    pub(crate) fn set() -> ShownColorsGuard {
        ShownColorsGuard(THEME_COLORS.with(|t| t.replace(false)))
    }
}

impl Drop for ShownColorsGuard {
    fn drop(&mut self) {
        let prev = self.0;
        THEME_COLORS.with(|t| t.set(prev));
    }
}

/// Whether theme colour references are written ([`ShownColorsGuard`]).
fn themes_written() -> bool {
    THEME_COLORS.with(std::cell::Cell::get)
}

/// `source`, when theme colours are written, it still stands for its colour, now `now`
/// ([`craft_wordmodel::props::held`]), and its theme colour gives that colour in the theme being
/// saved. Otherwise (the colour was changed, or the theme was, or the content comes from a
/// document with another theme) it is left out, so the file keeps the colour shown.
pub(crate) fn held(source: Option<&ColorSource>, now: Option<TextColor>) -> Option<&ColorSource> {
    let s = craft_wordmodel::props::held(source, now).filter(|_| themes_written())?;
    let given = SAVED_THEME.with_borrow(|t| s.theme.resolve(&t.theme_colors, t.color_map.as_ref()));
    (given.map(TextColor::Rgb) == now).then_some(s)
}

/// [`held`] for a shading: the attributes of its `w:shd` as its record gives them (the pattern,
/// both colours and their theme colours, a colour the pattern doesn't show included), while the
/// reader takes them for the shading `now` in the theme being saved ([`PropCtx::shd_fill`]).
fn held_shading(source: Option<&ShadingSource>, now: Option<Rgb>) -> Option<Vec<(&'static str, String)>> {
    let s = craft_wordmodel::props::held_shading(source, now).filter(|_| themes_written())?;
    let pattern = s.pattern.as_deref().filter(|p| SHADING_PATTERNS.contains(p)).unwrap_or("clear");
    let mut a = vec![("w:val", pattern.to_string())];
    if let Some(c) = s.color {
        a.push(("w:color", hex_color(c)));
    }
    if let Some(r) = &s.color_theme {
        theme_attrs(&mut a, r, THEME_COLOR);
    }
    if let Some(f) = s.fill {
        a.push(("w:fill", hex_color(f)));
    }
    if let Some(r) = &s.fill_theme {
        theme_attrs(&mut a, r, THEME_FILL);
    }
    let shd = El { name: "w:shd".into(), attrs: a.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(), ..El::default() };
    SAVED_THEME.with_borrow(|t| t.shd_fill(&shd) == now).then_some(a)
}

/// A Latin theme slot worth writing: it names `font` in the theme being saved. Otherwise (the
/// font was changed, or the theme was, or no theme is known) it is left out, so Word shows
/// `font` as WordCraft does.
fn latin_slot(slot: Option<ThemeFont>, font: Option<&String>) -> Option<&'static str> {
    let (slot, font) = (slot?, font?);
    let names = |theme: &PropCtx| {
        let named = if slot.is_major() { &theme.major_font } else { &theme.minor_font };
        !named.is_empty() && named.eq_ignore_ascii_case(font)
    };
    SAVED_THEME.with_borrow(names).then_some(slot.as_str())
}

/// The attributes of a colour's theme colour (`w:themeColor`, `w:themeTint`, `w:themeShade`).
const THEME_COLOR: [&str; 3] = ["w:themeColor", "w:themeTint", "w:themeShade"];
/// The attributes of a shading's fill's theme colour.
const THEME_FILL: [&str; 3] = ["w:themeFill", "w:themeFillTint", "w:themeFillShade"];

/// `auto`, or the colour in hex (`ST_HexColor`).
fn hex_color(c: TextColor) -> String {
    match c {
        TextColor::Auto => "auto".into(),
        TextColor::Rgb(rgb) => rgb.hex(),
    }
}

/// A theme colour's attributes, named by `names` (the colour, its tint, its shade): the tint and
/// the shade as the two hex digits of `ST_UcharHexNumber`.
fn theme_attrs(a: &mut Vec<(&'static str, String)>, r: &ThemeRef, [color, tint, shade]: [&'static str; 3]) {
    a.push((color, r.color.ooxml().to_string()));
    if let Some(t) = r.tint {
        a.push((tint, format!("{t:02X}")));
    }
    if let Some(s) = r.shade {
        a.push((shade, format!("{s:02X}")));
    }
}

/// A colour as its theme colour record gives it: the fixed colour it stores (in `value`, when it
/// stores one), then the theme colour.
fn source_attrs(a: &mut Vec<(&'static str, String)>, s: &ColorSource, value: &'static str) {
    if let Some(v) = s.value {
        a.push((value, hex_color(v)));
    }
    theme_attrs(a, &s.theme, THEME_COLOR);
}

fn refs<'a>(a: &'a [(&'static str, String)]) -> Vec<(&'static str, &'a str)> {
    a.iter().map(|(k, v)| (*k, v.as_str())).collect()
}

/// `w:shd` for a shading shown as `shown`: as its theme colour record `source` gives it while the
/// file then shows the same ([`held_shading`]), else a clear pattern over the fill. A record that
/// holds sets the shading even where theme colours aren't written (Word 2003 XML): one that
/// paints nothing is then a clear pattern over an automatic fill, which still replaces the
/// inherited shading, and a `nil` one stays `nil`, which doesn't on a run or a paragraph.
pub(crate) fn shading(w: &mut W, shown: Option<Rgb>, source: Option<&ShadingSource>) {
    let nothing = craft_wordmodel::props::held_shading(source, shown).map(|s| if s.is_nil() { "nil" } else { "clear" });
    match held_shading(source, shown) {
        Some(a) => w.empty("w:shd", &refs(&a)),
        None => match (shown, nothing) {
            (Some(fill), _) => w.empty("w:shd", &[("w:val", "clear"), ("w:color", "auto"), ("w:fill", &fill.hex())]),
            (None, Some(pattern)) => w.empty("w:shd", &[("w:val", pattern), ("w:color", "auto"), ("w:fill", "auto")]),
            (None, None) => {}
        },
    }
}

/// `w:background`'s colour attributes: as its theme colour record `source` gives them, when it
/// holds, else the colour (`CT_Background`, §17.2.1).
pub(crate) fn background_attrs(color: Option<Rgb>, source: Option<&ColorSource>) -> Vec<(&'static str, String)> {
    let mut a = Vec::new();
    match source {
        Some(s) => source_attrs(&mut a, s, "w:color"),
        None => a.extend(color.map(|c| ("w:color", c.hex()))),
    }
    a
}

/// `holder`'s shading record.
fn block_shading(holder: &Option<Box<BlockColorSources>>) -> Option<&ShadingSource> {
    holder.as_deref().and_then(|s| s.shading.as_ref())
}

/// `holder`'s borders' records.
fn block_borders(holder: &Option<Box<BlockColorSources>>) -> Option<&BorderColorSources> {
    holder.as_deref().map(|s| &s.borders)
}

fn toggle(w: &mut W, name: &str, v: Option<bool>) {
    match v {
        Some(true) => w.empty(name, &[]),
        Some(false) => w.val(name, "0"),
        None => {}
    }
}

fn round(v: f32) -> i64 {
    let v = craft_wordmodel::geom::finite(v);
    v.round().clamp(-1e9, 1e9) as i64
}

/// `w:rFonts`: the named fonts, then the theme slots still worth writing.
fn rfonts(w: &mut W, c: &CharProps) {
    let mut fonts: Vec<(&str, &str)> = Vec::new();
    if let Some(f) = &c.font {
        fonts.extend([("w:ascii", f.as_str()), ("w:hAnsi", f.as_str())]);
    }
    if let Some(ea) = &c.font_ea {
        fonts.push(("w:eastAsia", ea));
    }
    if let Some(cs) = &c.font_cs {
        fonts.push(("w:cs", cs));
    }
    if let Some(t) = latin_slot(c.font_ascii_theme, c.font.as_ref()) {
        fonts.push(("w:asciiTheme", t));
    }
    if let Some(t) = latin_slot(c.font_hansi_theme, c.font.as_ref()) {
        fonts.push(("w:hAnsiTheme", t));
    }
    if let Some(t) = c.font_ea_theme {
        fonts.push(("w:eastAsiaTheme", t.as_str()));
    }
    if let Some(t) = c.font_cs_theme {
        fonts.push(("w:cstheme", t.as_str()));
    }
    if !fonts.is_empty() {
        w.empty("w:rFonts", &fonts);
    }
}

/// `w:rPr` content (without the wrapper). Link and revision marks are not run properties.
pub fn rpr_inner(w: &mut W, c: &CharProps) {
    if let Some(s) = &c.style {
        w.val("w:rStyle", s);
    }
    // Emit only explicit properties so absent values keep inheriting from the style chain.
    rfonts(w, c);
    toggle(w, "w:b", c.bold);
    toggle(w, "w:bCs", c.bold_cs);
    toggle(w, "w:i", c.italic);
    toggle(w, "w:iCs", c.italic_cs);
    toggle(w, "w:caps", c.caps);
    toggle(w, "w:smallCaps", c.small_caps);
    toggle(w, "w:strike", c.strike);
    toggle(w, "w:dstrike", c.double_strike);
    toggle(w, "w:outline", c.outline);
    toggle(w, "w:shadow", c.shadow);
    toggle(w, "w:emboss", c.emboss);
    toggle(w, "w:imprint", c.engrave);
    toggle(w, "w:noProof", c.no_proof);
    toggle(w, "w:snapToGrid", c.snap_to_grid);
    toggle(w, "w:vanish", c.hidden);
    toggle(w, "w:webHidden", c.web_hidden);
    let sources = c.color_sources.as_deref();
    match (c.color, held(sources.and_then(|s| s.color.as_ref()), c.color)) {
        (shown, Some(s)) => {
            // `w:val` is required (`CT_Color`): a reference read without one stores the colour
            // it is shown in.
            let stored = ColorSource { value: s.value.or(Some(shown.unwrap_or(TextColor::Auto))), ..*s };
            let mut a = Vec::new();
            source_attrs(&mut a, &stored, "w:val");
            w.empty("w:color", &refs(&a));
        }
        (Some(TextColor::Auto), None) => w.val("w:color", "auto"),
        (Some(TextColor::Rgb(rgb)), None) => w.val("w:color", &rgb.hex()),
        (None, None) => {}
    }
    if let Some(s) = c.spacing {
        w.val("w:spacing", &twips(s.clamp(-1584.0, 1584.0)));
    }
    if let Some(s) = c.scale {
        w.val("w:w", &n(round(s.clamp(1.0, 600.0))));
    }
    if let Some(k) = c.kern {
        w.val("w:kern", &n(craft_wordmodel::geom::to_half_points(k.clamp(0.0, 1638.0))));
    }
    if let Some(p) = c.position {
        w.val("w:position", &n(craft_wordmodel::geom::to_half_points(p.clamp(-1584.0, 1584.0))));
    }
    let half = |s: f32| n(craft_wordmodel::geom::to_half_points(s.clamp(1.0, 1638.0)).max(2));
    if let Some(s) = c.size {
        w.val("w:sz", &half(s));
    }
    if let Some(s) = c.size_cs {
        w.val("w:szCs", &half(s));
    }
    if let Some(h) = c.highlight {
        w.val("w:highlight", if h == Highlight::None { "none" } else { h.ooxml() });
    }
    let underline_source = held(sources.and_then(|s| s.underline.as_ref()), c.underline_color.map(TextColor::Rgb));
    match (c.underline, c.underline_color, underline_source) {
        // In its theme colour (a colour-only one too, as read).
        (u, _, Some(s)) => {
            let mut a: Vec<(&str, String)> = u.map(|u| ("w:val", u.ooxml().to_string())).into_iter().collect();
            source_attrs(&mut a, s, "w:color");
            w.empty("w:u", &refs(&a));
        }
        (Some(u), Some(col), None) => w.empty("w:u", &[("w:val", u.ooxml()), ("w:color", &col.hex())]),
        (Some(u), None, None) => w.val("w:u", u.ooxml()),
        // A colour-only w:u, as read: keep it without inventing an underline
        (None, Some(col), None) => w.empty("w:u", &[("w:color", &col.hex())]),
        (None, None, None) => {}
    }
    if let Some(b) = &c.border {
        border_el(w, "w:bdr", b, sources.and_then(|s| s.border.as_ref()));
    }
    shading(w, c.shading, sources.and_then(|s| s.shading.as_ref()));
    if let Some(v) = c.vert_align {
        w.val(
            "w:vertAlign",
            match v {
                VertAlign::Baseline => "baseline",
                VertAlign::Superscript => "superscript",
                VertAlign::Subscript => "subscript",
            },
        );
    }
    toggle(w, "w:rtl", c.rtl);
    toggle(w, "w:cs", c.cs);
    // Emphasis mark (§17.3.2.12), after `w:cs` and before `w:lang`.
    if let Some(m) = c.emphasis {
        w.val("w:em", m.ooxml());
    }
    let mut lang_attrs: Vec<(&str, &str)> = Vec::with_capacity(3);
    if let Some(l) = &c.lang {
        lang_attrs.push(("w:val", l));
    }
    if let Some(ea) = &c.lang_ea {
        lang_attrs.push(("w:eastAsia", ea));
    }
    if let Some(b) = &c.lang_bidi {
        lang_attrs.push(("w:bidi", b));
    }
    if !lang_attrs.is_empty() {
        w.empty("w:lang", &lang_attrs);
    }
    // After w:lang (CT_RPr's sequence).
    if let Some(l) = &c.east_asian_layout {
        east_asian_layout(w, l);
    }
    if let Some(fx) = &c.text_effects {
        super::wordart::rpr_effects(w, fx);
    }
    if let Some(l) = c.ligatures {
        w.empty("w14:ligatures", &[("w14:val", &l.ooxml())]);
    }
}

/// `w:eastAsianLayout` with the attributes that are set (ISO/IEC 29500-1 §17.3.2.10).
fn east_asian_layout(w: &mut W, l: &EastAsianLayout) {
    let on = |v: bool| if v { "1" } else { "0" };
    let id = l.id.map(|v| v.to_string());
    let mut a: Vec<(&str, &str)> = Vec::new();
    if let Some(id) = &id {
        a.push(("w:id", id));
    }
    if let Some(v) = l.combine {
        a.push(("w:combine", on(v)));
    }
    if let Some(b) = l.combine_brackets {
        a.push(("w:combineBrackets", b.ooxml()));
    }
    if let Some(v) = l.vert {
        a.push(("w:vert", on(v)));
    }
    if let Some(v) = l.vert_compress {
        a.push(("w:vertCompress", on(v)));
    }
    w.empty("w:eastAsianLayout", &a);
}

/// Does `c` produce any `w:rPr` content (besides a tracked change)?
pub fn has_rpr(c: &CharProps) -> bool {
    !c.formatting().is_empty()
}

/// Attributes of a tracked change element: `w:id`, `w:author`, `w:date`.
pub type ChangeAttrs = Vec<(&'static str, String)>;

/// Open a tracked change element (`w:rPrChange`, `w:pPrChange`, `w:tblPrChange`…).
pub fn open_change(w: &mut W, tag: &str, a: &ChangeAttrs) {
    let refs: Vec<(&str, &str)> = a.iter().map(|(k, v)| (*k, v.as_str())).collect();
    w.open(tag, &refs);
}

/// [`open_change`] for an empty element.
pub fn empty_change(w: &mut W, tag: &str, a: &ChangeAttrs) {
    let refs: Vec<(&str, &str)> = a.iter().map(|(k, v)| (*k, v.as_str())).collect();
    w.empty(tag, &refs);
}

/// A tracked change element holding the properties before the change: `<tag attrs><inner>…</inner></tag>`.
fn change_el(w: &mut W, tag: &str, inner: &str, a: &ChangeAttrs, body: impl FnOnce(&mut W)) {
    open_change(w, tag, a);
    w.open(inner, &[]);
    body(w);
    w.close(inner);
    w.close(tag);
}

pub fn rpr(w: &mut W, c: &CharProps) {
    if has_rpr(c) {
        w.open("w:rPr", &[]);
        rpr_inner(w, c);
        w.close("w:rPr");
    }
}

pub fn align_val(a: Align) -> &'static str {
    match a {
        Align::Left => "left",
        Align::Center => "center",
        Align::Right => "right",
        Align::Justify => "both",
        Align::Distribute => "distribute",
    }
}

/// `w:jc` for a paragraph, including the kashida length of a justified one.
pub fn jc_val(a: Align, kashida: Option<Kashida>) -> &'static str {
    if a == Align::Justify { kashida.unwrap_or(Kashida::None).jc() } else { align_val(a) }
}

/// A tab stop's or positional tab's `w:leader` value.
pub fn tab_leader(l: TabLeader) -> &'static str {
    match l {
        TabLeader::None => "none",
        TabLeader::Dot => "dot",
        TabLeader::Hyphen => "hyphen",
        TabLeader::Underscore => "underscore",
        TabLeader::MiddleDot => "middleDot",
    }
}

/// One border; its colour in the theme colour `source` records while the border still has the
/// colour it was shown in.
fn border_el(w: &mut W, name: &str, b: &Border, source: Option<&ColorSource>) {
    let sz = n(round(b.width.clamp(0.0, 12.0) * 8.0));
    let space = n(round(b.space.clamp(0.0, 31.0)));
    let style = if b.style == BorderStyle::None { "nil" } else { b.style.ooxml() };
    let mut a: Vec<(&str, String)> = vec![("w:val", style.to_string()), ("w:sz", sz), ("w:space", space)];
    match held(source, b.color.map(TextColor::Rgb)) {
        Some(s) => source_attrs(&mut a, s, "w:color"),
        None => a.push(("w:color", b.color.map(|c| c.hex()).unwrap_or_else(|| "auto".into()))),
    }
    w.empty(name, &refs(&a));
}

/// Borders element. `inner` names the between/insideH element (`w:between` for paragraphs,
/// `w:insideH` for tables/cells; `None` for page borders). `sources` are the theme colours of
/// the sides ([`border_el`]).
pub fn borders(w: &mut W, tag: &str, b: &Borders, inner: Option<&str>, extra: &[(&str, &str)], sources: Option<&BorderColorSources>) {
    let side = |f: fn(&BorderColorSources) -> &Option<ColorSource>| sources.and_then(|s| f(s).as_ref());
    w.open(tag, extra);
    if let Some(x) = &b.top {
        border_el(w, "w:top", x, side(|s| &s.top));
    }
    if let Some(x) = &b.left {
        border_el(w, "w:left", x, side(|s| &s.left));
    }
    if let Some(x) = &b.bottom {
        border_el(w, "w:bottom", x, side(|s| &s.bottom));
    }
    if let Some(x) = &b.right {
        border_el(w, "w:right", x, side(|s| &s.right));
    }
    if let Some(name) = inner {
        if let Some(x) = &b.between {
            border_el(w, name, x, side(|s| &s.between));
        }
        if name == "w:insideH"
            && let Some(x) = &b.inside_v
        {
            border_el(w, "w:insideV", x, side(|s| &s.inside_v));
        }
    }
    w.close(tag);
}

/// `w:pPr` content except the paragraph mark `w:rPr` and `w:sectPr`, which the caller appends.
/// `w:pPr` content (without the wrapper); `num_change` are the attributes of a tracked list
/// numbering change (`w:numberingChange`, written in `w:numPr`).
pub fn ppr_inner(w: &mut W, p: &ParaProps, framed: bool, num_change: Option<&ChangeAttrs>) {
    if let Some(s) = &p.style {
        w.val("w:pStyle", s);
    }
    toggle(w, "w:keepNext", p.keep_next);
    toggle(w, "w:keepLines", p.keep_lines);
    toggle(w, "w:pageBreakBefore", p.page_break_before);
    write_frame(w, p, framed);
    toggle(w, "w:widowControl", p.widow_control);
    if p.numbering.is_some() || num_change.is_some() {
        w.open("w:numPr", &[]);
        if let Some(nr) = p.numbering {
            w.val("w:ilvl", &n(nr.level.min(8) as i64));
            w.val("w:numId", &n(nr.num as i64));
        }
        if let Some(a) = num_change {
            let refs: Vec<(&str, &str)> = a.iter().map(|(k, v)| (*k, v.as_str())).collect();
            w.empty("w:numberingChange", &refs);
        }
        w.close("w:numPr");
    }
    toggle(w, "w:suppressLineNumbers", p.suppress_line_numbers);
    if let Some(b) = &p.borders {
        borders(w, "w:pBdr", b, Some("w:between"), &[], block_borders(&p.color_sources));
    }
    // An automatic fill, unless a theme colour record that counts gives it as read.
    let source = p.held_color_sources().shading;
    if p.shading_auto && p.shading.is_none() && source.is_none() {
        w.empty("w:shd", &[("w:val", "clear"), ("w:color", "auto"), ("w:fill", "auto")]);
    } else {
        shading(w, p.shading, source.as_ref());
    }
    write_tabs(w, p);
    write_text_flow(w, p);
    write_spacing(w, p);
    write_indentation(w, p);
    toggle(w, "w:contextualSpacing", p.contextual_spacing);
    toggle(w, "w:mirrorIndents", p.mirror_indents);
    if let Some(a) = p.align {
        w.val("w:jc", jc_val(a, p.kashida));
    }
    if let Some(direction) = p.text_direction {
        w.val("w:textDirection", direction.ooxml());
    }
    if let Some(t) = p.text_alignment {
        w.val("w:textAlignment", t.ooxml());
    }
    if let Some(l) = p.outline_level {
        w.val("w:outlineLvl", &n(l.min(9) as i64));
    }
}

fn write_frame(w: &mut W, p: &ParaProps, framed: bool) {
    if framed && let Some(lines) = p.drop_cap.filter(|l| *l > 0) {
        // ECMA-376 §17.3.1.11: the drop cap's frame — dropped or in the margin, the lines it
        // spans and its distance from the text (`w:hSpace`, twips).
        let kind = if p.drop_cap_margin == Some(true) { "margin" } else { "drop" };
        let lines = n(lines.min(10) as i64);
        let space = p.drop_cap_distance.filter(|d| d.is_finite() && *d > 0.0).map(|d| twips(d.min(craft_wordmodel::resolve::MAX_DROP_CAP_DISTANCE)));
        let mut a: Vec<(&str, &str)> = vec![("w:dropCap", kind), ("w:lines", &lines)];
        if let Some(h) = &space {
            a.push(("w:hSpace", h));
        }
        a.extend([("w:wrap", "around"), ("w:vAnchor", "text"), ("w:hAnchor", "text")]);
        w.empty("w:framePr", &a);
    } else if let Some(f) = &p.frame {
        let (fw, fh, fx, fy) = (f.w.map(twips), f.h.map(twips), twips(f.x), twips(f.y));
        let (hs, vs) = (twips(f.h_space), twips(f.v_space));
        let mut a: Vec<(&str, &str)> = Vec::new();
        if let Some(v) = &fw {
            a.push(("w:w", v));
        }
        if let Some(v) = &fh {
            a.push(("w:h", v));
            a.push(("w:hRule", if f.h_exact { "exact" } else { "atLeast" }));
        }
        if f.h_space > 0.0 {
            a.push(("w:hSpace", &hs));
        }
        if f.v_space > 0.0 {
            a.push(("w:vSpace", &vs));
        }
        a.push(("w:wrap", &f.wrap));
        if let Some(anchor_lock) = f.anchor_lock {
            a.push(("w:anchorLock", if anchor_lock { "1" } else { "0" }));
        }
        a.push(("w:vAnchor", &f.v_anchor));
        a.push(("w:hAnchor", &f.h_anchor));
        match &f.x_align {
            Some(x) => a.push(("w:xAlign", x)),
            None => a.push(("w:x", &fx)),
        }
        match &f.y_align {
            Some(y) => a.push(("w:yAlign", y)),
            None => a.push(("w:y", &fy)),
        }
        w.empty("w:framePr", &a);
    }
}

fn write_tabs(w: &mut W, p: &ParaProps) {
    if let Some(tabs) = &p.tabs
        && !tabs.is_empty()
    {
        w.open("w:tabs", &[]);
        for t in tabs.iter().take(64) {
            let val = match t.align {
                TabAlign::Left => "left",
                TabAlign::Center => "center",
                TabAlign::Right => "right",
                TabAlign::Decimal => "decimal",
                TabAlign::Bar => "bar",
                TabAlign::Clear => "clear",
            };
            let pos = twips(t.pos);
            match t.leader {
                TabLeader::None => w.empty("w:tab", &[("w:val", val), ("w:pos", &pos)]),
                l => w.empty("w:tab", &[("w:val", val), ("w:leader", tab_leader(l)), ("w:pos", &pos)]),
            }
        }
        w.close("w:tabs");
    }
}

fn write_text_flow(w: &mut W, p: &ParaProps) {
    toggle(w, "w:suppressAutoHyphens", p.suppress_hyphens);
    toggle(w, "w:kinsoku", p.kinsoku);
    toggle(w, "w:wordWrap", p.word_wrap);
    toggle(w, "w:overflowPunct", p.overflow_punct);
    toggle(w, "w:topLinePunct", p.top_line_punct);
    toggle(w, "w:autoSpaceDE", p.auto_space_de);
    toggle(w, "w:autoSpaceDN", p.auto_space_dn);
    toggle(w, "w:bidi", p.bidi);
    toggle(w, "w:adjustRightInd", p.adjust_right_indent);
    toggle(w, "w:snapToGrid", p.snap_to_grid);
}

fn write_spacing(w: &mut W, p: &ParaProps) {
    if p.space_before.is_some()
        || p.space_after.is_some()
        || p.line_spacing.is_some()
        || p.space_before_auto.is_some()
        || p.space_after_auto.is_some()
    {
        let before = p.space_before.map(|v| twips(v.max(0.0)));
        let after = p.space_after.map(|v| twips(v.max(0.0)));
        let line = p.line_spacing.map(|l| match l {
            LineSpacing::Multiple(m) => (n(round(m.clamp(0.06, 132.0) * 240.0)), "auto"),
            LineSpacing::AtLeast(v) => (twips(v.abs()), "atLeast"),
            LineSpacing::Exactly(v) => (twips(v.abs()), "exact"),
        });
        let mut a: Vec<(&str, &str)> = Vec::new();
        if let Some(b) = &before {
            a.push(("w:before", b));
        }
        if let Some(on) = p.space_before_auto {
            a.push(("w:beforeAutospacing", if on { "1" } else { "0" }));
        }
        if let Some(x) = &after {
            a.push(("w:after", x));
        }
        if let Some(on) = p.space_after_auto {
            a.push(("w:afterAutospacing", if on { "1" } else { "0" }));
        }
        if let Some((l, r)) = &line {
            a.push(("w:line", l));
            a.push(("w:lineRule", r));
        }
        w.empty("w:spacing", &a);
    }
}

fn write_indentation(w: &mut W, p: &ParaProps) {
    let chars = [p.indent_left_chars, p.indent_right_chars, p.indent_first_chars];
    if p.indent_left.is_some() || p.indent_right.is_some() || p.indent_first.is_some() || chars.iter().any(Option::is_some) {
        let l = p.indent_left.map(twips);
        let r = p.indent_right.map(twips);
        let f = p.indent_first.map(|v| (v < 0.0, twips(v.abs())));
        // Character units in hundredths of a character.
        let hundredths = |v: f32| ((v.clamp(-1584.0, 1584.0) * 100.0).round() as i64).to_string();
        let [lc, rc, fc] = chars.map(|c| c.map(|v| (v < 0.0, hundredths(v.abs()), hundredths(v))));
        let mut a: Vec<(&str, &str)> = Vec::new();
        if let Some((_, _, v)) = &lc {
            a.push(("w:leftChars", v));
        }
        if let Some(l) = &l {
            a.push(("w:left", l));
        }
        if let Some((_, _, v)) = &rc {
            a.push(("w:rightChars", v));
        }
        if let Some(r) = &r {
            a.push(("w:right", r));
        }
        if let Some((hang, v, _)) = &fc {
            a.push((if *hang { "w:hangingChars" } else { "w:firstLineChars" }, v));
        }
        if let Some((hang, v)) = &f {
            a.push((if *hang { "w:hanging" } else { "w:firstLine" }, v));
        }
        w.empty("w:ind", &a);
    }
}

pub fn margins(w: &mut W, tag: &str, m: &[f32; 4]) {
    margin_sides(w, tag, &m.map(Some));
}

fn margin_sides(w: &mut W, tag: &str, m: &[Option<f32>; 4]) {
    w.open(tag, &[]);
    for (name, value) in ["w:top", "w:left", "w:bottom", "w:right"].iter().zip(m.iter()) {
        if let Some(v) = value {
            w.empty(name, &[("w:w", &twips(v.clamp(0.0, 1584.0))), ("w:type", "dxa")]);
        }
    }
    w.close(tag);
}

pub fn look_attrs(l: &TableLook) -> Vec<(&'static str, String)> {
    let mut bits = 0u32;
    if l.header_row {
        bits |= 0x0020;
    }
    if l.total_row {
        bits |= 0x0040;
    }
    if l.first_column {
        bits |= 0x0080;
    }
    if l.last_column {
        bits |= 0x0100;
    }
    if !l.banded_rows {
        bits |= 0x0200;
    }
    if !l.banded_columns {
        bits |= 0x0400;
    }
    let b = |v: bool| if v { "1".to_string() } else { "0".to_string() };
    vec![
        ("w:val", format!("{bits:04X}")),
        ("w:firstRow", b(l.header_row)),
        ("w:lastRow", b(l.total_row)),
        ("w:firstColumn", b(l.first_column)),
        ("w:lastColumn", b(l.last_column)),
        ("w:noHBand", b(!l.banded_rows)),
        ("w:noVBand", b(!l.banded_columns)),
    ]
}

/// `w:tblPr`, with the properties before a tracked change last when `change` gives its attributes.
pub fn tblpr(w: &mut W, t: &TableProps, change: Option<&ChangeAttrs>) {
    w.open("w:tblPr", &[]);
    tblpr_inner(w, t);
    if let (Some(a), Some(ch)) = (change, &t.fmt_change) {
        change_el(w, "w:tblPrChange", "w:tblPr", a, |w| tblpr_inner(w, &ch.old));
    }
    w.close("w:tblPr");
}

fn tblpr_inner(w: &mut W, t: &TableProps) {
    if let Some(s) = &t.style {
        w.val("w:tblStyle", s);
    }
    if let Some(f) = &t.float {
        table_float(w, f);
    }
    if t.bidi_visual {
        w.empty("w:bidiVisual", &[]);
    }
    if let Some(p) = t.width_pct {
        w.empty("w:tblW", &[("w:w", &n(round(p.clamp(0.0, 1000.0) * 50.0))), ("w:type", "pct")]);
    } else if let Some(v) = t.width {
        w.empty("w:tblW", &[("w:w", &twips(v.max(0.0))), ("w:type", "dxa")]);
    } else {
        w.empty("w:tblW", &[("w:w", "0"), ("w:type", "auto")]);
    }
    if let Some(a) = t.align {
        w.val("w:jc", align_val(if a == Align::Justify || a == Align::Distribute { Align::Left } else { a }));
    }
    if let Some(i) = t.indent {
        w.empty("w:tblInd", &[("w:w", &twips(i)), ("w:type", "dxa")]);
    }
    if let Some(b) = &t.borders {
        borders(w, "w:tblBorders", b, Some("w:insideH"), &[], block_borders(&t.color_sources));
    }
    shading(w, t.shading, block_shading(&t.color_sources));
    if t.fixed {
        w.empty("w:tblLayout", &[("w:type", "fixed")]);
    }
    if let Some(m) = &t.cell_margins {
        margins(w, "w:tblCellMar", m);
    }
    let look = look_attrs(&t.look);
    let refs: Vec<(&str, &str)> = look.iter().map(|(k, v)| (*k, v.as_str())).collect();
    w.empty("w:tblLook", &refs);
    if let Some(c) = &t.caption {
        w.val("w:tblCaption", c);
    }
    if let Some(d) = &t.description {
        w.val("w:tblDescription", d);
    }
}

/// Track-change attributes prepared by the story writer for one row or cell.
pub struct TableChanges {
    pub ins: Option<ChangeAttrs>,
    pub del: Option<ChangeAttrs>,
    pub format: Option<ChangeAttrs>,
    pub exception: Option<ChangeAttrs>,
}

impl TableChanges {
    fn write_structure(&self, w: &mut W, ins: &str, del: &str) {
        if let Some(a) = &self.ins {
            empty_change(w, ins, a);
        }
        if let Some(a) = &self.del {
            empty_change(w, del, a);
        }
    }
}

/// `w:trPr` (when the row has any), with a tracked change last as for [`tblpr`].
pub fn trpr(w: &mut W, r: &RowProps, changes: &TableChanges) {
    if let Some(x) = &r.exceptions {
        w.open("w:tblPrEx", &[]);
        tblprex_inner(w, x);
        if let (Some(a), Some(ch)) = (&changes.exception, &x.fmt_change) {
            change_el(w, "w:tblPrExChange", "w:tblPrEx", a, |w| tblprex_inner(w, &ch.old));
        }
        w.close("w:tblPrEx");
    }
    let change = changes.format.as_ref().zip(r.fmt_change.as_ref());
    let gaps = r.grid_before > 0 || r.grid_after > 0 || r.w_before.is_some() || r.w_after.is_some();
    if r.height.is_none() && !r.header && !r.cant_split && !gaps && change.is_none() && changes.ins.is_none() && changes.del.is_none() {
        return;
    }
    w.open("w:trPr", &[]);
    trpr_inner(w, r);
    changes.write_structure(w, "w:ins", "w:del");
    if let Some((a, ch)) = change {
        change_el(w, "w:trPrChange", "w:trPr", a, |w| trpr_inner(w, &ch.old));
    }
    w.close("w:trPr");
}

/// `w:tblPrEx`: only the properties the row overrides (it takes no style, float or look).
fn tblprex_inner(w: &mut W, t: &TableProps) {
    if let Some(p) = t.width_pct {
        w.empty("w:tblW", &[("w:w", &n(round(p.clamp(0.0, 1000.0) * 50.0))), ("w:type", "pct")]);
    } else if let Some(v) = t.width {
        w.empty("w:tblW", &[("w:w", &twips(v.max(0.0))), ("w:type", "dxa")]);
    }
    if let Some(a) = t.align {
        w.val("w:jc", align_val(if a == Align::Justify || a == Align::Distribute { Align::Left } else { a }));
    }
    if let Some(i) = t.indent {
        w.empty("w:tblInd", &[("w:w", &twips(i)), ("w:type", "dxa")]);
    }
    if let Some(b) = &t.borders {
        borders(w, "w:tblBorders", b, Some("w:insideH"), &[], block_borders(&t.color_sources));
    }
    shading(w, t.shading, block_shading(&t.color_sources));
    if t.fixed {
        w.empty("w:tblLayout", &[("w:type", "fixed")]);
    }
    if let Some(m) = &t.cell_margins {
        margins(w, "w:tblCellMar", m);
    }
}

fn trpr_inner(w: &mut W, r: &RowProps) {
    // The grid gaps go first, in the schema's order (as Word writes them).
    if r.grid_before > 0 {
        w.val("w:gridBefore", &n(r.grid_before.into()));
    }
    if r.grid_after > 0 {
        w.val("w:gridAfter", &n(r.grid_after.into()));
    }
    for (name, width) in [("w:wBefore", r.w_before), ("w:wAfter", r.w_after)] {
        if let Some(v) = width {
            w.empty(name, &[("w:w", &twips(v)), ("w:type", "dxa")]);
        }
    }
    if r.cant_split {
        w.empty("w:cantSplit", &[]);
    }
    if let Some(h) = r.height {
        let rule = match r.height_rule {
            HeightRule::Auto => "auto",
            HeightRule::AtLeast => "atLeast",
            HeightRule::Exact => "exact",
        };
        w.empty("w:trHeight", &[("w:val", &twips(h.abs())), ("w:hRule", rule)]);
    }
    if r.header {
        w.empty("w:tblHeader", &[]);
    }
}

/// `w:tcPr`, with a tracked change last as for [`tblpr`], after a tracked merge or split of the
/// cell (`merge`: the attributes of its revision).
pub fn tcpr(w: &mut W, c: &CellProps, changes: &TableChanges, merge: Option<&ChangeAttrs>) {
    w.open("w:tcPr", &[]);
    tcpr_inner(w, c);
    changes.write_structure(w, "w:cellIns", "w:cellDel");
    if let (Some(a), Some(m)) = (merge, &c.merge_change) {
        // In the order Word for Windows writes them.
        let mut a = a.clone();
        if let Some(v) = m.v_merge_orig {
            a.push(("w:vMergeOrig", v.ooxml().into()));
        }
        if let Some(v) = m.v_merge {
            a.push(("w:vMerge", v.ooxml().into()));
        }
        empty_change(w, "w:cellMerge", &a);
    }
    if let (Some(a), Some(ch)) = (&changes.format, &c.fmt_change) {
        change_el(w, "w:tcPrChange", "w:tcPr", a, |w| tcpr_inner(w, &ch.old));
    }
    w.close("w:tcPr");
}

fn tcpr_inner(w: &mut W, c: &CellProps) {
    match (c.width, c.width_pct) {
        (Some(v), _) => w.empty("w:tcW", &[("w:w", &twips(v.max(0.0))), ("w:type", "dxa")]),
        (None, Some(p)) => w.empty("w:tcW", &[("w:w", &n((p.clamp(0.0, 100.0) * 50.0).round() as i64)), ("w:type", "pct")]),
        (None, None) => w.empty("w:tcW", &[("w:w", "0"), ("w:type", "auto")]),
    }
    if c.span > 1 {
        w.val("w:gridSpan", &n(c.span.min(63) as i64));
    }
    match c.vmerge {
        VMerge::Restart => w.val("w:vMerge", "restart"),
        VMerge::Continue => w.empty("w:vMerge", &[]),
        VMerge::None => {}
    }
    if let Some(b) = &c.borders {
        borders(w, "w:tcBorders", b, Some("w:insideH"), &[], block_borders(&c.color_sources));
    }
    shading(w, c.shading, block_shading(&c.color_sources));
    if c.no_wrap {
        w.empty("w:noWrap", &[]);
    }
    if let Some(m) = &c.margins {
        margins(w, "w:tcMar", m);
    } else if let Some(m) = &c.partial_margins {
        margin_sides(w, "w:tcMar", m);
    }
    if c.text_direction.is_turned() || c.text_direction_set {
        w.val("w:textDirection", c.text_direction.ooxml());
    }
    match c.valign {
        None => {}
        Some(VAlign::Top) => w.val("w:vAlign", "top"),
        Some(VAlign::Center) => w.val("w:vAlign", "center"),
        Some(VAlign::Bottom) => w.val("w:vAlign", "bottom"),
    }
    if c.hide_mark {
        w.empty("w:hideMark", &[]);
    }
}

/// `w:tblpPr` and `w:tblOverlap` for a floating table.
fn table_float(w: &mut W, f: &TableFloat) {
    use craft_wordmodel::para::Anchor;
    let rel = |a: Anchor, text: &'static str| match a {
        Anchor::Page => "page",
        Anchor::Margin => "margin",
        _ => text,
    };
    let [left, top, right, bottom] = f.dist_from_text().map(twips);
    let fin = |v: f32| twips(if v.is_finite() { v.clamp(-31_680.0, 31_680.0) } else { 0.0 });
    let (x, y) = (fin(f.x), fin(f.y));
    let mut a: Vec<(&str, &str)> = vec![
        ("w:leftFromText", &left),
        ("w:rightFromText", &right),
        ("w:topFromText", &top),
        ("w:bottomFromText", &bottom),
        ("w:vertAnchor", rel(f.v_rel, "text")),
        ("w:horzAnchor", rel(f.h_rel, "text")),
    ];
    match f.h_align {
        Some(h) => a.push(("w:tblpXSpec", h.ooxml(true))),
        None => a.push(("w:tblpX", &x)),
    }
    match f.v_align {
        Some(v) => a.push(("w:tblpYSpec", v.ooxml(false))),
        None => a.push(("w:tblpY", &y)),
    }
    w.empty("w:tblpPr", &a);
    if !f.overlap {
        w.val("w:tblOverlap", "never");
    }
}
