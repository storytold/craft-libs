use std::sync::LazyLock;

use craft_wordmodel::styles::StyleSheet;

use super::export::HEAD_SIZES;
use super::state::{Dest, ListLevel, St};
use super::{Fmt, Kind, ListInfo, Para, Reader, model};

impl Reader {
    pub(super) fn commit_style(&mut self) {
        let name = std::mem::take(&mut self.style_name).trim().trim_end_matches(';').trim().to_string();
        let def = std::mem::take(&mut self.style_def_cur);
        self.looks = None;
        if self.styles.len() < 4096 {
            if let Some(k) = named_kind(self.style_cur, &name).filter(|k| self.kind_styles.iter().all(|(o, _)| o != k)) {
                self.kind_styles.push((k, self.style_cur));
            }
            self.styles.insert(self.style_cur, name);
            self.style_defs.insert(self.style_cur, def);
        }
        // The next entry is style 0 (Normal) unless it names a number.
        self.style_cur = 0;
    }

    /// The character formatting style `id` gives its runs in this file: its stylesheet entry's,
    /// then its `\sbasedon` ancestors' (a bounded walk: loops and missing ids end it).
    fn file_style(&self, id: i32) -> StyleDef {
        let mut out = StyleDef::default();
        let mut seen: Vec<i32> = Vec::new();
        let mut cur = Some(id);
        while let Some(i) = cur {
            if seen.len() >= 16 || seen.contains(&i) {
                break;
            }
            seen.push(i);
            let Some(d) = self.style_defs.get(&i) else { break };
            out.bold = out.bold.or(d.bold);
            out.italic = out.italic.or(d.italic);
            out.size = out.size.or(d.size);
            out.font = out.font.or(d.font);
            out.rtl = out.rtl.or(d.rtl);
            out.widow = out.widow.or(d.widow);
            cur = d.based_on;
        }
        out
    }

    /// The formatting the file's style `id` gives the runs of paragraph kind `kind`. `None` for
    /// one whose entry and `\sbasedon` chain set no character formatting (a bare
    /// `{\s2 heading 2;}`): the kind then has WordCraft's own (`style_fmt`). What the chain
    /// doesn't set is RTF's default (not bold, not italic, 12 pt). The font alone falls back per
    /// property: WordCraft writes the code font on each code paragraph, not in its Code entry.
    pub(super) fn kind_look(&self, kind: Kind, id: i32) -> Option<Fmt> {
        let d = self.file_style(id);
        if d.bold.is_none() && d.italic.is_none() && d.size.is_none() && d.font.is_none() {
            return None;
        }
        let mut f = Fmt { bold: d.bold.unwrap_or(false), italic: d.italic.unwrap_or(false), size: Some(d.size.unwrap_or(12.0)), ..style_fmt(kind) };
        // A font is matched the way `\f` sets a run's: a monospaced one is the code font.
        if let Some(name) = d.font.and_then(|i| self.fonts.get(&i)) {
            f.code = model::is_mono(name);
            f.font = (!f.code).then(|| name.clone());
        }
        Some(f)
    }

    /// How the file's own styles make each paragraph kind look, where it says. None in a file
    /// whose styles all look as our writer's do: it writes those for any document, and they say
    /// nothing of this one's.
    pub(super) fn kind_looks(&mut self) -> &[(Kind, Fmt)] {
        if self.looks.is_none() {
            let mut looks: Vec<_> = self.kind_styles.iter().filter_map(|&(k, id)| Some((k, self.kind_look(k, id)?))).collect();
            // The flow leaves the code font off code text, so the document's style has to have it:
            // another font is the text's own.
            for (_, f) in looks.iter_mut().filter(|(k, _)| *k == Kind::Code) {
                (f.code, f.font) = (true, None);
            }
            let ours = |(k, f): &(Kind, Fmt)| {
                let w = style_fmt(*k);
                *f == Fmt { size: w.size.or(Some(12.0)), ..w }
            };
            if looks.iter().all(ours) {
                looks.clear();
            }
            self.looks = Some(looks);
        }
        self.looks.as_deref().unwrap_or_default()
    }

