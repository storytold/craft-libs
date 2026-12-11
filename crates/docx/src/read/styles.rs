use super::{
    AbstractNum, DocxError, El, Level, LevelSuffix, Num, NumFormat, PartFormat, Reader, RevisionKind, Style, StyleKind, StyleSheet, TablePart,
    TableStyleParts, VAlign, flag, int, props, tw, u32_of,
};
use crate::units::tw_i16;
use craft_wordmodel::props::PropChange;
use craft_wordmodel::props::{ParaProps, TextFrame};
use std::collections::HashMap;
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

/// Walk from style `start` up the styles each is based on (`base`, by index) for as long as they
/// are not `seen`, and mark them seen: the styles walked over, and the seen style the walk ended at.
fn unseen_up(base: &[Option<usize>], seen: &mut [bool], start: usize) -> (Vec<usize>, Option<usize>) {
    let mut path = Vec::new();
    let mut cur = Some(start);
    while let Some(c) = cur
        && let Some(seen) = seen.get_mut(c).filter(|seen| !**seen)
    {
        *seen = true;
        path.push(c);
        cur = base.get(c).copied().flatten();
    }
    (path, cur)
}

/// For each style the nearest of the `marked` styles up the styles it is based on, itself first,
/// if there is one. Each style is walked over once, so a cycle of styles ends.
fn nearest_up(base: &[Option<usize>], marked: &[bool]) -> Vec<Option<usize>> {
    let mut found: Vec<Option<usize>> = marked.iter().enumerate().map(|(i, marked)| marked.then_some(i)).collect();
    let mut seen = marked.to_vec();
    for start in 0..base.len() {
        // The walk ends at a style that is marked or whose nearest is known, or else at one of
        // its own: a cycle of styles without a marked one.
        let (path, end) = unseen_up(base, &mut seen, start);
        let nearest = end.and_then(|end| found.get(end).copied().flatten());
        for i in path {
            if let Some(found) = found.get_mut(i) {
                *found = nearest;
            }
        }
    }
    found
}

/// The styles in the order of the file, but each after its `base` (by index). A cycle of styles
/// is entered at its first style in the file, which comes last of them.
fn base_first(base: &[Option<usize>]) -> Vec<usize> {
    let mut order = Vec::with_capacity(base.len());
    let mut seen = vec![false; base.len()];
    for start in 0..base.len() {
        order.extend(unseen_up(base, &mut seen, start).0.into_iter().rev());
    }
    order
}

