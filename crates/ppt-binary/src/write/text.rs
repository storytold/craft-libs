//! Text records ([MS-PPT] §2.9): the font collection, paragraph and character exceptions, the
//! master text styles, and a shape's text block (`TextHeaderAtom`, `TextCharsAtom`,
//! `StyleTextPropAtom` and its field atoms).

use craft_drawingml::theme::{FontScheme, FontSet};
use craft_pptx::text::{Align, Bullet, LevelStyle, ListStyle, ParaProps, Paragraph, RunKind, Spacing, Strike};
use craft_pptx::{ColorScheme, Fill, RunProps, TextBody};

use super::{FontMap, MU, atom, container, le32};
use crate::doc::rt;

/// Fonts most files can name: a font index is a u16, and each entry is a record of its own.
const MAX_FONTS: usize = 4096;
/// Text types (`TextHeaderAtom.textType`).
pub(crate) mod ty {
    pub const TITLE: u32 = 0;
    pub const BODY: u32 = 1;
    pub const NOTES: u32 = 2;
    pub const OTHER: u32 = 4;
    pub const CENTER_BODY: u32 = 5;
    pub const CENTER_TITLE: u32 = 6;
}

/// The document's fonts, in order of first use; index 0 is the default.
#[derive(Default)]
pub(crate) struct Fonts {
    map: FontMap,
    names: Vec<String>,
}

impl Fonts {
    /// The index of `name`, added on first use. Past [`MAX_FONTS`] the default font stands in.
    pub fn index(&mut self, name: &str) -> u16 {
        // At most 31 UTF-16 units, whole characters only.
        let mut units = 0;
        let name: String = name
            .chars()
            .filter(|c| *c != '\0')
            .take_while(|c| {
                units += c.len_utf16();
                units <= 31
            })
            .collect();
        if name.is_empty() {
            return 0;
        }
        if let Some(i) = self.map.get(&name) {
            return *i;
        }
        if self.names.len() >= MAX_FONTS {
            return 0;
        }
        let i = self.names.len() as u16;
        self.names.push(name.clone());
        self.map.insert(name, i);
        i
    }

    /// The `FontCollectionContainer`: a `FontEntityAtom` per font.
    pub fn collection(&self) -> Vec<u8> {
        let mut names = self.names.clone();
        if names.is_empty() {
            names.push("Arial".into());
        }
        let entities: Vec<Vec<u8>> = names
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let mut b = vec![0u8; 68];
                for (k, u) in n.encode_utf16().take(31).enumerate() {
                    b[k * 2..k * 2 + 2].copy_from_slice(&u.to_le_bytes());
                }
                b[64] = 0; // lfCharSet: ANSI
                b[67] = 0x22; // lfPitchAndFamily: variable pitch, Swiss
                atom(rt::FONT_ENTITY, i.min(0xFFF) as u16, &b)
            })
            .collect();
        container(rt::FONT_COLLECTION, 0, &entities)
    }
}

/// What text colours resolve against, and where font names are indexed.
pub(crate) struct TextCtx<'a> {
    pub fonts: &'a mut Fonts,
    pub scheme: &'a ColorScheme,
    /// The theme's heading and body fonts, for `+mj-lt`, `+mn-ea` and the like.
    pub theme: &'a FontScheme,
    /// What the text records could not keep, for the export report.
    pub lost: Vec<&'static str>,
}

/// A text block's records, and its paragraphs' numbering (a `StyleTextProp9Atom` body) when
/// any is numbered.
pub(crate) struct Block {
    pub records: Vec<Vec<u8>>,
    pub style9: Option<Vec<u8>>,
}

impl TextCtx<'_> {
    fn font(&mut self, f: &str) -> u16 {
        let set = |s: &'_ FontSet, script: &str| -> String {
            let v = match script {
                "ea" => &s.ea,
                "cs" => &s.cs,
                _ => &s.latin,
            };
            // A script with no font of its own uses the Latin one.
            if v.is_empty() { s.latin.clone() } else { v.clone() }
        };
        let name = match f.strip_prefix('+').and_then(|r| r.split_once('-')) {
            Some(("mj", script)) => set(&self.theme.major, script),
            Some(("mn", script)) => set(&self.theme.minor, script),
            _ => f.to_string(),
        };
        if name.encode_utf16().filter(|u| *u != 0).count() > 31 {
            self.lost.push("font names past 31 characters (cut)");
        }
        self.fonts.index(&name)
    }
}

