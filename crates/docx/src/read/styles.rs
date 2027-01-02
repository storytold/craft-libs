use super::{
    AbstractNum, DocxError, El, Level, LevelSuffix, Num, NumFormat, PartFormat, Reader, RevisionKind, Style, StyleKind, StyleSheet, TablePart,
    TableStyleParts, VAlign, flag, int, props, tw, u32_of,
};
use crate::units::tw_i16;
use craft_wordmodel::props::PropChange;
use std::sync::Arc;

fn numbering_level_index(value: Option<&str>) -> Option<usize> {
    match value {
        None => Some(0),
        Some(value) => int(value).filter(|level| (0..=8).contains(level)).map(|level| level as usize),
    }
}

fn style_is_default(style: &El) -> bool {
    style.attr("w:default").is_some_and(|value| !matches!(value.trim(), "0" | "false" | "off" | "False" | "FALSE"))
}

/// Built-in style names Word stores in lower case, and how the UI shows them.
pub(crate) const LOWER_NAMES: &[(&str, &str)] = &[
    ("caption", "Caption"),
    ("header", "Header"),
    ("footer", "Footer"),
    ("footnote text", "Footnote Text"),
    ("footnote reference", "Footnote Reference"),
    ("endnote text", "Endnote Text"),
    ("endnote reference", "Endnote Reference"),
    ("annotation text", "Annotation Text"),
    ("annotation reference", "Annotation Reference"),
    ("annotation subject", "Annotation Subject"),
    ("table of figures", "Table of Figures"),
    ("normal indent", "Normal Indent"),
    ("line number", "Line Number"),
    ("page number", "Page Number"),
    ("index heading", "Index Heading"),
    ("envelope address", "Envelope Address"),
    ("envelope return", "Envelope Return"),
    ("toa heading", "TOA Heading"),
    ("table of authorities", "Table of Authorities"),
];

/// File style name → display name.
pub(crate) fn ui_style_name(n: &str) -> String {
    if let Some((_, ui)) = LOWER_NAMES.iter().find(|(f, _)| *f == n) {
        return (*ui).to_string();
    }
    for (pre, ui) in [("heading ", "Heading "), ("toc ", "TOC "), ("index ", "Index ")] {
        if let Some(d) = n.strip_prefix(pre)
            && d.len() == 1
            && d.chars().all(|c| c.is_ascii_digit())
        {
            return format!("{ui}{d}");
        }
    }
    n.to_string()
}

/// The outline level (0 for Heading 1) of Word's built-in style named `heading 1` … `heading 9`.
fn builtin_heading_level(name: &str) -> Option<u8> {
    let name = name.trim();
    let digit = name.get(..8).filter(|p| p.eq_ignore_ascii_case("heading ")).and(name.get(8..))?;
    digit.parse::<u8>().ok().filter(|d| digit.len() == 1 && (1..=9).contains(d)).map(|d| d - 1)
}

/// How a file's `w:latentStyles` describes one built-in style it doesn't define: the name as the
/// file writes it, and the latent defaults its own `w:lsdException` overrides. Input to
/// [`add_latent_gallery`].
#[derive(Clone, Debug, Default)]
struct LatentStyle {
    /// `w:name` (Word writes `heading 1`, `TOC Heading`).
    name: String,
    /// `w:uiPriority`.
    priority: Option<u32>,
    /// `w:locked`: Restrict Editing keeps it out of the gallery.
    locked: bool,
    /// `w:qFormat`.
    quick: bool,
    /// `w:semiHidden`.
    hidden: bool,
}