impl Reader<'_> {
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

    /// A paragraph style's frame takes what it leaves out from the frame its base gives, which has
    /// taken its own before. In a cycle of such styles the first in the file is the last to take:
    /// the style that takes from it takes its frame as the file has it.
    ///
    /// Returns the frame each style gives its paragraphs, by style id: that of the nearest
    /// paragraph style with a frame up its `w:basedOn` styles, itself first, however far up.
    fn inherit_frames(&self, root: &El, sheet: &mut StyleSheet) -> HashMap<String, TextFrame> {
        let framed = |s: &Style| s.kind == StyleKind::Paragraph && s.para.frame.is_some();
        if !sheet.styles.iter().any(framed) {
            return HashMap::new();
        }
        let framed: Vec<bool> = sheet.styles.iter().map(framed).collect();
        let index: HashMap<&str, usize> = sheet.styles.iter().enumerate().map(|(i, s)| (s.id.as_str(), i)).collect();
        let base: Vec<Option<usize>> = sheet.styles.iter().map(|s| s.based_on.as_deref().and_then(|b| index.get(b).copied())).collect();
        // The `w:pPr` of each style's kept (last) definition.
        let mut pprs: Vec<Option<&El>> = vec![None; sheet.styles.len()];
        for s in root.children("w:style").take(10_000) {
            let Some(id) = s.attr("w:styleId").filter(|i| !i.is_empty()).map(|i| self.pc.style_id(i)) else { continue };
            if let Some(ppr) = index.get(id.as_str()).and_then(|i| pprs.get_mut(*i)) {
                *ppr = s.child("w:pPr");
            }
        }
        // The style whose frame each style gives its paragraphs, and the one a paragraph style's
        // own frame takes from: the one whose frame its base gives (never itself, round a cycle).
        let gives = nearest_up(&base, &framed);
        let para_base = |(s, base): (&Style, &Option<usize>)| base.filter(|_| s.kind == StyleKind::Paragraph);
        let takes = sheet.styles.iter().zip(&base).map(para_base).map(|base| gives.get(base?).copied().flatten());
        let takes: Vec<Option<usize>> = takes.enumerate().map(|(i, from)| from.filter(|from| *from != i)).collect();
        for i in base_first(&takes) {
            let Some(ppr) = pprs.get(i).copied().flatten() else { continue };
            let from = takes.get(i).copied().flatten().and_then(|from| sheet.styles.get(from));
            let Some(given) = from.and_then(|s| s.para.frame.clone()) else { continue };
            let Some(st) = sheet.styles.get_mut(i) else { continue };
            props::inherit_frame(ppr, &mut st.para.frame, &given);
            // The style's frame before a tracked change left out what the base gave it too.
            if let Some(change) = st.para_change.as_mut()
                && let Some(old) = ppr.child("w:pPrChange").and_then(|c| c.child("w:pPr"))
            {
                props::inherit_frame(old, &mut change.old.frame, &given);
            }
        }
        let frame = |from: &Option<usize>| sheet.styles.get((*from)?)?.para.frame.clone();
        sheet.styles.iter().zip(&gives).filter_map(|(s, from)| Some((s.id.clone(), frame(from)?))).collect()
    }

    /// Give the frame [`props::PropCtx::ppr`] read into `p` from `ppr` what it leaves out from the
    /// frame the paragraph's style gives it.
    pub(crate) fn inherit_frame(&self, ppr: &El, p: &mut ParaProps) {
        if p.frame.is_none() || self.style_frames.is_empty() {
            return;
        }
        let normal = || self.style_frames.get("Normal");
        let base = match p.style.as_deref() {
            None => normal(),
            // A style the file leaves out is formatted as Normal.
            Some(s) => self.style_frames.get(s).or_else(|| normal().filter(|_| self.doc.styles.get(s).is_none())),
        };
        if let Some(base) = base {
            props::inherit_frame(ppr, &mut p.frame, base);
        }
    }

    pub(super) fn read_styles(&mut self, path: &str) -> Result<(), DocxError> {
        /// Largest `w:latentStyles` kept (Word's has ~380 exceptions, ~40 KB).
        const MAX_LATENT_STYLES_XML: usize = 1 << 20;
        let Some(root) = self.xml(path)? else { return Ok(()) };
        // The default paragraph style must be called `Normal` in our model.
        let has_normal = root.children("w:style").any(|s| s.attr("w:styleId") == Some("Normal"));
        if !has_normal
            && let Some(def) = root.children("w:style").find(|s| s.attr("w:type") == Some("paragraph") && style_is_default(s))
            && let Some(id) = def.attr("w:styleId")
        {
            self.pc.alias.insert(id.to_string(), "Normal".into());
        }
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
            let kind = match s.attr("w:type").unwrap_or("paragraph") {
                "character" => StyleKind::Character,
                "table" => StyleKind::Table,
                "numbering" => StyleKind::Numbering,
                _ => StyleKind::Paragraph,
            };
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
                // Only where the writer couldn't tell from the id (it flags the English ids).
                default: style_is_default(s)
                    && !matches!(
                        (kind, id.as_str()),
                        (StyleKind::Paragraph, "Normal")
                            | (StyleKind::Character, "DefaultParagraphFont")
                            | (StyleKind::Table, "TableNormal")
                            | (StyleKind::Numbering, "NoList")
                    ),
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
        // A producer that never writes `w:qFormat` (LibreOffice) still gets Word's usual gallery.
        if !sheet.styles.iter().any(|s| s.quick) {
            sheet.add_default_gallery();
        }
        // After the gallery, so a style it adds gives the frame of the style it is based on.
        self.style_frames = self.inherit_frames(&root, &mut sheet);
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
                if let Some(s) = o.child_val("w:startOverride").and_then(u32_of) {
                    start_overrides.push((lvl, s));
                } else if let Some(s) = o.child("w:lvl").and_then(|l| l.child_val("w:start")).and_then(u32_of) {
                    start_overrides.push((lvl, s));
                }
                // A whole level definition replaces the abstract list's for this list.
                if let Some(l) = o.child("w:lvl") {
                    level_overrides.push((lvl, self.level(l, lvl as usize)));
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
