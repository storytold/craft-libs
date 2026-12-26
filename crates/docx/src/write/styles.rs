use super::{Level, LevelSuffix, ParaProps, PartRels, Style, StyleKind, TablePart, VAlign, W, Writer, props, xml};
use crate::bullets::{ListId, PictureBullets};
use crate::write::props::open_change;
use craft_wordmodel::Document;
use craft_wordmodel::numbering::Num;
use craft_wordmodel::styles::TableStyleParts;
use std::collections::BTreeSet;

/// Built-in names Word keeps in lower case in styles.xml.
fn file_style_name(name: &str) -> String {
    if let Some((f, _)) = crate::read::LOWER_NAMES.iter().find(|(_, ui)| ui.eq_ignore_ascii_case(name)) {
        return (*f).to_string();
    }
    for (pre, f) in [("Heading ", "heading "), ("TOC ", "toc "), ("Index ", "index ")] {
        if let Some(d) = name.strip_prefix(pre)
            && d.len() == 1
            && d.chars().all(|c| c.is_ascii_digit())
        {
            return format!("{f}{d}");
        }
    }
    name.to_string()
}

pub(super) fn styles_xml(wr: &mut Writer<'_>) -> Vec<u8> {
    let doc = wr.doc;
    let s = &doc.styles;
    let mut w = W::new();
    let ns = xml::body_ns();
    let ns_refs: Vec<(&str, &str)> = ns.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    w.open("w:styles", &ns_refs);
    w.open("w:docDefaults", &[]);
    w.open("w:rPrDefault", &[]);
    w.open("w:rPr", &[]);
    if s.default_chr.size.is_none() {
        // The reader reads an omitted `w:sz` as 10 pt, but the resolver falls back to
        // DEFAULT_FONT_SIZE, so writing nothing would change the size on reopening.
        let mut chr = s.default_chr.clone();
        chr.size = Some(craft_wordmodel::props::DEFAULT_FONT_SIZE);
        props::rpr_inner(&mut w, &chr);
    } else {
        props::rpr_inner(&mut w, &s.default_chr);
    }
    w.close("w:rPr");
    w.close("w:rPrDefault");
    if s.default_para_present || s.default_para != craft_wordmodel::props::ParaProps::default() {
        w.open("w:pPrDefault", &[]);
        w.open("w:pPr", &[]);
        props::ppr_inner(&mut w, &s.default_para, false, None);
        w.close("w:pPr");
        w.close("w:pPrDefault");
    }
    w.close("w:docDefaults");
    if let Some(latent) = s.latent_styles.as_deref() {
        w.raw(latent);
    }
    // Kinds whose default style the file named (`w:default`); the English ids stand in otherwise.
    let flagged: Vec<StyleKind> = s.styles.iter().filter(|st| st.default).map(|st| st.kind).collect();
    for st in &s.styles {
        style_xml(wr, &mut w, st, &flagged);
    }
    if missing_comment_reference_style(doc) {
        comment_reference_style_xml(&mut w, s);
    }
    w.close("w:styles");
    w.into_bytes()
}

/// Comment reference runs name `CommentReference` when the document has no "annotation
/// reference" character style (`story::section::comment_reference_style`). True when that id
/// would then name no style, so `styles.xml` needs a definition for it.
fn missing_comment_reference_style(doc: &Document) -> bool {
    !doc.comments.is_empty()
        && !doc
            .styles
            .styles
            .iter()
            .any(|st| st.id == "CommentReference" || (st.kind == StyleKind::Character && st.name.eq_ignore_ascii_case("annotation reference")))
}

/// Word's built-in "annotation reference" character style, without formatting of its own.
fn comment_reference_style_xml(w: &mut W, s: &craft_wordmodel::styles::StyleSheet) {
    w.open("w:style", &[("w:type", "character"), ("w:styleId", "CommentReference")]);
    w.val("w:name", "annotation reference");
    if s.styles.iter().any(|st| st.kind == StyleKind::Character && st.id == "DefaultParagraphFont") {
        w.val("w:basedOn", "DefaultParagraphFont");
    }
    w.val("w:uiPriority", "99");
    w.empty("w:semiHidden", &[]);
    w.empty("w:unhideWhenUsed", &[]);
    w.close("w:style");
}