/// Word's gallery for the built-in styles a file leaves latent: Word writes a built-in style into
/// the file only once it is used, and takes its gallery place from the file's `w:latentStyles`
/// instead. `latent` is what the file says about each built-in style it doesn't define. One marked
/// `w:qFormat` and not `w:semiHidden` gets our built-in definition, in the gallery at its
/// `w:uiPriority` and with its lock (its linked character style comes with it), and the built-in
/// styles it is based on come with it too — a latent style materialised alone would lose the
/// formatting it inherits, and Word writes the base out with it (observed: using a latent TOC
/// Heading saves `Heading1` as well, `w:semiHidden` and without `w:qFormat`). A base takes its own
/// latent settings, so it reaches the gallery only when the file's own `w:qFormat` /
/// `w:semiHidden` put it there. Names we have no built-in style for, and styles the document
/// defines (whose own `w:qFormat` decides), are left as they are.
fn add_latent_gallery(sheet: &mut StyleSheet, latent: &[LatentStyle]) {
    /// Longest `based_on` chain followed when filling a materialised style's bases in. A file's
    /// styles are hostile input: without this bound a chain that keeps naming a new base (or our
    /// built-ins gaining a long one) would loop for as long as bases resolve.
    const MAX_BASES: usize = 32;
    let builtin = StyleSheet::builtin();
    // Our built-in definition for a latent style, with that file's settings applied. The gallery
    // place is the file's alone: a built-in that is quick in a new document (Heading 1) stays out
    // unless the file's latent styles put it there.
    let of = |b: &Style, l: Option<&LatentStyle>| {
        let mut st = b.clone();
        st.quick = l.is_some_and(|l| l.quick && !l.hidden);
        st.hidden = l.map_or(st.hidden, |l| l.hidden);
        st.priority = l.and_then(|l| l.priority).or(st.priority);
        st.locked = l.map_or(st.locked, |l| l.locked);
        st
    };
    let mut added: Vec<String> = Vec::new();
    let mut filled: Vec<String> = Vec::new();
    for l in latent.iter().filter(|l| l.quick && !l.hidden) {
        let Some(b) = builtin.styles.iter().find(|s| s.kind != StyleKind::Table && s.name.eq_ignore_ascii_case(&l.name)) else { continue };
        if sheet.get(&b.id).is_some() || sheet.find(&b.name).is_some() {
            continue;
        }
        let st = of(b, Some(l));
        let linked = st.linked.clone();
        added.push(st.id.clone());
        filled.push(st.id.clone());
        sheet.styles.push(st);
        if let Some(l) = linked.as_deref().and_then(|l| builtin.get(l))
            && sheet.get(&l.id).is_none()
            && sheet.find(&l.name).is_none()
        {
            filled.push(l.id.clone());
            sheet.styles.push(l.clone());
        }
    }
    // Each style just added brings the built-in styles it is based on, as Word does. A base the
    // document defines, or whose name it already uses, is left alone.
    for _ in 0..MAX_BASES {
        let bases: Vec<String> =
            added.iter().filter_map(|id| sheet.get(id).and_then(|s| s.based_on.clone())).filter(|b| sheet.get(b).is_none()).collect();
        added.clear();
        for id in bases {
            let Some(b) = builtin.get(&id).filter(|b| b.kind != StyleKind::Table) else { continue };
            if sheet.get(&b.id).is_some() || sheet.find(&b.name).is_some() {
                continue;
            }
            let st = of(b, latent.iter().find(|l| l.name.eq_ignore_ascii_case(&b.name)));
            added.push(st.id.clone());
            filled.push(st.id.clone());
            sheet.styles.push(st);
        }
        if added.is_empty() {
            break;
        }
    }
    // A base left out because the document already uses its name under another id (translated Word
    // writes `heading 1` as `Título1`) would leave `based_on` pointing at nothing, since
    // `StyleSheet::chain` resolves ids. Word opens such a file with that style renamed to the
    // built-in id and writes the materialised style with the built-in base's own formatting on it,
    // so its TOC Heading keeps the built-in Heading 1's font, size and colour instead of taking
    // the document's: point `based_on` at the document's definition and flatten the built-in base's
    // formatting under the style's own, which is the file Word saves. The document's own styles are
    // left as they are.
    for id in filled {
        let Some(base) = sheet.get(&id).and_then(|s| s.based_on.clone()).filter(|b| sheet.get(b).is_none()) else { continue };
        let Some(b) = builtin.get(&base) else { continue };
        let found = sheet.styles.iter().find(|s| s.kind == b.kind && s.id != id && s.name.eq_ignore_ascii_case(&b.name));
        let Some(target) = found.map(|s| s.id.clone()) else { continue };
        let (para, chr) = (b.para.clone(), b.chr.clone());
        if let Some(st) = sheet.get_mut(&id) {
            st.para = para.overlaid(&st.para);
            st.chr = chr.overlaid(&st.chr);
            st.based_on = Some(target);
        }
    }
}

