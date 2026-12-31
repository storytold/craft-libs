use super::bibliography::{bibliography_props_xml, bibliography_xml};
use super::settings::{
    ANONYMOUS_INITIALS, annotation_author, app_xml, core_xml, note_id_base, notes_part, settings_xml, theme_xml, write_comment_ids,
};
use super::styles::{numbering_xml, styles_xml};
use super::{
    BTreeMap, Blocks, CT_WML, Document, DocxError, Flavor, HashMap, HashSet, MAX_VBA_RELATED, PartRels, VBA_PROJECT_PART, VBA_RELATED, W,
    WriteOptions, Writer, embed, glossary, mail_merge, rt, settings_merge, watermark, xml,
};
use crate::package::{FONT_TABLE_PART, MAX_ENTRIES, MAX_PART, MAX_TOTAL};

/// What the reader accepts of a package: over any of these it refuses the document, or leaves a
/// part of it out.
struct ReadLimits {
    /// Zip entries.
    entries: usize,
    /// Bytes of one part, and of all of them.
    part: u64,
    total: u64,
    /// XML elements of one part, and of all of them.
    elements: usize,
    elements_total: usize,
    /// A relationships part.
    rels: craft_xml::Limits,
}

const READ_LIMITS: ReadLimits = ReadLimits {
    entries: MAX_ENTRIES,
    part: MAX_PART,
    total: MAX_TOTAL,
    elements: xml::MAX_ELEMENTS,
    elements_total: xml::MAX_ELEMENTS_TOTAL,
    // `craft_opc::Rels` reads with the defaults.
    rels: craft_xml::Limits::DEFAULT,
};

impl ReadLimits {
    /// An error when the reader would refuse a package of `parts`, or leave out a part of the
    /// document. `kept` names the parts written back as the file had them: what the reader leaves
    /// out of those is kept all the same, so their elements are not counted. A document that opened
    /// with such a part can always be saved again.
    fn hold(&self, parts: &[(String, Vec<u8>)], kept: &HashSet<String>) -> Result<(), DocxError> {
        if parts.len() > self.entries {
            return Err(too_large(&format!("it would have more than {} parts", self.entries)));
        }
        if let Some((name, _)) = parts.iter().find(|(_, b)| b.len() as u64 > self.part) {
            return Err(too_large(&format!("{name} would be larger than {} bytes", self.part)));
        }
        if parts.iter().map(|(_, b)| b.len() as u64).sum::<u64>() > self.total {
            return Err(too_large(&format!("its parts would be larger than {} bytes in all", self.total)));
        }
        if let Some((name, _)) = parts.iter().find(|(name, b)| name.ends_with(".rels") && !xml::within(b, self.rels)) {
            return Err(too_large(&format!("{name} would have too many relationships")));
        }
        let read = || parts.iter().filter(|(name, _)| !kept.contains(name)).map(|(name, b)| (name, b.as_slice(), times_read(name)));
        // An element takes at least four bytes (`<a/>`), so all but huge documents need no count.
        if read().map(|(_, b, times)| b.len() / 4 * times).sum::<usize>() <= self.elements.min(self.elements_total) {
            return Ok(());
        }
        let mut left = self.elements_total;
        for (name, b, times) in read().filter(|(.., times)| *times > 0) {
            let rest = xml::count_within(b, xml::limits(self.elements)).and_then(|n| left.checked_sub(n * times));
            left = rest.ok_or_else(|| too_large(&format!("{name} would have too many XML elements")))?;
        }
        Ok(())
    }
}

/// How many times the reader parses the part `name`, one this writer made from the model: each time
/// counts against its element budget for the package.
fn times_read(name: &str) -> usize {
    match name {
        // The colour mapping comes first, then the settings.
        "word/settings.xml" => 2,
        // The bibliography, looked at again among the custom XML to keep.
        "customXml/item1.xml" => 2,
        "[Content_Types].xml" | "customXml/itemProps1.xml" => 0,
        // A glossary's blocks are read with the main document's styles and lists.
        _ if name.starts_with("word/glossaryStyles") || name.starts_with("word/glossaryNumbering") => 0,
        _ => usize::from(name.ends_with(".xml")),
    }
}

/// The error of a save that would write a file the reader refuses.
pub(crate) fn too_large(why: &str) -> DocxError {
    DocxError::Limit(format!("the document is too large to save in this format, because the file could not be opened again: {why}"))
}

/// The parts of the package [`write_as`] zips, in order, `[Content_Types].xml` first: (part name
/// without the leading `/`, bytes).
///
/// A package the reader would refuse is written again without splitting runs by direction, and is
/// an error when it is still over the reader's limits: the caller must not report it as saved.
pub(crate) fn write_parts(doc: &Document, flavor: Flavor, options: WriteOptions) -> Result<Vec<(String, Vec<u8>)>, DocxError> {
    write_parts_within(doc, flavor, options, &READ_LIMITS)
}