/// One `w:style` element. A tracked change of its paragraph/run properties is nested in the
/// corresponding property element as `w:pPrChange` / `w:rPrChange`.
/// A table style's own table properties (`w:tblPr`), in ECMA-376 order.
fn table_style_tblpr(w: &mut W, t: &TableStyleParts) {
    if t.borders.is_none() && t.cell_margins.is_none() && t.indent.is_none() && t.band_size.is_none() && t.col_band_size.is_none() {
        return;
    }
    w.open("w:tblPr", &[]);
    if let Some(n) = t.band_size {
        w.val("w:tblStyleRowBandSize", &n.min(1000).to_string());
    }
    if let Some(n) = t.col_band_size {
        w.val("w:tblStyleColBandSize", &n.min(1000).to_string());
    }
    // Kept even at 0: Word places a table whose style chain sets no indent differently.
    if let Some(i) = t.indent {
        w.empty("w:tblInd", &[("w:w", &crate::units::twips(i)), ("w:type", "dxa")]);
    }
    if let Some(b) = &t.borders {
        props::borders(w, "w:tblBorders", b, Some("w:insideH"), &[]);
    }
    if let Some(m) = &t.cell_margins {
        props::margins(w, "w:tblCellMar", m);
    }
    w.close("w:tblPr");
}

fn style_xml(wr: &mut Writer<'_>, w: &mut W, st: &Style, flagged: &[StyleKind]) {
    let ty = match st.kind {
        StyleKind::Paragraph => "paragraph",
        StyleKind::Character => "character",
        StyleKind::Table => "table",
        StyleKind::Numbering => "numbering",
    };
    let english_default = matches!(
        (st.kind, st.id.as_str()),
        (StyleKind::Paragraph, "Normal")
            | (StyleKind::Character, "DefaultParagraphFont")
            | (StyleKind::Table, "TableNormal")
            | (StyleKind::Numbering, "NoList")
    );
    let normal_is_explicitly_off = st.kind == StyleKind::Paragraph && st.id == "Normal" && !st.default && flagged.contains(&StyleKind::Paragraph);
    let is_default = st.default || (english_default && !flagged.contains(&st.kind) && !normal_is_explicitly_off);
    let mut a = vec![("w:type", ty), ("w:styleId", st.id.as_str())];
    if normal_is_explicitly_off {
        // Preserve a model where Normal is explicitly not default. Without this, the fallback
        // `english_default` marker makes the reader infer a change on round trip.
        a.push(("w:default", "0"));
    } else if is_default {
        a.push(("w:default", "1"));
    }
    if !st.builtin {
        a.push(("w:customStyle", "1"));
    }
    w.open("w:style", &a);
    w.val("w:name", &file_style_name(if st.name.is_empty() { &st.id } else { &st.name }));
    if let Some(b) = &st.based_on {
        w.val("w:basedOn", b);
    }
    if let Some(b) = &st.next {
        w.val("w:next", b);
    }
    if let Some(b) = &st.linked {
        w.val("w:link", b);
    }
    if let Some(p) = st.priority {
        w.val("w:uiPriority", &p.to_string());
    }
    if st.hidden {
        w.empty("w:semiHidden", &[]);
        w.empty("w:unhideWhenUsed", &[]);
    }
    if st.quick {
        w.empty("w:qFormat", &[]);
    }
    if st.locked {
        w.empty("w:locked", &[]);
    }
    style_property_xml(wr, w, st);
    if let Some(t) = &st.table {
        table_style_tblpr(w, t);
        // The conditional formatting parts (ECMA-376 §17.7.6): paragraph and run properties,
        // then cell borders, shading and vertical alignment. The whole table's text formatting
        // is the style's own (above).
        for part in TablePart::ALL {
            let f = t.part(part);
            let ppr = ParaProps { align: f.align, ..ParaProps::default() };
            let has_rpr = props::has_rpr(&f.chr);
            // The whole table's borders are its table borders (`w:tblPr` above).
            let borders = f.borders.filter(|_| part != TablePart::WholeTable);
            let has_tc = f.fill.is_some() || borders.is_some() || f.v_align.is_some();
            if !has_rpr && !has_tc && f.align.is_none() {
                continue;
            }
            w.open("w:tblStylePr", &[("w:type", part.ooxml())]);
            if f.align.is_some() {
                w.open("w:pPr", &[]);
                props::ppr_inner(w, &ppr, false, None);
                w.close("w:pPr");
            }
            if has_rpr {
                w.open("w:rPr", &[]);
                props::rpr_inner(w, &f.chr);
                w.close("w:rPr");
            }
            if has_tc {
                w.open("w:tcPr", &[]);
                if let Some(bs) = borders {
                    props::borders(w, "w:tcBorders", &bs, Some("w:insideH"), &[]);
                }
                if let Some(c) = f.fill {
                    w.empty("w:shd", &[("w:val", "clear"), ("w:color", "auto"), ("w:fill", &c.hex())]);
                }
                if let Some(v) = f.v_align {
                    w.val(
                        "w:vAlign",
                        match v {
                            VAlign::Top => "top",
                            VAlign::Center => "center",
                            VAlign::Bottom => "bottom",
                        },
                    );
                }
                w.close("w:tcPr");
            }
            w.close("w:tblStylePr");
        }
    }
    w.close("w:style");
}