/// What the file's `w:latentStyles` (under the `root` `w:styles`) says about each built-in style it
/// leaves latent, passed to [`add_latent_gallery`], which adds the ones Word's gallery shows
/// (`w:qFormat`, not `w:semiHidden`) to `sheet`: Word writes a style out only once it is used.
/// A file without `w:latentStyles` leaves the sheet as it is.
fn latent_gallery(sheet: &mut StyleSheet, root: &El) {
    let Some(l) = root.child("w:latentStyles") else { return };
    let on = |e: &El, k: &str, default: bool| e.attr(k).map_or(default, |v| !matches!(v.trim(), "0" | "false" | "off"));
    let (quick, hidden) = (on(l, "w:defQFormat", false), on(l, "w:defSemiHidden", false));
    // Without `w:defUIPriority` Word sorts the latent styles at 0, not at their built-in
    // priorities (observed: Subtitle then comes before a Title at 5).
    let priority = l.attr("w:defUIPriority").and_then(u32_of).unwrap_or(0);
    let locked = on(l, "w:defLockedState", false);
    let exceptions: Vec<&El> = l.children("w:lsdException").take(10_000).collect();
    let prio_of = |e: &El| e.attr("w:uiPriority").and_then(u32_of).unwrap_or(priority);
    // A style the file defines without `w:uiPriority` (Word's Normal) takes the latent one.
    for st in sheet.styles.iter_mut().filter(|s| s.priority.is_none()) {
        if let Some(e) = exceptions.iter().find(|e| e.attr("w:name").is_some_and(|n| n.eq_ignore_ascii_case(&st.name))) {
            st.priority = Some(prio_of(e));
        }
    }
    // Each built-in style: the latent defaults, overridden by its own exception if any. Its lock
    // comes too, so Restrict Editing still keeps a locked latent style off. The ones the file keeps
    // out of the gallery come along as well, because a style it shows brings its bases.
    let builtin = StyleSheet::builtin();
    let latent: Vec<LatentStyle> = builtin
        .styles
        .iter()
        .filter(|b| b.kind != StyleKind::Table)
        .map(|b| {
            let e = exceptions.iter().find(|e| e.attr("w:name").is_some_and(|n| n.eq_ignore_ascii_case(&b.name)));
            LatentStyle {
                name: b.name.clone(),
                priority: Some(e.map_or(priority, |e| prio_of(e))),
                locked: e.map_or(locked, |e| on(e, "w:locked", locked)),
                quick: e.map_or(quick, |e| on(e, "w:qFormat", quick)),
                hidden: e.map_or(hidden, |e| on(e, "w:semiHidden", hidden)),
            }
        })
        .collect();
    add_latent_gallery(sheet, &latent);
}