/// [`write_parts`] without splitting runs by direction, for a format with less room than a package.
pub(crate) fn write_parts_unsplit(doc: &Document, flavor: Flavor, options: WriteOptions) -> Result<Vec<(String, Vec<u8>)>, DocxError> {
    unsplit_within(doc, flavor, options, &READ_LIMITS)
}

fn write_parts_within(doc: &Document, flavor: Flavor, options: WriteOptions, limits: &ReadLimits) -> Result<Vec<(String, Vec<u8>)>, DocxError> {
    let (parts, kept) = package_parts(doc, flavor, options, true)?;
    let Err(over) = limits.hold(&parts, &kept) else { return Ok(parts) };
    drop((parts, kept));
    log::warn!("docx: {over}; trying without splitting runs by direction");
    unsplit_within(doc, flavor, options, limits)
}

fn unsplit_within(doc: &Document, flavor: Flavor, options: WriteOptions, limits: &ReadLimits) -> Result<Vec<(String, Vec<u8>)>, DocxError> {
    let (parts, kept) = package_parts(doc, flavor, options, false)?;
    limits.hold(&parts, &kept)?;
    Ok(parts)
}

/// The parts for [`write_parts`], and the names of those written back as the file had them. Runs are
/// split where their direction changes when `split_directions`: that only tells other programs how
/// to order the text, which is the same without it.
fn package_parts(
    doc: &Document,
    flavor: Flavor,
    options: WriteOptions,
    split_directions: bool,
) -> Result<(Vec<(String, Vec<u8>)>, HashSet<String>), DocxError> {
    // A checkbox SDT has no radio-group semantics. Never silently turn mutually exclusive
    // choices into independently editable boxes.
    if doc.has_radio_controls() && !options.flatten_radio_controls {
        return Err(DocxError::RadioControls);
    }
    // Theme font slots are written while they name the run's font in this theme.
    let _theme_fonts = super::props::ThemeFontsGuard::set(&doc.settings.major_font, &doc.settings.minor_font);
    // A range field must be whole in the file: drop markers that lost their partner in editing.
    let balanced;
    let doc = if doc.has_unbalanced_field_ranges() {
        let mut d = doc.clone();
        d.balance_field_ranges();
        balanced = d;
        &balanced
    } else {
        doc
    };
    let txbx_links: HashMap<u32, (u32, u32)> = doc
        .text_box_chains()
        .iter()
        .enumerate()
        .flat_map(|(n, c)| c.iter().enumerate().map(move |(seq, id)| (*id, (n as u32 + 1, seq as u32))))
        .collect();
    let mut embeds = embed::EmbedWriter::new(doc);
    // The glossary: kept verbatim while its entries are as read and its parts were kept, else
    // written from the model (before the notes: references its entries hold are collected too).
    // When the privacy settings ask for changes, its kept parts are written without the names and
    // dates of its tracked changes and comments (#3692), or from the model if they can't be.
    let (names, dates) = (doc.settings.remove_personal_info, doc.settings.remove_date_time);
    let regenerate_glossary =
        glossary::edited(doc) || (!doc.glossary.is_empty() && !embeds.kept_glossary()) || ((names || dates) && !embeds.scrub_glossary(names, dates));
    if regenerate_glossary {
        embeds.drop_glossary = true;
    }
    let mut wr = Writer {
        eq_number: 0,
        doc,
        media_files: BTreeMap::new(),
        bookmarks: HashMap::new(),
        ids: super::AnnotationIds::new(doc),
        comment_replies: super::CommentReplyAnchors::new(doc, &txbx_links, regenerate_glossary),
        open_moves: Vec::new(),
        // Fresh drawing ids start past the shapes' own (connectors refer to those).
        docpr: doc.next_shape_id().saturating_sub(1),
        shape_ids: std::collections::HashSet::new(),
        z: 0,
        zmap: BTreeMap::new(),
        anchor_z: 0,
        footnotes: Vec::new(),
        endnotes: Vec::new(),
        numbered_notes: std::collections::HashSet::new(),
        hf: Vec::new(),
        linked_headers: Default::default(),
        wm_header: (0..=u32::MAX).rev().find(|id| !doc.parts.contains_key(id)).unwrap_or(u32::MAX),
        pending_watermark: None,
        para_ids: HashMap::new(),
        trailing_para_id: None,
        pending_mark: None,
        current_note: None,
        note_marks: Default::default(),
        toc_hold_end: false,
        toc_field: None,
        toc_begin_here: false,
        toc_end_here: false,
        inline_controls: Vec::new(),
        used_media: Default::default(),
        boxes: craft_wordmodel::BoxBudget::default(),
        written_boxes: std::collections::HashSet::new(),
        split_directions,
        embeds,
        txbx_links,
        box_del: None,
        group_del: None,
    };
    (wr.z, wr.zmap) = super::stacking(doc);
    wr.assign_media();
    wr.embeds.reserve_media(wr.media_files.values());
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    let mut overrides: Vec<(String, String)> = Vec::new();
    let mut rels = PartRels::default();
    let mut root = PartRels::default();
    let ns = xml::body_ns();
    let ns_refs: Vec<(&str, &str)> = ns.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();

    // Comments get paragraph ids before any story is written.
    let mut comment_paras: Vec<(u32, String)> = Vec::new();
    for (i, (cid, c)) in doc.comments.iter().enumerate() {
        let Some(part) = doc.parts.get(&c.part) else { continue };
        let pid = format!("{:08X}", 0x1000_0000u32 + i as u32 + 1);
        // A comment that doesn't end in a paragraph puts its id on the one added after it.
        if let Some(last) = part.blocks.last().and_then(|b| b.as_para()) {
            wr.para_ids.insert(last as *const _ as usize, pid.clone());
        }
        comment_paras.push((*cid, pid));
    }

    let body = write_document_body(doc, &mut wr, &mut rels, &ns_refs);

    // Headers and footers (discovered while writing sections).
    let mut done = 0;
    while let Some((id, file, footer)) = wr.hf.get(done).cloned() {
        done += 1;
        let mut prels = PartRels::default();
        let mut w = W::new();
        let tag = if footer { "w:ftr" } else { "w:hdr" };
        w.open(tag, &ns_refs);
        let blocks: Blocks = doc.parts.get(&id).map(|p| p.blocks.clone()).unwrap_or_default();
        // The watermark goes in every header, at the start of its first paragraph.
        wr.pending_watermark = match &doc.settings.watermark {
            Some(wm) if !footer => watermark::run(wm, done, &doc.last_section),
            _ => None,
        };
        wr.blocks(&mut w, &blocks, &mut prels, false, 0);
        // Always taken: the story ends with a top-level paragraph.
        wr.pending_watermark = None;
        w.close(tag);
        push_part(
            &mut entries,
            &mut overrides,
            &format!("word/{file}"),
            w.into_bytes(),
            &format!("{CT_WML}{}+xml", if footer { "footer" } else { "header" }),
            prels,
        );
    }

    if wr.embeds.drop_glossary {
        wr.glossary(&mut entries, &mut overrides, &mut rels);
    }

    write_notes(doc, &ns_refs, &mut wr, &mut entries, &mut overrides, &mut rels);

    write_comments(doc, &comment_paras, &ns_refs, &mut wr, &mut entries, &mut overrides, &mut rels);

    rels.add(rt::STYLES, "styles.xml", false);
    push_part(&mut entries, &mut overrides, "word/styles.xml", styles_xml(&mut wr), &format!("{CT_WML}styles+xml"), PartRels::default());
    if !doc.numbering.nums.is_empty() || !doc.numbering.abstracts.is_empty() {
        rels.add(rt::NUMBERING, "numbering.xml", false);
        push_part(&mut entries, &mut overrides, "word/numbering.xml", numbering_xml(doc), &format!("{CT_WML}numbering+xml"), PartRels::default());
    }
    rels.add(rt::SETTINGS, "settings.xml", false);
    let (settings, settings_rels) = write_settings(doc, &wr, options)?;
    push_part(&mut entries, &mut overrides, "word/settings.xml", settings, &format!("{CT_WML}settings+xml"), settings_rels);
    rels.add(rt::THEME, "theme/theme1.xml", false);
    push_part(
        &mut entries,
        &mut overrides,
        "word/theme/theme1.xml",
        theme_xml(doc),
        "application/vnd.openxmlformats-officedocument.theme+xml",
        PartRels::default(),
    );

    // The file's own font table, else one naming the fonts the document uses.
    if !wr.embeds.font_table(&mut rels)
        && let Some(table) = super::font_table::font_table_xml(doc)
    {
        rels.add(rt::FONT_TABLE, "fontTable.xml", false);
        push_part(&mut entries, &mut overrides, FONT_TABLE_PART, table, &format!("{CT_WML}fontTable+xml"), PartRels::default());
    }

    // Media referenced by some drawing (orphan parts would make the package suspect).
    let mut media_types: BTreeMap<String, &str> = BTreeMap::new();
    for (key, file) in &wr.media_files {
        if !wr.used_media.contains(key) {
            continue;
        }
        if let Some(bytes) = doc.media.get(key) {
            let ext = file.rsplit('.').next().unwrap_or("bin").to_ascii_lowercase();
            media_types.insert(ext, content_type_for(file));
            entries.push((format!("word/media/{file}"), bytes.to_vec()));
        }
    }

    wr.embeds.custom_xml_rels("D", &mut rels);
    wr.embeds.custom_xml_rels("P", &mut root);
    wr.embeds.unmodelled_rels("D", &mut rels);
    wr.embeds.unmodelled_rels("P", &mut root);
    // Parts of embedded objects and custom XML stores kept from the file.
    let mut kept: HashSet<String> = HashSet::new();
    for (name, bytes, ct, prels) in std::mem::take(&mut wr.embeds.parts) {
        kept.insert(name.clone());
        push_part(&mut entries, &mut overrides, &name, bytes, &ct, prels);
    }

    // The macro project and the parts it relates to (VBA data, signatures…), verbatim. A
    // macro-free package can't hold them (Word drops them too).
    if let Some(vba) = doc.passthrough.get(VBA_PROJECT_PART).filter(|b| !b.is_empty()) {
        if flavor.macros() {
            let mut vba_rels = PartRels::default();
            let manifest = doc.passthrough.get(VBA_RELATED).map(|m| String::from_utf8_lossy(m).into_owned()).unwrap_or_default();
            let mut written: Vec<String> = Vec::new();
            for line in manifest.lines().take(MAX_VBA_RELATED) {
                let mut f = line.split('\t');
                let (Some(kind), Some(path), Some(ct), None) = (f.next(), f.next(), f.next(), f.next()) else { continue };
                let Some(target) = path.strip_prefix("word/").filter(|t| !t.is_empty()) else { continue };
                let Some(bytes) = doc.passthrough.get(path) else { continue };
                let ours = written.iter().any(|w| w.eq_ignore_ascii_case(path));
                // Never shadow a part this writer produces (a hostile relationship may point at one).
                let clash = path.eq_ignore_ascii_case("word/document.xml")
                    || path.eq_ignore_ascii_case(VBA_PROJECT_PART)
                    || path.to_ascii_lowercase().ends_with(".rels")
                    || entries.iter().any(|(n, _)| n.eq_ignore_ascii_case(path));
                if clash && !ours {
                    continue;
                }
                // A relative reference whose first segment has a colon would read as a URI scheme.
                let target = if target.split('/').next().is_some_and(|seg| seg.contains(':')) { format!("./{target}") } else { target.to_string() };
                vba_rels.add(kind, &target, false);
                if !ours {
                    push_part(&mut entries, &mut overrides, path, bytes.to_vec(), ct, PartRels::default());
                    kept.insert(path.to_string());
                    written.push(path.to_string());
                }
            }
            rels.add(rt::VBA_PROJECT, "vbaProject.bin", false);
            push_part(&mut entries, &mut overrides, VBA_PROJECT_PART, vba.to_vec(), "application/vnd.ms-office.vbaProject", vba_rels);
        } else {
            log::warn!("docx: {flavor:?} can't hold macros; the VBA project is left out");
        }
    }

    // Bibliography sources: Word looks for their data store among the main part's relationships,
    // not the package's, and shows no sources when it is related from `_rels/.rels`.
    if !doc.sources.is_empty() {
        rels.add(rt::CUSTOM_XML, "../customXml/item1.xml", false);
    }
    // Main part goes first in the zip after content types.
    entries.insert(0, ("word/document.xml".into(), body));
    overrides.insert(0, ("/word/document.xml".into(), flavor.main_content_type().into()));
    entries.insert(1, ("word/_rels/document.xml.rels".into(), rels.xml()));

    // Package-level parts.
    root.add(rt::OFFICE_DOC, "word/document.xml", false);
    root.add(rt::CORE, "docProps/core.xml", false);
    root.add(rt::APP, "docProps/app.xml", false);
    entries.push(("docProps/core.xml".into(), core_xml(doc)));
    overrides.push(("/docProps/core.xml".into(), "application/vnd.openxmlformats-package.core-properties+xml".into()));
    entries.push(("docProps/app.xml".into(), app_xml(doc)));
    overrides.push(("/docProps/app.xml".into(), "application/vnd.openxmlformats-officedocument.extended-properties+xml".into()));
    if !doc.custom_props.is_empty() {
        root.add(rt::CUSTOM, "docProps/custom.xml", false);
        entries.push(("docProps/custom.xml".into(), crate::custom::write(&doc.custom_props)));
        overrides.push(("/docProps/custom.xml".into(), "application/vnd.openxmlformats-officedocument.custom-properties+xml".into()));
    }
    if !doc.sources.is_empty() {
        let mut item_rels = PartRels::default();
        item_rels.add(rt::CUSTOM_XML_PROPS, "itemProps1.xml", false);
        // Word discovers the bibliography store when its data part uses the default XML type.
        entries.push(("customXml/_rels/item1.xml.rels".into(), item_rels.xml()));
        entries.push(("customXml/item1.xml".into(), bibliography_xml(doc)));
        push_part(
            &mut entries,
            &mut overrides,
            "customXml/itemProps1.xml",
            bibliography_props_xml(),
            "application/vnd.openxmlformats-officedocument.customXmlProperties+xml",
            PartRels::default(),
        );
    }
    entries.insert(0, ("_rels/.rels".into(), root.xml()));

    // Content types.
    let mut w = W::new();
    w.open("Types", &[("xmlns", "http://schemas.openxmlformats.org/package/2006/content-types")]);
    w.empty("Default", &[("Extension", "rels"), ("ContentType", "application/vnd.openxmlformats-package.relationships+xml")]);
    w.empty("Default", &[("Extension", "xml"), ("ContentType", "application/xml")]);
    for (ext, ct) in &media_types {
        if ext != "xml" && ext != "rels" {
            w.empty("Default", &[("Extension", ext), ("ContentType", ct)]);
        }
    }
    for (part, ct) in &overrides {
        w.empty("Override", &[("PartName", part), ("ContentType", ct)]);
    }
    w.close("Types");
    entries.insert(0, ("[Content_Types].xml".into(), w.into_bytes()));
    Ok((entries, kept))
}