/// The document's default character exception: the first font, 18 pt, the scheme's text colour.
pub(crate) fn cf_default() -> Vec<u8> {
    let mut b = le32(&[(1 << 16) | (1 << 17) | (1 << 18)]);
    b.extend_from_slice(&0u16.to_le_bytes());
    b.extend_from_slice(&18u16.to_le_bytes());
    b.extend_from_slice(&[0, 0, 0, 1]); // scheme colour 1, text
    b
}

/// The document's default paragraph exception, after its two reserved bytes: left aligned,
/// single spaced, no bullet, no indent.
pub(crate) fn pf_default() -> Vec<u8> {
    let mut b = vec![0, 0];
    let mask: u32 = 0xF | (1 << 11) | (1 << 12) | (1 << 13) | (1 << 14) | (1 << 8) | (1 << 10) | (1 << 15);
    b.extend_from_slice(&mask.to_le_bytes());
    b.extend_from_slice(&0u16.to_le_bytes()); // no bullet
    b.extend_from_slice(&0u16.to_le_bytes()); // align left
    b.extend_from_slice(&100i16.to_le_bytes()); // line spacing 100%
    b.extend_from_slice(&0i16.to_le_bytes());
    b.extend_from_slice(&0i16.to_le_bytes());
    b.extend_from_slice(&0u16.to_le_bytes()); // left margin
    b.extend_from_slice(&0u16.to_le_bytes()); // indent
    b.extend_from_slice(&576u16.to_le_bytes()); // default tab: one inch
    b
}

/// Level `level` of `style` over the style's default level (`a:defPPr`), when either is set.
pub(crate) fn level_style(style: &ListStyle, level: u8) -> Option<LevelStyle> {
    let mut l = style.level(level).cloned();
    if let Some(d) = style.default_level.as_deref() {
        let l = l.get_or_insert_with(Default::default);
        l.para.inherit(&d.para);
        l.run.inherit(&d.run);
    }
    l
}

/// A `TextMasterStyleAtom` of text type `instance` from five levels of `style`, each completed
/// from `base`'s.
pub(crate) fn master_style(instance: u16, style: &ListStyle, base: Option<&ListStyle>, cx: &mut TextCtx) -> Vec<u8> {
    let mut b = 5u16.to_le_bytes().to_vec();
    for level in 0..5u8 {
        if u32::from(instance) >= ty::CENTER_BODY {
            b.extend_from_slice(&u16::from(level).to_le_bytes());
        }
        let mut l = level_style(style, level).unwrap_or_default();
        if let Some(d) = base.and_then(|b| level_style(b, level)) {
            l.para.inherit(&d.para);
            l.run.inherit(&d.run);
        }
        b.extend_from_slice(&pf(&l.para, cx));
        b.extend_from_slice(&cf(&l.run, cx));
    }
    atom(rt::TEXT_MASTER_STYLE, instance, &b)
}