fn style_property_xml(wr: &mut Writer<'_>, w: &mut W, st: &Style) {
    let para_change = st.para_change.as_deref().filter(|ch| ch.old.formatting() != st.para.formatting());
    if (!st.para.is_empty() || para_change.is_some()) && st.kind != StyleKind::Character {
        w.open("w:pPr", &[]);
        let mut ppr = st.para.clone();
        if ppr.align == Some(craft_wordmodel::props::Align::Justify) && ppr.kashida.is_none() {
            let mut probe = ppr.clone();
            probe.style = Some(st.id.clone());
            ppr.kashida = Some(wr.styles().resolve_para(&probe).kashida);
        }
        props::ppr_inner(w, &ppr, false, None);
        if let Some(ch) = para_change {
            let a = wr.change_attrs(ch.rev);
            open_change(w, "w:pPrChange", &a);
            w.open("w:pPr", &[]);
            props::ppr_inner(w, &ch.old, false, None);
            w.close("w:pPr");
            w.close("w:pPrChange");
        }
        w.close("w:pPr");
    }
    let run_change = st.chr_change.as_deref().filter(|ch| ch.old.formatting() != st.chr.formatting());
    if (props::has_rpr(&st.chr) || run_change.is_some()) && st.kind != StyleKind::Numbering {
        w.open("w:rPr", &[]);
        props::rpr_inner(w, &st.chr);
        if let Some(ch) = run_change {
            let a = wr.change_attrs(ch.rev);
            open_change(w, "w:rPrChange", &a);
            w.open("w:rPr", &[]);
            props::rpr_inner(w, &ch.old);
            w.close("w:rPr");
            w.close("w:rPrChange");
        }
        w.close("w:rPr");
    }
}