fn write_settings(doc: &Document, wr: &Writer<'_>, options: WriteOptions) -> Result<(Vec<u8>, PartRels), DocxError> {
    // The attached template is an external relationship of the settings part (§17.15.1.6).
    let template = doc.settings.attached_template.as_deref().map(str::trim).filter(|t| !t.is_empty());
    let template_relationships = || {
        let mut rels = PartRels::default();
        let id = template.map(|target| rels.add(rt::ATTACHED_TEMPLATE, target, true));
        (rels, id)
    };
    let (mut settings_rels, template_rel) = template_relationships();
    let mail_merge = match mail_merge::write(doc, &mut settings_rels) {
        Ok(merge) => merge,
        Err(DocxError::MailMerge(_)) if options.discard_unusable_mail_merge => {
            // Discard any partial source relationships and retain the template.
            (settings_rels, _) = template_relationships();
            None
        }
        Err(error) => return Err(error),
    };
    let generated = settings_xml(doc, notes_part(doc, wr, true), notes_part(doc, wr, false), template_rel.as_deref(), mail_merge.as_deref());
    let settings = match doc.passthrough.get(crate::package::SETTINGS_ORIG) {
        // The merge keeps the file's own markup byte for byte. Where that isn't XML (the reader
        // reads past some damage), the part is the model's alone.
        Some(orig) => settings_merge::merge(orig, &generated).filter(|merged| crate::xml::well_formed(merged)).unwrap_or(generated),
        None => generated,
    };
    if mail_merge.is_some() {
        settings_rels = mail_merge::source_relationships(&settings, settings_rels)?;
    }
    Ok((settings, settings_rels))
}

