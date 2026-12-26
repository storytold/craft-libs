use super::export::HEAD_SIZES;
use super::state::{Dest, ListLevel, St};
use super::{Fmt, Kind, ListInfo, Para, Reader, model};

impl Reader {
    pub(super) fn commit_style(&mut self) {
        let name = std::mem::take(&mut self.style_name).trim().trim_end_matches(';').trim().to_string();
        let def = std::mem::take(&mut self.style_def_cur);
        if self.styles.len() < 4096 {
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
            out.contextual = out.contextual.or(d.contextual);
            cur = d.based_on;
        }
        out
    }

    /// The formatting a paragraph of kind `kind` in style `id` gives its runs. A style whose
    /// entry and `\sbasedon` chain set no character formatting (a bare `{\s2 heading 2;}`) has
    /// WordCraft's own (`style_fmt`); otherwise what the chain doesn't set is RTF's default (not
    /// bold, not italic, 12 pt). The font alone falls back per property: WordCraft writes the code
    /// font on each code paragraph, not in its Code entry.
    pub(super) fn style_base(&self, kind: Kind, id: i32) -> Fmt {
        let mut f = style_fmt(kind);
        let d = self.file_style(id);
        if d.bold.is_some() || d.italic.is_some() || d.size.is_some() || d.font.is_some() {
            f.bold = d.bold.unwrap_or(false);
            f.italic = d.italic.unwrap_or(false);
            f.size = Some(d.size.unwrap_or(12.0));
        }
        // A font is matched the way `\f` sets a run's: a monospaced one is the code font.
        if let Some(name) = d.font.and_then(|i| self.fonts.get(&i)) {
            f.code = model::is_mono(name);
            f.font = (!f.code).then(|| name.clone());
        }
        f
    }

    /// The paragraph kind `st`'s style names, if it names one.
    pub(super) fn style_kind(&self, st: &St) -> Option<Kind> {
        let name = self.styles.get(&st.style).map(|s| s.to_ascii_lowercase()).unwrap_or_default();
        if let Some(n) = name.strip_prefix("heading").and_then(|r| r.trim().parse::<u8>().ok()) {
            return Some(Kind::Heading(n.clamp(1, 6)));
        }
        if st.style != 0 {
            match name.as_str() {
                "title" => return Some(Kind::Title),
                "quote" | "intense quote" => return Some(Kind::Quote),
                "code" | "html preformatted" | "plain text" => return Some(Kind::Code),
                _ => {}
            }
        }
        None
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

    /// The current paragraph formatting (kind, alignment, page break, spacing, borders, list).
    pub(super) fn para_props(&mut self) -> Para {
        let st = &self.st;
        let mut p = Para::new(self.para_kind(st));
        p.align = st.align;
        let style_def = self.file_style(st.style);
        // Direct `\rtlpar`/`\ltrpar` wins over the style's direction.
        p.rtl = st.rtldir.or(style_def.rtl).unwrap_or(false);
        p.page_break = st.pagebb;
        // The widow words carry the state: the paragraph's own `\widctlpar`/`\nowidctlpar`
        // wins, then its style's, then the document-level `\widowctrl` (which `\pard` leaves
        // alone) decides — off by default, not every paragraph importing as on (#7098).
        let x = p.extra.get_or_insert_with(Default::default);
        x.widow_control = Some(st.widctlpar.or(style_def.widow).unwrap_or(st.widow_doc));
        // Keep the source number until we know whether this document needs to distinguish
        // styles. A paragraph without the switch can still be next to one that sets it.
        // A plain flow can't register styles, so there the switch would also take the space
        // between different ones.
        if self.marks_on {
            x.contextual_spacing = st.contextual.or(style_def.contextual);
            self.contextual_spacing |= x.contextual_spacing == Some(true);
            if st.style > 0 && self.styles.contains_key(&st.style) {
                x.style = Some(st.style.to_string());
            }
        }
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

/// `f` with what it doesn't set directly taken from its paragraph style's formatting `base`.
pub(super) fn styled(base: &Fmt, f: &Fmt) -> Fmt {
    let mut e = f.clone();
    e.bold |= base.bold;
    e.italic |= base.italic;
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
    /// `\contextualspace` (`Some(true)`) or `\contextualspace0`: same-style spacing suppression.
    pub(super) contextual: Option<bool>,
}

/// Clear from `f` the formatting a paragraph of kind `kind` gets from its style, whose
/// formatting is `base`: a heading's or title's size and bold when they equal the style's, a
/// quote's italic, a code run's font when it's the style's (and, as before, its size and bold).
pub(super) fn drop_style_formatting(kind: Kind, base: &Fmt, f: &mut Fmt) {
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
            f.size = None;
            f.bold = false;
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
            | "contextualspace"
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