/// `word/numbering.xml`, with what its picture bullets relate to added to `rels`. Only the lists
/// `used` have their picture bullets (`None`: every list): each takes from what the document's
/// embedded objects may fill.
pub(super) fn numbering_xml(wr: &mut Writer<'_>, rels: &mut PartRels, used: Option<&BTreeSet<u32>>) -> Vec<u8> {
    let doc = wr.doc;
    let mut w = W::new();
    let ns = xml::body_ns();
    let ns_refs: Vec<(&str, &str)> = ns.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    w.open("w:numbering", &ns_refs);
    // First in the part (CT_Numbering's order). One whose picture is gone isn't written, nor named
    // by any level; one no level shows any more isn't either.
    let mut pictures = PictureBullets::parse(doc);
    let is_used = |num: &Num| used.is_none_or(|used| used.contains(&num.id));
    let abstracts: BTreeSet<u32> = doc.numbering.nums.iter().filter(|n| is_used(n)).map(|n| n.abstract_id).collect();
    let abstract_used = |id: u32| used.is_none() || abstracts.contains(&id);
    let of_abstracts = doc.numbering.abstracts.iter().filter(|a| abstract_used(a.id));
    let of_abstracts = of_abstracts.flat_map(|a| a.levels.iter().enumerate().filter_map(|(i, l)| pictures.of(ListId::Abstract(a.id), i, l)));
    let of_nums = doc.numbering.nums.iter().filter(|n| is_used(n));
    let of_nums = of_nums.flat_map(|n| n.level_overrides.iter().filter_map(|(i, l)| pictures.of_num(n, (*i).min(8) as usize, l)));
    let shown: BTreeSet<u32> = of_abstracts.chain(of_nums).collect();
    pictures.bullets.retain(|id, b| {
        let xml = if shown.contains(id) { wr.embedded_xml(b, rels, None) } else { None };
        if let Some(xml) = &xml {
            w.raw(xml);
        }
        xml.is_some()
    });
    let written = |id: &u32| pictures.bullets.contains_key(id);
    let mut nsids: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for a in &doc.numbering.abstracts {
        let id = a.id.to_string();
        let mut attrs = vec![("w:abstractNumId", id.as_str())];
        if a.restart_after_section_break {
            attrs.push(("w15:restartNumberingAfterBreak", "1"));
        }
        w.open("w:abstractNum", &attrs);
        // CT_AbstractNum order: nsid, multiLevelType, tmpl, name… A copied definition repeats
        // its source's nsid; only the first keeps it, so Word doesn't take them for one list.
        if let Some(n) = a.nsid.as_deref().filter(|n| nsids.insert(n)) {
            w.val("w:nsid", n);
        }
        let derived = if a.levels.len() > 1 { "multilevel" } else { "singleLevel" };
        w.val("w:multiLevelType", a.multi_level_type.as_deref().unwrap_or(derived));
        if let Some(t) = &a.tmpl {
            w.val("w:tmpl", t);
        }
        if let Some(n) = &a.name {
            w.val("w:name", n);
        }
        for (i, l) in a.levels.iter().take(9).enumerate() {
            write_level(&mut w, i, l, pictures.of(ListId::Abstract(a.id), i, l).filter(written));
        }
        w.close("w:abstractNum");
    }
    for n in &doc.numbering.nums {
        w.open("w:num", &[("w:numId", &n.id.to_string())]);
        w.val("w:abstractNumId", &n.abstract_id.to_string());
        for lvl in 0..9u8 {
            let start = n.start_overrides.iter().find(|(l, _)| (*l).min(8) == lvl).map(|(_, s)| *s);
            let level = n.level_overrides.iter().find(|(l, _)| (*l).min(8) == lvl).map(|(_, l)| l);
            if start.is_none() && level.is_none() {
                continue;
            }
            w.open("w:lvlOverride", &[("w:ilvl", &lvl.to_string())]);
            if let Some(start) = start {
                w.val("w:startOverride", &start.to_string());
            }
            if let Some(level) = level {
                write_level(&mut w, lvl as usize, level, pictures.of_num(n, lvl as usize, level).filter(written));
            }
            w.close("w:lvlOverride");
        }
        w.close("w:num");
    }
    w.close("w:numbering");
    w.into_bytes()
}

/// One `w:lvl` (list level `i`), showing picture bullet `picture` if any.
fn write_level(w: &mut W, i: usize, l: &Level, picture: Option<u32>) {
    w.open("w:lvl", &[("w:ilvl", &i.to_string())]);
    w.val("w:start", &l.start.to_string());
    w.val("w:numFmt", l.format.ooxml());
    if !l.restart {
        w.val("w:lvlRestart", "0");
    } else if let Some(k) = l.restart_after.filter(|k| (1..=9).contains(k)) {
        w.val("w:lvlRestart", &k.to_string());
    }
    if let Some(s) = &l.style {
        w.val("w:pStyle", s);
    }
    if l.legal {
        w.empty("w:isLgl", &[]);
    }
    match l.suffix {
        LevelSuffix::Tab => {}
        LevelSuffix::Space => w.val("w:suff", "space"),
        LevelSuffix::Nothing => w.val("w:suff", "nothing"),
    }
    w.val("w:lvlText", &l.text);
    if let Some(id) = picture {
        w.val("w:lvlPicBulletId", &id.to_string());
    }
    w.val("w:lvlJc", props::align_val(l.align));
    w.open("w:pPr", &[]);
    if let Some(t) = l.tab.filter(|t| t.is_finite()) {
        w.open("w:tabs", &[]);
        w.empty("w:tab", &[("w:val", "num"), ("w:pos", &crate::units::twips(t.clamp(-1584.0, 1584.0)))]);
        w.close("w:tabs");
    }
    let ind = crate::units::twips(l.indent);
    if l.hanging >= 0.0 {
        w.empty("w:ind", &[("w:left", &ind), ("w:hanging", &crate::units::twips(l.hanging))]);
    } else {
        w.empty("w:ind", &[("w:left", &ind), ("w:firstLine", &crate::units::twips(-l.hanging))]);
    }
    w.close("w:pPr");
    props::rpr(w, &l.chr);
    w.close("w:lvl");
}