fn write_document_body(doc: &Document, wr: &mut Writer<'_>, rels: &mut PartRels, ns_refs: &[(&str, &str)]) -> Vec<u8> {
    let mut w = W::new();
    w.open("w:document", ns_refs);
    let pic = doc.settings.page_picture.as_ref().filter(|p| wr.media_files.contains_key(&p.media) && doc.media.contains_key(&p.media));
    if pic.is_some() || doc.settings.page_color.is_some() {
        let color = doc.settings.page_color.map(|c| c.hex());
        let attrs: Vec<(&str, &str)> = color.iter().map(|c| ("w:color", c.as_str())).collect();
        w.open("w:background", &attrs);
        if let Some(p) = pic
            && let Some(file) = wr.media_files.get(&p.media)
        {
            let rid = rels.add(rt::IMAGE, &format!("media/{file}"), false);
            wr.used_media.insert(p.media.clone());
            w.open("v:background", &[("id", "_x0000_s1025"), ("o:bwmode", "white")]);
            let mut fa: Vec<(&str, &str)> = vec![("r:id", &rid)];
            // VML has no centred fill (an ODT page background's): stretched to the page.
            let kind = if p.fill_type.eq_ignore_ascii_case("center") { "frame" } else { p.fill_type.as_str() };
            if !kind.is_empty() {
                fa.push(("type", kind));
            }
            if !p.title.is_empty() {
                fa.push(("o:title", &p.title));
            }
            w.empty("v:fill", &fa);
            w.close("v:background");
        }
        w.close("w:background");
    }
    w.open("w:body", &[]);
    wr.blocks(&mut w, &doc.body, rels, true, 0);
    let last = doc.last_section.clone();
    wr.sectpr(&mut w, &last, rels);
    w.close("w:body");
    w.close("w:document");
    w.into_bytes()
}