impl Reader<'_> {
    /// An English default the file flags beside a localized one of its kind keeps its flag: the
    /// writer would otherwise flag only the localized style, and Word takes the last one. Only
    /// when it is that last one: the last flagged definition of its kind in the file, a style
    /// defined twice counting by its later definition. The writer keeps the order of first
    /// definitions, so a style of that kind flagged after it in that order (defined first after
    /// the English one, then before its later definition) loses its flag: the English default
    /// stays the last flagged one in the saved file.
    fn keep_english_defaults(&self, root: &El, sheet: &mut StyleSheet) {
        let mut order: Vec<(StyleKind, String)> = Vec::new();
        for s in root.children("w:style").take(10_000) {
            let Some(raw_id) = s.attr("w:styleId").filter(|i| !i.is_empty()) else { continue };
            let id = self.pc.style_id(raw_id);
            order.retain(|(_, o)| *o != id);
            if style_is_default(s) {
                order.push((style_kind(s), id));
            }
        }
        let mut english: Vec<String> = Vec::new();
        for (i, (kind, id)) in order.iter().enumerate() {
            let last = !order[i + 1..].iter().any(|(k, _)| k == kind);
            if last && english_default(*kind, id) {
                english.push(id.clone());
            }
        }
        let flagged: Vec<StyleKind> = sheet.styles.iter().filter(|s| s.default).map(|s| s.kind).collect();
        let mut kept: Vec<(usize, StyleKind)> = Vec::new();
        for (i, st) in sheet.styles.iter_mut().enumerate().filter(|(_, s)| flagged.contains(&s.kind) && english.contains(&s.id)) {
            st.default = true;
            kept.push((i, st.kind));
        }
        for (i, kind) in kept {
            for st in sheet.styles[i + 1..].iter_mut().filter(|s| s.kind == kind) {
                st.default = false;
            }
        }
    }

    /// Whether a style's kept (last) definition is a default table style.
    fn has_default_table_style(&self, root: &El) -> bool {
        let mut defaults: Vec<String> = Vec::new();
        for s in root.children("w:style").take(10_000) {
            let Some(raw_id) = s.attr("w:styleId").filter(|i| !i.is_empty()) else { continue };
            let id = self.pc.style_id(raw_id);
            defaults.retain(|d| *d != id);
            if s.attr("w:type") == Some("table") && style_is_default(s) {
                defaults.push(id);
            }
        }
        !defaults.is_empty()
    }

    /// The default paragraph style must be called `Normal` in our model. A file in another
    /// language names it in that language (`Normale`), and can have another style with the id
    /// `Normal` too, from a template made in English: Word shows it as "[Normal]". Word formats a
    /// paragraph that names no style, or one the file lacks, with the default, and one that names
    /// `Normal`, or a style based on it, with that other style (measured in Word for Windows,
    /// wordcraft#8064). So that one takes a free id, unless the file flags it the default too.
    /// Styles are taken as [`Self::read_styles`] keeps them: a style defined again is its last
    /// definition, and one with no id isn't kept.
    fn call_the_default_paragraph_style_normal(&mut self, root: &El) {
        let mut kept: Vec<(&str, &El)> = Vec::new();
        let mut at: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
        for s in root.children("w:style").take(10_000) {
            let Some(id) = s.attr("w:styleId").filter(|i| !i.is_empty()) else { continue };
            match at.get(id) {
                Some(&i) => kept[i].1 = s,
                None => {
                    at.insert(id, kept.len());
                    kept.push((id, s));
                }
            }
        }
        let normal = at.get("Normal").map(|&i| kept[i].1);
        let paragraph_default = |s: &El| s.attr("w:type").unwrap_or("paragraph") == "paragraph" && style_is_default(s);
        // A character or table style with that id flagged its own kind's default isn't one.
        if normal.is_some_and(paragraph_default) {
            return;
        }
        let Some(id) = kept.iter().find(|&&(_, s)| paragraph_default(s)).map(|(id, _)| *id).filter(|id| *id != "Normal") else {
            return;
        };
        if normal.is_some() {
            // Ten thousand styles take at most ten thousand ids.
            let Some(free) = (0..=10_000).map(|n| format!("Normal{n}")).find(|c| !at.contains_key(c.as_str())) else { return };
            self.pc.alias.insert("Normal".into(), free);
        }
        self.pc.alias.insert(id.to_string(), "Normal".into());
    }

    pub(super) fn read_styles(&mut self, path: &str) -> Result<(), DocxError> {
        /// Largest `w:latentStyles` kept (Word's has ~380 exceptions, ~40 KB).
        const MAX_LATENT_STYLES_XML: usize = 1 << 20;
        let Some(root) = self.xml(path)? else { return Ok(()) };
        self.call_the_default_paragraph_style_normal(&root);
        // Word in other languages names the TOC styles' ids in that language (`toc 1` is `Sumrio1`
        // in Portuguese): they take the engine's ids, which Update Table and the writer's TOC
        // recognise the entries by (#3889). Not when the file or an earlier style has that id.
        let mut taken: Vec<String> = root.children("w:style").take(10_000).filter_map(|s| s.attr("w:styleId")).map(str::to_string).collect();
        for s in root.children("w:style").take(10_000).filter(|s| s.attr("w:type").is_none_or(|t| t == "paragraph")) {
            let (Some(id), Some(name)) = (s.attr("w:styleId"), s.child_val("w:name")) else { continue };
            let canonical = match name.trim().to_ascii_lowercase().as_str() {
                "toc heading" => "TOCHeading".to_string(),
                n => match n.strip_prefix("toc ").and_then(|d| d.parse::<u8>().ok()).filter(|d| (1..=9).contains(d)) {
                    Some(d) => format!("TOC{d}"),
                    None => continue,
                },
            };
            if !taken.contains(&canonical) && !self.pc.alias.contains_key(id) {
                taken.push(canonical.clone());
                self.pc.alias.insert(id.to_string(), canonical);
            }
        }
        let mut sheet = StyleSheet::empty();
        let mut normal_is_default = None;
        sheet.default_para_present = root.child("w:docDefaults").and_then(|dd| dd.child("w:pPrDefault")).is_some();
        if let Some(dd) = root.child("w:docDefaults") {
            if let Some(r) = dd.child("w:rPrDefault").and_then(|d| d.child("w:rPr")) {
                sheet.default_chr = self.pc.rpr(r);
            }
            if let Some(p) = dd.child("w:pPrDefault").and_then(|d| d.child("w:pPr")) {
                sheet.default_para = self.pc.ppr(p).0;
                // Word makes no paragraph a text frame from the document defaults: the sizeless
                // top-left `w:framePr` Apple Pages writes there would put every paragraph, the
                // headers' and footers' included, at the page's corner (#2360).
                sheet.default_para.frame = None;
            }
        }
        if sheet.default_chr.size.is_none() {
            sheet.default_chr.size = Some(10.0);
        }
        // Built-in styles' behaviour (gallery, priority, visibility), written back as is.
        sheet.latent_styles = root.child("w:latentStyles").map(|l| l.to_xml()).filter(|x| x.len() <= MAX_LATENT_STYLES_XML);
        for s in root.children("w:style").take(10_000) {
            let Some(raw_id) = s.attr("w:styleId").filter(|i| !i.is_empty()) else { continue };
            let id = self.pc.style_id(raw_id);
            let kind = style_kind(s);
            if kind == StyleKind::Paragraph && id == "Normal" {
                // Word treats the built-in Normal style as the paragraph default when the file
                // doesn't nominate another style. Keep that fact for an explicitly declared
                // Normal; the gallery later synthesizes a visually identical Normal when the
                // file did not declare one, and that synthetic style is not source provenance.
                normal_is_default = Some(s.attr("w:default").is_none());
            }
            let name = s.child_val("w:name").map(ui_style_name).unwrap_or_else(|| id.clone());
            let r = |n: &str| s.child_val(n).filter(|v| !v.is_empty()).map(|v| self.pc.style_id(v));
            let mut st = Style {
                id: id.clone(),
                name,
                kind,
                based_on: r("w:basedOn").filter(|b| *b != id),
                next: r("w:next"),
                linked: r("w:link"),
                priority: s.child_val("w:uiPriority").and_then(u32_of),
                quick: flag(s, "w:qFormat").unwrap_or(false),
                hidden: flag(s, "w:semiHidden").unwrap_or(false) || flag(s, "w:hidden").unwrap_or(false),
                builtin: !s.attr("w:customStyle").is_some_and(|v| matches!(v.trim(), "1" | "true" | "on")),
                locked: flag(s, "w:locked").unwrap_or(false),
                // Only where the writer couldn't tell from the id (it flags the English ids), but
                // see `keep_english_defaults`.
                default: style_is_default(s) && !english_default(kind, &id),
                ..Default::default()
            };
            let mut old_para = None;
            let mut old_chr = None;
            if let Some(p) = s.child("w:pPr") {
                st.para = self.pc.ppr(p).0;
                if let Some(ch) = p.child("w:pPrChange") {
                    let old = ch.child("w:pPr").map(|o| self.pc.ppr(o).0.formatting()).unwrap_or_default();
                    old_para = Some((self.revision(RevisionKind::Format, ch), old));
                }
            }
            // Word gives its built-in heading styles their outline level whether or not the file
            // writes `w:outlineLvl` (some producers leave it out): "heading 2" is level 2 in the
            // Navigation pane and the table of contents, whatever its id (#4696).
            if kind == StyleKind::Paragraph
                && st.builtin
                && let Some(level) = s.child_val("w:name").and_then(builtin_heading_level)
            {
                if st.para.outline_level.is_none() {
                    st.para.outline_level = Some(level);
                }
                if let Some((_, old)) = &mut old_para
                    && old.outline_level.is_none()
                {
                    old.outline_level = Some(level);
                }
            }
            if let Some(rp) = s.child("w:rPr") {
                st.chr = self.pc.rpr(rp);
                if let Some(ch) = rp.child("w:rPrChange") {
                    let old = ch.child("w:rPr").map(|o| self.pc.rpr(o).formatting()).unwrap_or_default();
                    old_chr = Some((self.revision(RevisionKind::Format, ch), old));
                }
            }
            if kind == StyleKind::Table {
                let parts = self.table_style_parts(s, &mut st);
                st.table = (parts != TableStyleParts::default()).then_some(parts);
            }
            // CT_Style has no `stylePrChange`. Keep its two valid revision carriers separate: a
            // foreign document may attribute paragraph and run changes to different authors.
            if let Some((rev, old)) = old_para {
                st.para_change = PropChange::boxed(rev, old);
            }
            if let Some((rev, old)) = old_chr {
                st.chr_change = PropChange::boxed(rev, old);
            }
            // A style defined twice (some generators write their own Heading 1 after a
            // placeholder one) is the last definition, whole: Word drops the earlier one rather
            // than merging the two (observed with synthetic documents).
            match sheet.styles.iter_mut().find(|s| s.id == id) {
                Some(earlier) => *earlier = st,
                None => sheet.styles.push(st),
            }
        }
        self.keep_english_defaults(&root, &mut sheet);
        self.no_default_table_style = !self.has_default_table_style(&root);
        // Styles that give only a list level take the list from the style they are based on
        // (Heading 3: level 3 of Heading 2's outline list).
        let fixed: Vec<Option<craft_wordmodel::props::NumRef>> = sheet
            .styles
            .iter()
            .map(|s| match s.para.numbering {
                Some(n) if n.num == props::LEVEL_ONLY => {
                    let base = s.based_on.as_deref().and_then(|b| props::chain_list(&sheet, b));
                    base.map(|num| craft_wordmodel::props::NumRef { num, level: n.level })
                }
                other => other,
            })
            .collect();
        for (s, n) in sheet.styles.iter_mut().zip(fixed) {
            s.para.numbering = n;
        }
        if !sheet.styles.iter().any(|style| style.kind == StyleKind::Paragraph && style.default)
            && normal_is_default == Some(true)
            && let Some(normal) = sheet.styles.iter_mut().find(|style| style.kind == StyleKind::Paragraph && style.id == "Normal")
        {
            normal.default = true;
        }
        let old_fixed: Vec<Option<Option<craft_wordmodel::props::NumRef>>> = sheet
            .styles
            .iter()
            .map(|s| {
                s.para_change.as_ref().map(|ch| match ch.old.numbering {
                    Some(n) if n.num == props::LEVEL_ONLY => {
                        let base = s.based_on.as_deref().and_then(|b| props::chain_list(&sheet, b));
                        base.map(|num| craft_wordmodel::props::NumRef { num, level: n.level })
                    }
                    other => other,
                })
            })
            .collect();
        for (s, n) in sheet.styles.iter_mut().zip(old_fixed) {
            if let (Some(ch), Some(n)) = (&mut s.para_change, n) {
                ch.old.numbering = n;
            }
        }
        if sheet.default_para.numbering.is_some_and(|n| n.num == props::LEVEL_ONLY) {
            sheet.default_para.numbering = None;
        }
        // Built-in styles the file leaves latent but shows in Word's gallery.
        latent_gallery(&mut sheet, &root);
        // A producer that never writes `w:qFormat` (LibreOffice) still gets Word's usual gallery.
        if !sheet.styles.iter().any(|s| s.quick) {
            sheet.add_default_gallery();
        }
        self.doc.styles = Arc::new(sheet);
        Ok(())
    }

    /// A table style's table-level formatting and conditional formats. The `wholeTable` region
    /// applies to every cell, so its paragraph and run properties go to the style's own (`st`).
    fn table_style_parts(&self, s: &El, st: &mut Style) -> TableStyleParts {
        let mut t = TableStyleParts::default();
        if let Some(tp) = s.child("w:tblPr") {
            if let Some(b) = tp.child("w:tblBorders") {
                t.borders = Some(self.pc.table_borders(b));
            }
            t.fill = tp.child("w:shd").and_then(|e| self.pc.shd_fill(e));
            t.cell_margins = tp.child("w:tblCellMar").map(props::margins);
            // Only a twips indent (`dxa`, the default) is a length: `nil` is no indent, and `pct`
            // or `auto` have no meaning for an indent (ECMA-376 §17.4.50), so the style sets none.
            // A `w:w` left out is 0 (`CT_TblWidth`), which still overrides a based-on style's.
            t.indent = tp.child("w:tblInd").and_then(|e| match e.attr("w:type").unwrap_or("dxa") {
                "dxa" if e.attr("w:w").is_none() => Some(0.0),
                "dxa" => tw(e, "w:w").map(|i| i.clamp(-1584.0, 1584.0)),
                "nil" => Some(0.0),
                _ => None,
            });
            t.band_size = tp.child_val("w:tblStyleRowBandSize").and_then(u32_of).map(|n| n.min(1000));
            t.col_band_size = tp.child_val("w:tblStyleColBandSize").and_then(u32_of).map(|n| n.min(1000));
        }
        for c in s.children("w:tblStylePr").take(64) {
            let Some(part) = c.attr("w:type").and_then(TablePart::from_ooxml) else { continue };
            let tc = c.child("w:tcPr");
            let ppr = c.child("w:pPr").map(|p| self.pc.ppr(p).0);
            let f = PartFormat {
                chr: c.child("w:rPr").map(|r| self.pc.rpr(r)).unwrap_or_default(),
                fill: tc.and_then(|p| p.child("w:shd")).and_then(|e| self.pc.shd_fill(e)),
                borders: tc.and_then(|p| p.child("w:tcBorders")).map(|b| self.pc.table_borders(b)),
                align: ppr.as_ref().and_then(|p| p.align),
                v_align: tc.and_then(|p| p.child_val("w:vAlign")).map(|v| match v {
                    "center" => VAlign::Center,
                    "bottom" => VAlign::Bottom,
                    _ => VAlign::Top,
                }),
            };
            if part == TablePart::WholeTable {
                // The whole table's paragraph and run properties are the style's own; its
                // borders the table borders.
                if let Some(p) = ppr {
                    st.para.overlay(&p);
                }
                st.chr.overlay(&f.chr);
                if f.fill.is_some() {
                    t.fill = f.fill;
                }
                if let Some(b) = c.child("w:tblPr").and_then(|p| p.child("w:tblBorders")) {
                    t.borders = Some(self.pc.table_borders(b));
                }
                if f.v_align.is_some() {
                    t.regions.insert(part, PartFormat { v_align: f.v_align, ..PartFormat::default() });
                }
            } else {
                t.set_part(part, f);
            }
        }
        t
    }

    pub(super) fn read_numbering(&mut self, path: &str) -> Result<(), DocxError> {
        let Some(root) = self.xml(path)? else { return Ok(()) };
        let mut abstracts = Vec::new();
        let mut links: Vec<(u32, String)> = Vec::new();
        for a in root.children("w:abstractNum").take(10_000) {
            let Some(id) = a.attr("w:abstractNumId").and_then(u32_of) else { continue };
            let mut levels: Vec<Level> = (0..9).map(default_level).collect();
            let mut explicit_levels = [false; 9];
            for l in a.children("w:lvl") {
                let Some(i) = numbering_level_index(l.attr("w:ilvl")) else { continue };
                levels[i] = self.level(l, i);
                explicit_levels[i] = true;
            }
            if let Some(link) = a.child_val("w:numStyleLink") {
                links.push((id, link.to_string()));
            }
            let hex = |v: &str| v.len() == 8 && v.bytes().all(|b| b.is_ascii_hexdigit());
            abstracts.push(AbstractNum {
                id,
                name: a.child_val("w:name").map(str::to_string),
                levels,
                explicit_levels: Some(explicit_levels),
                nsid: a.child_val("w:nsid").filter(|v| hex(v)).map(str::to_ascii_uppercase),
                tmpl: a.child_val("w:tmpl").filter(|v| hex(v)).map(str::to_ascii_uppercase),
                multi_level_type: a
                    .child_val("w:multiLevelType")
                    // `multilevel` is what the writer derives for the nine levels read here.
                    .filter(|v| matches!(*v, "singleLevel" | "hybridMultilevel"))
                    .map(str::to_string),
                restart_after_section_break: a.attr("w15:restartNumberingAfterBreak").is_some_and(|v| matches!(v.trim(), "1" | "true" | "on")),
            });
        }
        let mut nums = Vec::new();
        for n in root.children("w:num").take(10_000) {
            let (Some(id), Some(abs)) = (n.attr("w:numId").and_then(u32_of), n.child_val("w:abstractNumId").and_then(u32_of)) else { continue };
            let (mut start_overrides, mut level_overrides) = (Vec::new(), Vec::new());
            for o in n.children("w:lvlOverride").take(9) {
                let Some(raw_level) = o.attr("w:ilvl") else { continue };
                let Some(lvl) = numbering_level_index(Some(raw_level)) else { continue };
                let lvl = lvl as u8;
                // Only a `w:startOverride` restarts the level, and then at the start of the level
                // this list defines, if it gives one, else at the override's (measured in Word for
                // Windows, wordcraft#7381). A `w:lvl` alone goes on counting with the abstract list.
                let override_start = o.child_val("w:startOverride").and_then(u32_of);
                let own = o.child("w:lvl").and_then(|l| l.child_val("w:start")).and_then(u32_of);
                if let Some(s) = override_start {
                    start_overrides.push((lvl, own.unwrap_or(s)));
                }
                // A whole level definition replaces the abstract list's for this list. One with no
                // start beside a start override takes the override's, as Word does, so a save that
                // writes the level's start keeps it.
                if let Some(l) = o.child("w:lvl") {
                    let mut level = self.level(l, lvl as usize);
                    if let (None, Some(s)) = (own, override_start) {
                        level.start = s;
                    }
                    level_overrides.push((lvl, level));
                }
            }
            nums.push(Num { id, abstract_id: abs, start_overrides, level_overrides });
        }
        // Abstracts that only link to a numbering style take that style's list levels.
        for (aid, style) in links {
            let num = self.doc.styles.get(&self.pc.style_id(&style)).and_then(|s| s.para.numbering).map(|n| n.num);
            let src = num.and_then(|n| nums.iter().find(|x: &&Num| x.id == n)).map(|x| x.abstract_id);
            let source = src
                .filter(|s| *s != aid)
                .and_then(|s| abstracts.iter().find(|a: &&AbstractNum| a.id == s))
                .map(|a| (a.levels.clone(), a.explicit_levels));
            if let (Some((levels, explicit_levels)), Some(a)) = (source, abstracts.iter_mut().find(|a| a.id == aid)) {
                a.levels = levels;
                a.explicit_levels = explicit_levels;
            }
        }
        Arc::make_mut(&mut self.doc.numbering).abstracts = abstracts;
        Arc::make_mut(&mut self.doc.numbering).nums = nums;
        Ok(())
    }

    fn level(&self, l: &El, i: usize) -> Level {
        let mut lv = default_level(i);
        // ISO/IEC 29500-1 §17.9.25: an omitted start is zero. A present but malformed
        // value keeps the reader's existing fallback; authored levels still default to one.
        if l.child("w:start").is_none() {
            lv.start = 0;
        }
        if let Some(s) = l.child_val("w:start").and_then(u32_of) {
            lv.start = s;
        }
        if let Some(f) = l.child_val("w:numFmt") {
            lv.format = NumFormat::from_ooxml(f);
        }
        lv.text = l.child_val("w:lvlText").map(|t| t.chars().take(64).collect()).unwrap_or_default();
        if let Some(j) = l.child_val("w:lvlJc") {
            lv.align = props::align(j);
        }
        if let Some(ind) = l.child("w:pPr").and_then(|p| p.child("w:ind")) {
            if let Some(v) = tw_i16(ind, "w:left").or_else(|| tw_i16(ind, "w:start")) {
                lv.indent = v;
            }
            if let Some(h) = tw_i16(ind, "w:hanging") {
                lv.hanging = h;
            } else if let Some(f) = tw_i16(ind, "w:firstLine") {
                lv.hanging = -f;
            }
        }
        if let Some(r) = l.child("w:rPr") {
            lv.chr = self.pc.rpr(r);
        }
        lv.suffix = match l.child_val("w:suff") {
            Some("space") => LevelSuffix::Space,
            Some("nothing") => LevelSuffix::Nothing,
            _ => LevelSuffix::Tab,
        };
        lv.legal = flag(l, "w:isLgl").unwrap_or(false);
        let restart = l.child_val("w:lvlRestart").and_then(int);
        lv.restart = restart.is_none_or(|v| v != 0);
        lv.restart_after = restart.filter(|v| (1..=9).contains(v)).map(|v| v as u8);
        // The tab stop after the number ("num" tab in the level's paragraph properties).
        lv.tab = l
            .child("w:pPr")
            .and_then(|p| p.child("w:tabs"))
            .and_then(|t| t.children("w:tab").find(|t| t.attr("w:val") == Some("num")))
            .and_then(|t| tw(t, "w:pos"))
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(-1584.0, 1584.0));
        lv.style = l.child_val("w:pStyle").filter(|s| !s.is_empty()).map(|s| self.pc.style_id(s));
        lv
    }
}

/// A level as the file defines it before its own elements: no indents (a level without `w:ind`
/// leaves the label at the paragraph's left edge, as Word shows it), no text.
fn default_level(_i: usize) -> Level {
    Level { indent: 0.0, hanging: 0.0, text: String::new(), ..Level::default() }
}

/// A style's kind from its `w:type` (a paragraph style when it has none).
fn style_kind(s: &El) -> StyleKind {
    match s.attr("w:type").unwrap_or("paragraph") {
        "character" => StyleKind::Character,
        "table" => StyleKind::Table,
        "numbering" => StyleKind::Numbering,
        _ => StyleKind::Paragraph,
    }
}

/// The English id of the default style of its kind, which the writer flags on its own.
fn english_default(kind: StyleKind, id: &str) -> bool {
    matches!(
        (kind, id),
        (StyleKind::Paragraph, "Normal")
            | (StyleKind::Character, "DefaultParagraphFont")
            | (StyleKind::Table, "TableNormal")
            | (StyleKind::Numbering, "NoList")
    )
}