/// The paragraph exception that sets what `p` sets.
pub(crate) fn pf(p: &ParaProps, cx: &mut TextCtx) -> Vec<u8> {
    let mut mask = 0u32;
    let mut flags = 0u16;
    let mut body = Vec::new();
    let mut bullet_char = None;
    match &p.bullet {
        Some(Bullet::None) => mask |= 1,
        Some(Bullet::Char { char }) => {
            mask |= 1;
            flags |= 1;
            let mut chars = char.chars();
            bullet_char = match chars.next() {
                Some(c) if (c as u32) < 0x10000 => Some(c as u16),
                // The format holds one UTF-16 unit.
                Some(_) => {
                    cx.lost.push("bullet characters past U+FFFF (written as round bullets)");
                    Some(0x2022)
                }
                None => None,
            };
            if chars.next().is_some() {
                cx.lost.push("bullets of more than one character (written as their first)");
            }
        }
        // Numbering is a plain bullet here, with the scheme in the text's PowerPoint 2000 records.
        Some(Bullet::AutoNum { .. }) => {
            mask |= 1;
            flags |= 1;
            bullet_char = Some(0x2022);
        }
        Some(Bullet::Picture { .. }) => {
            cx.lost.push("picture bullets (written as round bullets)");
            mask |= 1;
            flags |= 1;
            bullet_char = Some(0x2022);
        }
        None => {}
    }
    // A bullet following the text sets the mask bit with its flag clear.
    let follow = |f: Option<bool>| f == Some(true);
    let font = p.bullet_font.as_deref().filter(|_| !follow(p.bullet_font_follow_text)).map(|f| cx.font(f));
    let color = p.bullet_color.as_ref().filter(|_| !follow(p.bullet_color_follow_text)).map(|c| rgb_index(c.resolve(cx.scheme, None)));
    let size = p
        .bullet_size
        .map(|f| (f * 100.0).round().clamp(25.0, 400.0) as i16)
        .or_else(|| p.bullet_size_points.map(|pt| -(pt.round().clamp(1.0, 4000.0) as i16)))
        .filter(|_| !follow(p.bullet_size_follow_text));
    for (bit, given, follows) in [
        (1, font.is_some(), p.bullet_font_follow_text),
        (2, color.is_some(), p.bullet_color_follow_text),
        (3, size.is_some(), p.bullet_size_follow_text),
    ] {
        if given {
            mask |= 1 << bit;
            flags |= 1 << bit;
        } else if follow(follows) {
            mask |= 1 << bit;
        }
    }
    if mask & 0xF != 0 {
        body.extend_from_slice(&flags.to_le_bytes());
    }
    if let Some(c) = bullet_char {
        mask |= 1 << 7;
        body.extend_from_slice(&c.to_le_bytes());
    }
    if let Some(f) = font {
        mask |= 1 << 4;
        body.extend_from_slice(&f.to_le_bytes());
    }
    if let Some(s) = size {
        mask |= 1 << 6;
        body.extend_from_slice(&s.to_le_bytes());
    }
    if let Some(c) = color {
        mask |= 1 << 5;
        body.extend_from_slice(&c);
    }
    if let Some(a) = p.align {
        mask |= 1 << 11;
        let v: u16 = match a {
            Align::Center => 1,
            Align::Right => 2,
            Align::Justify => 3,
            Align::Distributed => 4,
            Align::ThaiDistributed => 5,
            Align::JustLow => 6,
            _ => 0,
        };
        body.extend_from_slice(&v.to_le_bytes());
    }
    for (bit, s) in [(12, &p.line_spacing), (13, &p.space_before), (14, &p.space_after)] {
        if let Some(s) = s {
            mask |= 1 << bit;
            body.extend_from_slice(&spacing(s).to_le_bytes());
        }
    }
    let mu = |v: f64| (v * MU).round().clamp(0.0, f64::from(u16::MAX)) as u16;
    if let Some(m) = p.margin_left {
        mask |= 1 << 8;
        body.extend_from_slice(&mu(m).to_le_bytes());
    }
    if let Some(i) = p.indent {
        // The model's indent runs from the margin; the file's from the box's left edge.
        mask |= 1 << 10;
        body.extend_from_slice(&mu(p.margin_left.unwrap_or(0.0) + i).to_le_bytes());
    }
    if let Some(t) = p.default_tab {
        mask |= 1 << 15;
        body.extend_from_slice(&mu(t).to_le_bytes());
    }
    if let Some(tabs) = &p.tabs {
        mask |= 1 << 20;
        if tabs.len() > 64 {
            cx.lost.push("tab stops past a paragraph's sixty-fourth");
        }
        let tabs = &tabs[..tabs.len().min(64)];
        body.extend_from_slice(&(tabs.len() as u16).to_le_bytes());
        for t in tabs {
            let kind: u16 = match t.align.as_str() {
                "ctr" => 1,
                "r" => 2,
                "dec" => 3,
                _ => 0,
            };
            body.extend_from_slice(&((t.pos * MU).round().clamp(0.0, f64::from(i16::MAX)) as i16).to_le_bytes());
            body.extend_from_slice(&kind.to_le_bytes());
        }
    }
    if let Some(rtl) = p.rtl {
        mask |= 1 << 21;
        body.extend_from_slice(&u16::from(rtl).to_le_bytes());
    }
    let mut out = mask.to_le_bytes().to_vec();
    out.extend_from_slice(&body);
    out
}

fn spacing(s: &Spacing) -> i16 {
    match s {
        Spacing::Pct(f) => (f * 100.0).round().clamp(0.0, 13200.0) as i16,
        Spacing::Pts(p) => -((p * MU).round().clamp(0.0, 32767.0) as i16),
    }
}

/// The character exception that sets what `r` sets.
pub(crate) fn cf(r: &RunProps, cx: &mut TextCtx) -> Vec<u8> {
    cf9(r, cx, None)
}