fn write_notes(
    doc: &Document,
    ns_refs: &[(&str, &str)],
    wr: &mut Writer<'_>,
    entries: &mut Vec<(String, Vec<u8>)>,
    overrides: &mut Vec<(String, String)>,
    rels: &mut PartRels,
) {
    for foot in [true, false] {
        let seps = if foot { &doc.footnote_separators } else { &doc.endnote_separators };
        if !notes_part(doc, wr, foot) {
            continue;
        }
        let (root, tag, file) = if foot { ("w:footnotes", "w:footnote", "footnotes.xml") } else { ("w:endnotes", "w:endnote", "endnotes.xml") };
        let mut prels = PartRels::default();
        let mut w = W::new();
        w.open(root, ns_refs);
        // The separators and continuation notice: the document's own, else the defaults (no
        // notice). Word numbers them -1, 0 and 1.
        for (id, kind, own) in [
            ("-1", "separator", &seps.separator),
            ("0", "continuationSeparator", &seps.continuation_separator),
            ("1", "continuationNotice", &seps.continuation_notice),
        ] {
            match own {
                Some(blocks) => {
                    w.open(tag, &[("w:type", kind), ("w:id", id)]);
                    if blocks.is_empty() {
                        w.empty("w:p", &[]);
                    } else {
                        wr.blocks(&mut w, blocks, &mut prels, false, 0);
                    }
                    w.close(tag);
                }
                None if kind != "continuationNotice" => {
                    w.open(tag, &[("w:type", kind), ("w:id", id)]);
                    w.open("w:p", &[]);
                    w.open("w:pPr", &[]);
                    w.empty("w:spacing", &[("w:after", "0"), ("w:line", "240"), ("w:lineRule", "auto")]);
                    w.close("w:pPr");
                    w.open("w:r", &[]);
                    w.empty(if kind == "separator" { "w:separator" } else { "w:continuationSeparator" }, &[]);
                    w.close("w:r");
                    w.close("w:p");
                    w.close(tag);
                }
                None => {}
            }
        }
        let base = note_id_base(doc, foot);
        let mut k = 0;
        while let Some(pid) = (if foot { &wr.footnotes } else { &wr.endnotes }).get(k).copied() {
            let nid = (k + base).to_string();
            k += 1;
            w.open(tag, &[("w:id", &nid)]);
            let blocks: Blocks = doc.parts.get(&pid).map(|p| p.blocks.clone()).unwrap_or_default();
            wr.note_blocks(&mut w, &blocks, &mut prels, foot, pid);
            w.close(tag);
        }
        w.close(root);
        let kind = if foot { rt::FOOTNOTES } else { rt::ENDNOTES };
        rels.add(kind, file, false);
        push_part(
            entries,
            overrides,
            &format!("word/{file}"),
            w.into_bytes(),
            &format!("{CT_WML}{}+xml", if foot { "footnotes" } else { "endnotes" }),
            prels,
        );
    }
}