    /// The paragraph kind `st`'s style names, if it names one.
    pub(super) fn style_kind(&self, st: &St) -> Option<Kind> {
        self.styles.get(&st.style).and_then(|name| named_kind(st.style, name))
    }

    fn para_kind(&self, st: &St) -> Kind {
        if let Some(k) = self.style_kind(st) {
            return k;
        }
        if let Some(o) = st.outline.filter(|o| *o < 9) {
            return Kind::Heading((o + 1).min(6));
        }
        Kind::Normal
    }

    /// The paragraph formatting of `st` (kind, alignment, page break, spacing, borders, list).
    pub(super) fn para_props(&self, st: &St) -> Para {
        let mut p = Para::new(self.para_kind(st));
        p.align = st.align;
        // Direct `\rtlpar`/`\ltrpar` wins over the style's direction.
        p.rtl = st.rtldir.or_else(|| self.file_style(st.style).rtl).unwrap_or(false);
        p.page_break = st.pagebb;
        // The widow words carry the state: the paragraph's own `\widctlpar`/`\nowidctlpar`
        // wins, then its style's, then the document-level `\widowctrl` (which `\pard` leaves
        // alone) decides — off by default, not every paragraph importing as on (#7098).
        let x = p.extra.get_or_insert_with(Default::default);
        x.widow_control = Some(st.widctlpar.or_else(|| self.file_style(st.style).widow).unwrap_or(st.widow_doc));
        p.spacing = spacing(st);
        p.borders = st.borders.any_visible().then_some(st.borders);
        if let Some(ls) = st.ls {
            let list = self.overrides.get(&ls).and_then(|id| self.lists.get(id));
            let lv = st.ilvl.min(8);
            let level = list.and_then(|l| l.get(lv as usize));
            let ordered = level.is_some_and(|l| l.ordered);
            // The level's start number and label (#2085); a level without level text keeps none.
            let start = level.map_or(1, |l| l.start);
            let label = level.and_then(ListLevel::label);
            p.list = Some(ListInfo { ordered, level: lv, start, label, ..Default::default() });
        }
        p
    }
}

/// The paragraph kind style `id` stands for by its name, if any.
fn named_kind(id: i32, name: &str) -> Option<Kind> {
    let name = name.to_ascii_lowercase();
    if let Some(n) = name.strip_prefix("heading").and_then(|r| r.trim().parse::<u8>().ok()) {
        return Some(Kind::Heading(n.clamp(1, 6)));
    }
    match name.as_str() {
        _ if id == 0 => None,
        "title" => Some(Kind::Title),
        "quote" | "intense quote" => Some(Kind::Quote),
        "code" | "html preformatted" | "plain text" => Some(Kind::Code),
        _ => None,
    }
}

/// The document style of `kind`, if it has one of its own.
pub(super) fn style_id(kind: Kind) -> Option<String> {
    match kind {
        Kind::Heading(n) => Some(format!("Heading{n}")),
        Kind::Title => Some("Title".into()),
        Kind::Quote => Some("Quote".into()),
        Kind::Code => Some(model::CODE_STYLE.into()),
        Kind::Normal | Kind::Rule => None,
    }
}