/// [`cf`], naming entry `pp9rt` of the text's PowerPoint 2000 formatting.
fn cf9(r: &RunProps, cx: &mut TextCtx, pp9rt: Option<u8>) -> Vec<u8> {
    let mut mask = 0u32;
    let mut style = 0u16;
    if let Some(k) = pp9rt {
        mask |= 0xF << 10;
        style |= u16::from(k & 0xF) << 10;
    }
    for (bit, v) in [(0, r.bold), (1, r.italic), (2, r.underline.as_deref().map(|u| u != "none")), (4, r.shadow.as_ref().map(|_| true))] {
        if let Some(on) = v {
            mask |= 1 << bit;
            if on {
                style |= 1 << bit;
            }
        }
    }
    let mut body = Vec::new();
    if mask != 0 {
        body.extend_from_slice(&style.to_le_bytes());
    }
    if let Some(f) = r.font.as_deref() {
        mask |= 1 << 16;
        body.extend_from_slice(&cx.font(f).to_le_bytes());
    }
    if let Some(f) = r.font_ea.as_deref() {
        mask |= 1 << 21;
        body.extend_from_slice(&cx.font(f).to_le_bytes());
    }
    if let Some(f) = r.font_sym.as_deref() {
        mask |= 1 << 23;
        body.extend_from_slice(&cx.font(f).to_le_bytes());
    }
    if let Some(s) = r.size {
        mask |= 1 << 17;
        body.extend_from_slice(&(s.round().clamp(1.0, 4000.0) as u16).to_le_bytes());
    }
    if matches!(r.fill, Some(Fill::Gradient(_) | Fill::Pattern(_))) {
        cx.lost.push("gradient and pattern text fills (written in one colour)");
    }
    if matches!(r.strike, Some(Strike::Single | Strike::Double)) {
        cx.lost.push("strikethrough text");
    }
    if let Some(c) = r.fill.as_ref().and_then(|f| fill_rgb(f, cx.scheme)) {
        mask |= 1 << 18;
        body.extend_from_slice(&rgb_index(c));
    }
    if let Some(b) = r.baseline {
        mask |= 1 << 19;
        body.extend_from_slice(&((b * 100.0).round().clamp(-100.0, 100.0) as i16).to_le_bytes());
    }
    let mut out = mask.to_le_bytes().to_vec();
    out.extend_from_slice(&body);
    out
}

/// The one colour a fill stands for in text: a solid fill's, or a gradient's first stop.
pub(crate) fn fill_rgb(f: &Fill, scheme: &ColorScheme) -> Option<craft_pptx::Rgba> {
    match f {
        Fill::Solid { color } => Some(color.resolve(scheme, None)),
        Fill::Gradient(g) => g.stops.first().map(|s| s.color.resolve(scheme, None)),
        Fill::Pattern(p) => Some(p.fg.resolve(scheme, None)),
        _ => None,
    }
}

/// A `ColorIndexStruct` holding an RGB colour.
fn rgb_index(c: craft_pptx::Rgba) -> [u8; 4] {
    [c.r, c.g, c.b, 0xFE]
}