fn write_comments(
    doc: &Document,
    comment_paras: &[(u32, String)],
    ns_refs: &[(&str, &str)],
    wr: &mut Writer<'_>,
    entries: &mut Vec<(String, Vec<u8>)>,
    overrides: &mut Vec<(String, String)>,
    rels: &mut PartRels,
) {
    if !doc.comments.is_empty() {
        // Assigned in BTreeMap comment-ID order by the caller, including gaps for missing parts.
        let pid_of = |cid: u32| {
            comment_paras
                .binary_search_by_key(&cid, |(c, _)| {
                    #[cfg(test)]
                    super::save_cost::step(&super::save_cost::PARA_ID_STEPS);
                    *c
                })
                .ok()
                .and_then(|i| comment_paras.get(i))
                .map(|(_, p)| p.as_str())
        };
        let mut prels = PartRels::default();
        let mut w = W::new();
        w.open("w:comments", ns_refs);
        for (cid, c) in &doc.comments {
            let id = cid.to_string();
            let author = annotation_author(doc, &c.author);
            let mut a = vec![("w:id", id.as_str()), ("w:author", author)];
            if !c.date.is_empty() && !doc.settings.remove_date_time {
                a.push(("w:date", c.date.as_str()));
            }
            if doc.settings.remove_personal_info {
                a.push(("w:initials", ANONYMOUS_INITIALS));
            } else if !c.initials.is_empty() {
                a.push(("w:initials", c.initials.as_str()));
            }
            w.open("w:comment", &a);
            let blocks: Blocks = doc.parts.get(&c.part).map(|p| p.blocks.clone()).unwrap_or_default();
            if blocks.last().and_then(|b| b.as_para()).is_none() {
                wr.trailing_para_id = pid_of(*cid).map(str::to_string);
            }
            wr.blocks(&mut w, &blocks, &mut prels, false, 0);
            wr.trailing_para_id = None;
            w.close("w:comment");
        }
        w.close("w:comments");
        rels.add(rt::COMMENTS, "comments.xml", false);
        push_part(entries, overrides, "word/comments.xml", w.into_bytes(), &format!("{CT_WML}comments+xml"), prels);

        let mut w = W::new();
        w.open(
            "w15:commentsEx",
            &[
                ("xmlns:w15", "http://schemas.microsoft.com/office/word/2012/wordml"),
                ("xmlns:mc", "http://schemas.openxmlformats.org/markup-compatibility/2006"),
            ],
        );
        for (cid, c) in &doc.comments {
            let Some(pid) = pid_of(*cid) else { continue };
            let done = if c.resolved { "1" } else { "0" };
            match c.parent.and_then(pid_of) {
                Some(parent) => w.empty("w15:commentEx", &[("w15:paraId", pid), ("w15:paraIdParent", parent), ("w15:done", done)]),
                None => w.empty("w15:commentEx", &[("w15:paraId", pid), ("w15:done", done)]),
            }
        }
        w.close("w15:commentsEx");
        rels.add(rt::COMMENTS_EX, "commentsExtended.xml", false);
        push_part(entries, overrides, "word/commentsExtended.xml", w.into_bytes(), &format!("{CT_WML}commentsExtended+xml"), PartRels::default());
        write_comment_ids(doc, comment_paras, entries, overrides, rels);
    }
}

pub(super) fn push_part(
    entries: &mut Vec<(String, Vec<u8>)>,
    overrides: &mut Vec<(String, String)>,
    path: &str,
    bytes: Vec<u8>,
    ct: &str,
    rels: PartRels,
) {
    if !rels.is_empty() {
        let (dir, file) = path.rsplit_once('/').unwrap_or(("", path));
        entries.push((format!("{dir}/_rels/{file}.rels"), rels.xml()));
    }
    entries.push((path.to_string(), bytes));
    overrides.push((format!("/{path}"), ct.to_string()));
}