/// How `styles` make paragraphs of `kind` look, for the writer: the size, bold and italic of a
/// style that was changed from the built-in one, and otherwise [`style_fmt`].
pub(super) fn written_look(styles: &StyleSheet, kind: Kind) -> Fmt {
    static BUILTIN: LazyLock<StyleSheet> = LazyLock::new(StyleSheet::builtin);
    let mut f = style_fmt(kind);
    let look = |s: &StyleSheet| {
        let id = style_id(kind)?;
        s.get(&id)?;
        // The formatting of Normal, which the others are based on, is not written: nor is it here.
        let (mut size, mut bold, mut italic) = (None, false, false);
        for st in s.chain(&id).into_iter().filter(|st| st.based_on.is_some() || st.id == id) {
            size = st.chr.size.or(size);
            bold = st.chr.bold.unwrap_or(bold);
            italic = st.chr.italic.unwrap_or(italic);
        }
        Some((size, bold, italic))
    };
    // Code is not built in: the flow's own Code style is as `style_fmt` says.
    let usual = if kind == Kind::Code { Some((f.size, f.bold, f.italic)) } else { look(&BUILTIN) };
    if let Some(l) = look(styles)
        && Some(l) != usual
    {
        (f.size, f.bold, f.italic) = (l.0.or(f.size), l.1, l.2);
    }
    f
}

/// The character formatting the paragraph style of `kind` gives its runs, as the writer's
/// stylesheet and paragraph properties set it.
pub(super) fn style_fmt(kind: Kind) -> Fmt {
    match kind {
        Kind::Heading(n) => Fmt { bold: true, size: HEAD_SIZES.get(usize::from(n.clamp(1, 6)) - 1).copied(), ..Default::default() },
        Kind::Title => Fmt { size: Some(28.0), ..Default::default() },
        Kind::Quote => Fmt { italic: true, ..Default::default() },
        Kind::Code => Fmt { code: true, size: Some(10.0), ..Default::default() },
        Kind::Normal | Kind::Rule => Fmt::default(),
    }
}

/// Whether `f` says it is not bold, and not italic, whatever its paragraph style is.
pub(super) fn turned_off(f: &Fmt) -> (bool, bool) {
    let x = f.extra.as_deref();
    (x.is_some_and(|x| x.bold == Some(false)), x.is_some_and(|x| x.italic == Some(false)))
}

/// `f` with what it doesn't set directly taken from its paragraph style's formatting `base`.
pub(super) fn styled(base: &Fmt, f: &Fmt) -> Fmt {
    let mut e = f.clone();
    let off = turned_off(f);
    e.bold |= base.bold && !off.0;
    e.italic |= base.italic && !off.1;
    if e.size.is_none() {
        e.size = base.size;
    }
    if !e.code && e.font.is_none() {
        e.code = base.code;
    }
    e
}

/// A `\stylesheet` entry's character formatting; `None` where the entry doesn't set it.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct StyleDef {
    pub(super) based_on: Option<i32>,
    pub(super) bold: Option<bool>,
    pub(super) italic: Option<bool>,
    pub(super) size: Option<f32>,
    /// A `\fonttbl` index, named when it's used (the table may follow).
    pub(super) font: Option<i32>,
    /// `\rtlpar` (`Some(true)`) or `\ltrpar`: the paragraph direction the style sets.
    pub(super) rtl: Option<bool>,
    /// `\widctlpar` (`Some(true)`) or `\nowidctlpar`: the widow control the style sets.
    pub(super) widow: Option<bool>,
}