/// The client text box records of `text`: its type, characters, formatting runs and fields.
/// `inherited` gives a level's style from above the shape's own list style; each paragraph's
/// formatting is written out whole, so the text looks the same whatever the master says.
pub(crate) fn text_block(text: &TextBody, text_type: u32, inherited: &dyn Fn(u8) -> LevelStyle, cx: &mut TextCtx) -> Block {
    let mut chars: Vec<u16> = Vec::new();
    let mut para_runs: Vec<(u32, u16, Vec<u8>)> = Vec::new();
    let mut char_runs: Vec<(u32, Vec<u8>)> = Vec::new();
    let mut fields: Vec<Vec<u8>> = Vec::new();
    let push_run = |runs: &mut Vec<(u32, Vec<u8>)>, n: u32, cf: Vec<u8>| {
        if n == 0 {
            return;
        }
        match runs.last_mut() {
            Some((k, last)) if *last == cf => *k += n,
            _ => runs.push((n, cf)),
        }
    };
    let paragraphs = if text.paragraphs.is_empty() { vec![Default::default()] } else { text.paragraphs.clone() };
    let last = paragraphs.len() - 1;
    let resolved = |para: &Paragraph| {
        let level = para.level.min(4);
        let mut lvl = level_style(&text.list_style, level).unwrap_or_default();
        let up = inherited(level);
        lvl.para.inherit(&up.para);
        lvl.run.inherit(&up.run);
        let mut pp = para.props.clone();
        pp.inherit(&lvl.para);
        (level, lvl, pp)
    };
    let numbering = |pp: &ParaProps| match &pp.bullet {
        Some(Bullet::AutoNum { scheme, start_at }) => Some((auto_number_value(scheme), (*start_at).clamp(1, i16::MAX as u32) as i16)),
        _ => None,
    };
    // [MS-PPT] StyleTextProp9Atom: one entry for each run of paragraphs sharing a numbering (or
    // none), in order, the runs naming entry k by k % 16.
    let mut sequences: Vec<Option<(u16, i16)>> = Vec::new();
    let numbered = paragraphs.iter().any(|para| numbering(&resolved(para).2).is_some());
    for (pi, para) in paragraphs.iter().enumerate() {
        let (level, lvl, pp) = resolved(para);
        let pp9rt = numbered.then(|| {
            let n = numbering(&pp);
            if sequences.last() != Some(&n) {
                sequences.push(n);
            }
            ((sequences.len() - 1) % 16) as u8
        });
        let start = chars.len();
        // The run, then the paragraph's run defaults, then its level.
        let run_props = |rp: &RunProps| {
            let mut r = rp.clone();
            r.inherit(&para.def_props);
            r.inherit(&lvl.run);
            r
        };
        for run in &para.runs {
            let props = run_props(&run.props);
            if props.link.is_some() || props.hover.is_some() {
                cx.lost.push("links and click actions");
            }
            let at = chars.len() as u32;
            let n = match &run.kind {
                RunKind::Break => {
                    chars.push(0x0B);
                    1
                }
                RunKind::Field { field } if field == "slidenum" => {
                    chars.push(u16::from(b'*'));
                    fields.push(atom(rt::SLIDE_NUMBER_MC, 0, &le32(&[at])));
                    1
                }
                RunKind::Field { field } if field.starts_with("datetime") => {
                    chars.push(u16::from(b'*'));
                    let index = field.trim_start_matches("datetime").parse::<u8>().unwrap_or(1).saturating_sub(1).min(12);
                    let mut b = le32(&[at]);
                    b.extend_from_slice(&[index, 0, 0, 0]);
                    fields.push(atom(rt::DATETIME_MC, 0, &b));
                    1
                }
                _ => {
                    let units: Vec<u16> = run.text.encode_utf16().map(|u| if u == 0x0D || u == 0x0A { 0x0B } else { u }).collect();
                    let n = units.len() as u32;
                    chars.extend(units);
                    n
                }
            };
            push_run(&mut char_runs, n, cf9(&props, cx, pp9rt));
        }
        // The paragraph mark: a CR between paragraphs, the virtual end mark after the last.
        if pi < last {
            chars.push(0x0D);
        }
        push_run(&mut char_runs, 1, cf9(&run_props(&para.end_props), cx, pp9rt));
        let n = (chars.len() - start) as u32 + u32::from(pi == last);
        para_runs.push((n, u16::from(level), pf(&pp, cx)));
    }
    let mut style = Vec::new();
    for (n, level, pf) in &para_runs {
        style.extend_from_slice(&n.to_le_bytes());
        style.extend_from_slice(&level.to_le_bytes());
        style.extend_from_slice(pf);
    }
    for (n, cf) in &char_runs {
        style.extend_from_slice(&n.to_le_bytes());
        style.extend_from_slice(cf);
    }
    let mut out = vec![
        atom(rt::TEXT_HEADER, 0, &text_type.to_le_bytes()),
        atom(rt::TEXT_CHARS, 0, &chars.iter().flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>()),
        atom(rt::STYLE_TEXT_PROP, 0, &style),
    ];
    out.extend(fields);
    // TextPFException9 (automatic numbering, its scheme and first number, or nothing), then an
    // empty TextCFException9 and TextSIException for each sequence.
    let style9 = numbered.then(|| {
        let mut b = vec![];
        for n in &sequences {
            match n {
                Some((scheme, start)) => {
                    b.extend_from_slice(&((1u32 << 24) | (1 << 25)).to_le_bytes());
                    b.extend_from_slice(&1u16.to_le_bytes());
                    b.extend_from_slice(&scheme.to_le_bytes());
                    b.extend_from_slice(&start.to_le_bytes());
                }
                None => b.extend_from_slice(&[0; 4]),
            }
            b.extend_from_slice(&[0; 8]);
        }
        b
    });
    Block { records: out, style9 }
}

/// The `TextAutoNumberSchemeEnum` value of a DrawingML numbering scheme.
fn auto_number_value(scheme: &str) -> u16 {
    (0..=0x28).find(|v| crate::text::auto_number_scheme(*v) == scheme).unwrap_or(3)
}