/// Content type by file extension (or sniffed name).
pub(super) fn content_type_for(file: &str) -> &'static str {
    match file.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" | "jpe" => "image/jpeg",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        "webp" => "image/webp",
        "tif" | "tiff" => "image/tiff",
        "svg" => "image/svg+xml",
        "emf" => "image/x-emf",
        "wmf" => "image/x-wmf",
        "ico" => "image/x-icon",
        _ => "application/octet-stream",
    }
}

/// Guess an image extension from magic bytes.
pub(super) fn sniff(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"\x89PNG") {
        "png"
    } else if bytes.starts_with(&[0xFF, 0xD8]) {
        "jpeg"
    } else if bytes.starts_with(b"GIF8") {
        "gif"
    } else if bytes.starts_with(b"BM") {
        "bmp"
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        "webp"
    } else if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
        "tiff"
    } else if bytes.starts_with(&[0xD7, 0xCD, 0xC6, 0x9A]) {
        "wmf"
    } else if bytes.get(40..44) == Some(b" EMF") {
        "emf"
    } else if bytes.starts_with(b"<svg") || bytes.starts_with(b"<?xml") {
        "svg"
    } else {
        "bin"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::package::{Package, zip_entries};
    use craft_wordmodel::props::CharProps;
    use craft_wordmodel::{BuildingBlock, Comment, CustomProp, Paragraph, Part, PartKind, Source, para_block};

    fn para(text: &str) -> Blocks {
        vec![para_block(Paragraph::with_text(text, CharProps::default()))]
    }

    /// Saves `doc` within `limits`.
    fn save(doc: &Document, limits: &ReadLimits) -> Result<Vec<(String, Vec<u8>)>, DocxError> {
        write_parts_within(doc, Flavor::Document, WriteOptions::default(), limits)
    }

    /// Opens a package of `parts` within `limits`; also gives the XML elements it took of the
    /// budget, and what the reader said it left out.
    fn open(parts: &[(String, Vec<u8>)], limits: &ReadLimits) -> Result<(Document, usize, Vec<String>), DocxError> {
        let zip = zip_entries(parts).unwrap();
        // The entry limit is the only one `Package` has no parameter for.
        craft_opc::Package::open(&zip, &craft_opc::Limits::new(limits.entries, limits.part, limits.total))
            .map_err(|e| DocxError::Limit(e.to_string()))?;
        let pkg = Package::open_limited_within(&zip, limits.part, limits.total, limits.elements_total)?;
        let (doc, warned) = crate::test_log::warnings(|| crate::read::read_opened(&pkg, None));
        Ok((doc?, limits.elements_total - pkg.elements_left(), warned))
    }

    /// The limits with room for `n` elements, in one part and in all.
    fn elements(n: usize) -> ReadLimits {
        ReadLimits { elements: n, elements_total: n, ..READ_LIMITS }
    }

    fn main_part(parts: &[(String, Vec<u8>)]) -> &[u8] {
        parts.iter().find(|(n, _)| n == "word/document.xml").map(|(_, b)| b.as_slice()).unwrap()
    }

    /// Hebrew and Latin letters by turns make a run of their own each once split by direction.
    /// Where that takes the main part over a limit of the reader, which refuses the whole document,
    /// it is written without the splits and opens again with its text.
    #[test]
    fn direction_splits_never_take_a_document_over_the_readers_limits() {
        let text = "\u{5D0}a".repeat(500);
        let doc = Document::from_text(&text);
        let split = save(&doc, &READ_LIMITS).unwrap();
        let bytes = main_part(&split).len() as u64;
        let (_, count, _) = open(&split, &READ_LIMITS).unwrap();
        for (what, at, under) in [
            ("elements", elements(count), elements(count - 1)),
            ("bytes", ReadLimits { part: bytes, ..READ_LIMITS }, ReadLimits { part: bytes - 1, ..READ_LIMITS }),
        ] {
            assert_eq!(main_part(&save(&doc, &at).unwrap()), main_part(&split), "{what}: at the limit the splits stay");
            let saved = save(&doc, &under).unwrap_or_else(|e| panic!("{what}: {e}"));
            assert!(main_part(&saved).len() * 5 < main_part(&split).len(), "{what}: one under it they go");
            let (back, ..) = open(&saved, &under).unwrap_or_else(|e| panic!("{what}: the saved document opens again: {e}"));
            assert_eq!(back.body.first().and_then(|b| b.as_para()).map(|p| p.text.as_str()), Some(text.as_str()), "{what}");
        }
    }

    /// A document with something in every kind of part this writer makes from the model.
    fn every_part() -> Document {
        let mut doc = Document::from_text(&"body\n".repeat(20));
        doc.last_section.headers.default = Some(doc.add_part(PartKind::Header, para("header")));
        doc.last_section.footers.default = Some(doc.add_part(PartKind::Footer, para("footer")));
        doc.footnote_separators.separator = Some(para("above footnotes"));
        doc.endnote_separators.separator = Some(para("above endnotes"));
        let part = 900;
        doc.parts.insert(part, Part { kind: PartKind::Comment, blocks: para("comment"), ..Default::default() });
        doc.comments.insert(7, Comment { author: "A".into(), part, durable_id: Some("1A2B3C4D".into()), ..Default::default() });
        std::sync::Arc::make_mut(&mut doc.numbering).abstracts.push(Default::default());
        doc.sources.push(Source { tag: "Doe".into(), title: "Title".into(), ..Default::default() });
        doc.custom_props.push(CustomProp { name: "Client".into(), kind: "lpwstr".into(), value: "x".into(), ..Default::default() });
        doc.glossary.push(BuildingBlock { name: "Block".into(), blocks: para("block"), ..Default::default() });
        doc
    }

    /// The writer's count is the reader's: a document that takes exactly what the reader has opens
    /// whole, and with one less, where the reader leaves a part out or refuses the file, the save is
    /// an error instead.
    #[test]
    fn a_save_is_an_error_exactly_where_the_reader_leaves_something_out() {
        let doc = every_part();
        let parts = save(&doc, &READ_LIMITS).unwrap();
        let names: Vec<&str> = parts.iter().map(|(n, _)| n.as_str()).collect();
        for name in ["header", "footer", "footnotes", "endnotes", "comments", "commentsExtended", "numbering", "fontTable", "glossary"] {
            assert!(names.iter().any(|n| n.starts_with(&format!("word/{name}"))), "{name}: {names:?}");
        }
        let (_, count, warned) = open(&parts, &READ_LIMITS).unwrap();
        assert!(warned.is_empty(), "{warned:?}");

        assert_eq!(save(&doc, &elements(count)).unwrap(), parts);
        assert_eq!(open(&parts, &elements(count)).unwrap().1, count);
        let short = elements(count - 1);
        assert!(matches!(save(&doc, &short), Err(DocxError::Limit(_))));
        assert_ne!(open(&parts, &short).unwrap().1, count, "the reader leaves the last part out");

        let sizes = || parts.iter().map(|(_, b)| b.len() as u64);
        let (largest, total) = (sizes().max().unwrap(), sizes().sum::<u64>());
        for (what, at, over) in [
            ("one part", ReadLimits { part: largest, ..READ_LIMITS }, ReadLimits { part: largest - 1, ..READ_LIMITS }),
            ("all parts", ReadLimits { total, ..READ_LIMITS }, ReadLimits { total: total - 1, ..READ_LIMITS }),
            ("entries", ReadLimits { entries: parts.len(), ..READ_LIMITS }, ReadLimits { entries: parts.len() - 1, ..READ_LIMITS }),
        ] {
            assert!(save(&doc, &at).is_ok() && open(&parts, &at).is_ok(), "{what}: at the limit");
            assert!(matches!(save(&doc, &over), Err(DocxError::Limit(_))), "{what}: over it, the save fails");
            assert!(matches!(open(&parts, &over), Err(DocxError::Limit(_))), "{what}: as opening the file would");
        }
    }

    /// The reader takes no relationships at all from a part with too many: every link and picture
    /// would be lost.
    #[test]
    fn too_many_relationships_are_an_error() {
        let rels = craft_xml::Limits { max_nodes: 5, ..craft_xml::Limits::DEFAULT };
        let saved = save(&every_part(), &ReadLimits { rels, ..READ_LIMITS });
        assert!(matches!(&saved, Err(DocxError::Limit(e)) if e.contains("relationships")), "{:?}", saved.err());
    }

    /// A custom XML part over the limits opens as bytes the document keeps. It must not make the
    /// document one that can't be saved.
    #[test]
    fn a_kept_part_over_the_limits_does_not_stop_a_save() {
        let rel = |kind: &str, target: &str| {
            let ns = "http://schemas.openxmlformats.org/package/2006/relationships";
            format!(r#"<Relationships xmlns="{ns}"><Relationship Id="rId1" Type="{kind}" Target="{target}"/></Relationships>"#).into_bytes()
        };
        let data = format!("<data>{}</data>", "<a/>".repeat(5_000)).into_bytes();
        let file = [
            ("_rels/.rels".to_string(), rel(rt::OFFICE_DOC, "word/document.xml")),
            ("word/document.xml".to_string(), main_part(&save(&Document::from_text("body"), &READ_LIMITS).unwrap()).to_vec()),
            ("word/_rels/document.xml.rels".to_string(), rel(rt::CUSTOM_XML, "../customXml/item1.xml")),
            ("customXml/item1.xml".to_string(), data.clone()),
        ];
        let limits = elements(3_000);
        let (doc, ..) = open(&file, &limits).unwrap();
        let (again, ..) = open(&save(&doc, &limits).unwrap(), &limits).unwrap();
        assert!(again.passthrough.values().any(|b| **b == data), "the part is still there");
    }
}