/// Clear from `f` the formatting a paragraph of kind `kind` gets from its style, whose
/// formatting is `base`: a heading's or title's size and bold when they equal the style's, a
/// quote's italic, a code run's font when it's the style's (and, as before, its size and bold).
/// `filed`: `base` is the look the file gives the style, which the document's style takes, so
/// all of it is dropped and text that is not bold or italic there says so.
pub(super) fn drop_style_formatting(kind: Kind, base: &Fmt, filed: bool, f: &mut Fmt) {
    if filed {
        if f.size == base.size {
            f.size = None;
        }
        if base.bold && !std::mem::take(&mut f.bold) {
            f.extra.get_or_insert_with(Default::default).bold = Some(false);
        }
        if base.italic && !std::mem::take(&mut f.italic) {
            f.extra.get_or_insert_with(Default::default).italic = Some(false);
        }
        if kind != Kind::Code {
            return;
        }
    }
    match kind {
        Kind::Heading(_) | Kind::Title => {
            if f.size.is_some() && f.size == base.size {
                f.size = None;
            }
            if base.bold {
                f.bold = false;
            }
        }
        Kind::Code => {
            if !filed {
                f.size = None;
                f.bold = false;
            }
            let same_font = match (&f.font, &base.font) {
                (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                (a, b) => a.is_none() && b.is_none(),
            };
            if f.code == base.code && same_font {
                f.code = false;
                f.font = None;
            }
        }
        Kind::Quote => {
            if base.italic {
                f.italic = false;
            }
        }
        Kind::Normal | Kind::Rule => {}
    }
}

/// A character or paragraph formatting word: what old formatting (`\oldcprops`,
/// `\oldpprops`) may hold.
pub(super) fn is_format_word(w: &str) -> bool {
    matches!(
        w,
        "plain"
            | "b"
            | "i"
            | "ulnone"
            | "strike"
            | "striked"
            | "super"
            | "up"
            | "sub"
            | "dn"
            | "nosupersub"
            | "fs"
            | "f"
            | "cf"
            | "highlight"
            | "chcbpat"
            | "cb"
            | "v"
            | "pard"
            | "ql"
            | "qc"
            | "qr"
            | "qj"
            | "qd"
            | "s"
            | "outlinelevel"
            | "pagebb"
            | "widowctrl"
            | "widctlpar"
            | "nowidctlpar"
            | "rtlpar"
            | "ltrpar"
            | "rtldir"
            | "ltrdir"
            | "intbl"
            | "ls"
            | "ilvl"
            | "sb"
            | "sa"
            | "sl"
            | "slmult"
            | "li"
            | "lin"
            | "ri"
            | "rin"
            | "fi"
            | "brdrw"
            | "brdrcf"
            // A character border is character formatting: `\chbrdr` and the border words that
            // follow it are replayed from an `\oldcprops` group.
            | "chbrdr"
    ) || (w.starts_with("ul") && w.len() <= 8)
        || w.starts_with("brdr")
}

/// A character formatting word: what an `\oldcprops` group's words are replayed from.
pub(super) fn is_char_format_word(w: &str) -> bool {
    matches!(
        w,
        "plain"
            | "b"
            | "i"
            | "strike"
            | "striked"
            | "super"
            | "up"
            | "sub"
            | "dn"
            | "nosupersub"
            | "fs"
            | "f"
            | "cf"
            | "highlight"
            | "chcbpat"
            | "cb"
            | "v"
            // A character border is character formatting: `\chbrdr` and the border words that
            // follow it belong in an `\oldcprops` group's replay.
            | "chbrdr"
    ) || (w.starts_with("ul") && w.len() <= 8)
        || w.starts_with("brdr")
}

/// The spacing and indents in points of the paragraph formatting `st`.
fn spacing(st: &St) -> model::Spacing {
    use craft_wordmodel::props::LineSpacing;
    let pt = |v: i32| (v as f32 / 20.0).clamp(-1584.0, 1584.0);
    let gap = |v: Option<i32>| v.map(|v| pt(v).max(0.0));
    let old = st.dest == Dest::OldProps(true);
    let sl = st.sl.unwrap_or(0);
    let line = if sl == 0 {
        (old && st.sl == Some(0) && st.slmult == Some(false)).then_some(LineSpacing::AtLeast(0.0))
    } else if sl < 0 {
        let min = if old { 0.7 } else { 1.0 };
        Some(LineSpacing::Exactly(pt(sl.saturating_neg()).max(min)))
    } else if st.slmult == Some(true) {
        // \sl240\slmult1 is single spacing.
        Some(LineSpacing::Multiple((sl as f32 / 240.0).clamp(0.06, 132.0)))
    } else {
        Some(LineSpacing::AtLeast(pt(sl)))
    };
    model::Spacing {
        before: gap(st.sb),
        after: gap(st.sa),
        line,
        left: st.li.map(pt),
        right: st.ri.map(pt),
        first: st.fi.map(pt),
        ..Default::default()
    }
}
