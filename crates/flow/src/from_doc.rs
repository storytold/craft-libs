use super::types::{
    BoxLook, Cell, Dropped, FBlock, FComment, FTable, Flow, FlowOpts, Fmt, FmtChange, Img, Inline, Kind, ListInfo, MAX_DEPTH, MAX_GROUP_DEPTH,
    MAX_LINK, MAX_RUN_STRINGS, Member, Meta, Para, RevMark, Spacing, dropped,
};
use super::{
    Arc, Block, Blocks, CharProps, Document, InlineObject, NumFormat, OBJ, PAGE_BREAK, ParaProps, Paragraph, StyleKind, Table, TextColor, Underline,
    VMerge, VertAlign,
};
use craft_wordmodel::resolve::ResolvedPara;

/// One conversion's retained drawing targets, across roots, members and nested stories.
#[derive(Default)]
struct DrawingLinks {
    bytes: usize,
    /// The comment ids a `CommentStart` the conversion emits ranges, once scanned under a given
    /// scan-notes setting (see `written_with_a_ranged_ancestor`).
    comment_starts: Option<(bool, std::collections::BTreeSet<u32>)>,
    /// Inside a note story's conversion: notes convert with `notes: false` (a note holds no
    /// notes), yet their footnote/endnote starts are emitted there, so the scan includes them.
    in_note: bool,
}

impl DrawingLinks {
    fn keep(&mut self, target: Option<&str>) -> Option<String> {
        let target = target?;
        if target.len() > MAX_LINK {
            let _ = super::kept_link(target);
            return None;
        }
        let Some(bytes) = self.bytes.checked_add(target.len()).filter(|&n| n <= MAX_RUN_STRINGS) else {
            dropped(Dropped::RunStrings);
            return None;
        };
        let target = super::kept_link(target)?;
        self.bytes = bytes;
        Some(target.to_string())
    }
}

pub(super) fn uses_kind(blocks: &[FBlock], k: Kind, depth: usize) -> bool {
    depth <= MAX_DEPTH
        && blocks.iter().any(|b| match b {
            FBlock::Para(p) => p.kind == k,
            FBlock::Table(t) => t.rows.iter().flatten().any(|c| uses_kind(&c.blocks, k, depth + 1)),
        })
}

// ---------------------------------------------------------------------------------------------
// Document → Flow

pub use craft_wordmodel::font_kind::is_mono;

fn is_code_style(doc: &Document, id: &str) -> bool {
    let names = |s: &str| {
        let l = s.to_ascii_lowercase().replace([' ', '-', '_'], "");
        l == "code" || l.contains("preformatted") || l == "plaintext" || l == "codeblock" || l == "sourcecode"
    };
    doc.styles.chain(id).iter().any(|s| names(&s.id) || names(&s.name)) || names(id)
}

/// Character formatting from a run's character style chain plus direct formatting (the
/// paragraph style is left out: it is expressed by the paragraph kind).
fn effective(styles: &craft_wordmodel::styles::StyleSheet, cp: &CharProps) -> CharProps {
    let mut out = CharProps::default();
    if let Some(cs) = cp.style.as_deref() {
        for s in styles.chain(cs) {
            if s.kind == StyleKind::Character {
                out.overlay(&s.chr);
            }
        }
    }
    let mut direct = cp.clone();
    direct.style = None;
    out.overlay(&direct);
    out
}

/// Whether a run with `props` is hidden: its own statement, or its character style chain's (the
/// paragraph style is left out, as when the run's own effective formatting is resolved). A run
/// hidden by its style is hidden text just as one hidden directly is.
pub fn is_hidden(styles: &craft_wordmodel::styles::StyleSheet, props: &CharProps) -> bool {
    effective(styles, props).hidden == Some(true)
}

fn fmt_of(styles: &craft_wordmodel::styles::StyleSheet, cp: &CharProps, in_code: bool, highlights: bool) -> Fmt {
    let e = effective(styles, cp);
    let code = !in_code && e.font.as_deref().is_some_and(is_mono);
    Fmt {
        bold: e.bold.unwrap_or(false),
        italic: e.italic.unwrap_or(false),
        underline: e.underline.is_some_and(|u| u != Underline::None) && e.link.is_none(),
        strike: e.strike.unwrap_or(false) || e.double_strike.unwrap_or(false),
        code,
        sup: e.vert_align == Some(VertAlign::Superscript),
        sub: e.vert_align == Some(VertAlign::Subscript),
        link: e.link.as_deref().map(Arc::from),
        color: match e.color {
            Some(TextColor::Rgb(c)) => Some(c),
            _ => None,
        },
        size: e.size,
        font: if code || in_code { None } else { e.shown_font().map(Arc::from) },
        background: if highlights { e.shading } else { e.highlight.and_then(|h| h.rgb()).or(e.shading) },
        // A highlight reaches the text formats as `background` above, since none of them has one
        // of its own; the formats that do ask for it with [`FlowOpts::highlights`].
        highlight: if highlights { e.highlight } else { None },
        ins: None,
        del: None,
        fmt_change: None,
        extra: None,
    }
}

/// The flow formatting of a run with properties `props`: with `opts.chars`, its extra formatting,
/// its custom character style by name (only its direct formatting then its own) and a
/// monospaced font by its name.
fn run_fmt(doc: &Document, para_style: Option<&str>, props: &CharProps, in_code: bool, opts: FlowOpts) -> Fmt {
    let mut f = fmt_of(&doc.styles, props, in_code, opts.highlights);
    if !opts.chars {
        return f;
    }
    let custom = props.style.as_deref().filter(|id| is_custom_char_style(doc, id));
    let direct;
    let props_now = match custom {
        Some(_) => {
            direct = CharProps { style: None, ..props.clone() };
            f = fmt_of(&doc.styles, &direct, in_code, opts.highlights);
            &direct
        }
        None => props,
    };
    let e = effective(&doc.styles, props_now);
    f.extra = extra_of(&e);
    // Kerning on or off where it differs from the document's default.
    let kerns = |k: Option<f32>| k.is_some_and(|k| k.is_finite() && k > 0.0);
    let (kern, default) = (kerns(e.kern.or(doc.styles.default_chr.kern)), kerns(doc.styles.default_chr.kern));
    if kern != default {
        f.extra.get_or_insert_with(Default::default).kern = Some(if kern { 1.0 } else { 0.0 });
    }
    if let Some(id) = custom {
        let x = f.extra.get_or_insert_with(Default::default);
        x.style = Some(id.to_string());
        // A direct automatic colour is no colour in the flow, so it is noted: it stands over the
        // style's colour, which a format with no character stylesheet folds in.
        if e.color == Some(TextColor::Auto) {
            x.color = Some(TextColor::Auto);
        }
        // The same for the other things the run can switch off that `Fmt` cannot say: direct
        // baseline, no highlight and no double strike stand over the style's.
        if e.vert_align == Some(VertAlign::Baseline) {
            x.vert_align = Some(VertAlign::Baseline);
        }
        if e.highlight == Some(craft_wordmodel::props::Highlight::None) {
            x.highlight = Some(craft_wordmodel::props::Highlight::None);
        }
        if e.double_strike == Some(false) {
            x.double_strike = Some(false);
        }
        // Hidden is not one of `Fmt`'s fields: it lives in the run's extra, so the style's
        // hidden is resolved here, the run's own statement standing over it. A format with no
        // character stylesheet then writes the run as hidden, and its objects stay out too.
        let hidden = effective(&doc.styles, props).hidden;
        if hidden != x.hidden {
            x.hidden = hidden;
        }
    }
    // A size stated without a complex-script size leaves the complex size to what is above it
    // (a style's, or this size where none says one): said where it isn't this size, since a
    // writer that gives every script the one size would otherwise change it.
    let sized = props.size.is_some() || custom.is_some_and(|id| doc.styles.chain(id).iter().any(|s| s.chr.size.is_some()));
    if props.size_cs.is_none() && sized && f.extra.as_ref().is_none_or(|x| x.size_cs.is_none()) {
        let cs = doc.styles.resolve_char(para_style, props).size_cs;
        if f.size != Some(cs) {
            f.extra.get_or_insert_with(Default::default).size_cs = Some(cs);
        }
    }
    if f.code {
        f.code = false;
        f.font = e.shown_font().map(Arc::from);
    }
    f
}

/// A run's formatting with the character style the flow leaves in [`Fmt::extra`] folded back
/// into it: what a format with no character stylesheet writes, as the run's own formatting. The
/// style is the base and the run's direct formatting stands over it, turning a property off where
/// it says so. `None` when the run carries no character style of the document. The rest of the
/// run's extra formatting, hidden included (which [`Fmt`] has no field for), is left as the
/// run's formatting resolved it.
pub fn with_char_style(styles: &craft_wordmodel::styles::StyleSheet, f: &Fmt) -> Option<Fmt> {
    let id = f.extra.as_ref()?.style.as_deref()?;
    let base = fmt_of(styles, &CharProps { style: Some(id.to_string()), ..Default::default() }, false, false);
    let extra = f.extra.as_deref();
    let off = |v: Option<bool>| v == Some(false);
    let flag = |on: bool, off: bool, from_style: bool| {
        if on {
            true
        } else if off {
            false
        } else {
            from_style
        }
    };
    let underline = extra.and_then(|x| x.underline);
    let mut out = f.clone();
    out.bold = flag(f.bold, off(extra.and_then(|x| x.bold)), base.bold);
    out.italic = flag(f.italic, off(extra.and_then(|x| x.italic)), base.italic);
    // A direct "no double strike" takes away a strike the style has only as a double strike.
    let styled = effective(styles, &CharProps { style: Some(id.to_string()), ..Default::default() });
    let double_off = off(extra.and_then(|x| x.double_strike)) && styled.strike != Some(true);
    out.strike = flag(f.strike, off(extra.and_then(|x| x.strike)) || double_off, base.strike);
    out.underline = if underline == Some(Underline::None) { false } else { f.underline || base.underline };
    // A direct superscript, subscript or baseline stands over the style's.
    if !f.sup && !f.sub && extra.and_then(|x| x.vert_align) != Some(VertAlign::Baseline) {
        (out.sup, out.sub) = (base.sup, base.sub);
    }
    // The style's monospaced font is code, unless the run has a font of its own.
    out.code |= base.code && out.font.is_none();
    if out.link.is_none() {
        out.link = base.link;
    }
    // A direct automatic colour stands over the style's colour too.
    if out.color.is_none() && extra.is_none_or(|x| x.color != Some(TextColor::Auto)) {
        out.color = base.color;
    }
    if out.size.is_none() {
        out.size = base.size;
    }
    if out.font.is_none() {
        out.font = base.font;
    }
    if out.background.is_none() {
        // No highlight of its own takes away the style's highlight, not its shading.
        let no_highlight = extra.is_some_and(|x| x.highlight == Some(craft_wordmodel::props::Highlight::None));
        out.background = if no_highlight { styled.shading } else { base.background };
    }
    Some(out)
}

/// The formatting in `e` (effective character properties) that only [`Fmt::extra`] holds;
/// `None` when it sets none of it.
fn extra_of(e: &CharProps) -> Option<Box<CharProps>> {
    let set = |v: Option<bool>| v.filter(|b| *b);
    let x = CharProps {
        // What it turns off, over what the style of its paragraph or span turns on, too.
        bold: e.bold.filter(|b| !*b),
        italic: e.italic.filter(|b| !*b),
        strike: e.strike.filter(|b| !*b),
        underline: e.underline.filter(|u| *u != Underline::Single),
        underline_color: e.underline_color,
        double_strike: set(e.double_strike),
        caps: e.caps,
        small_caps: e.small_caps,
        hidden: set(e.hidden),
        spacing: e.spacing.filter(|v| *v != 0.0 && v.is_finite()),
        scale: e.scale.filter(|v| *v != 100.0 && v.is_finite()),
        emphasis: e.emphasis.filter(|m| *m != craft_wordmodel::props::EmphasisMark::None),
        position: e.position.filter(|v| *v != 0.0 && v.is_finite()),
        outline: set(e.outline),
        shadow: set(e.shadow),
        emboss: set(e.emboss),
        engrave: set(e.engrave),
        // A border of width 0 (a DOCX one without `w:sz`) is drawn at the thinnest line, which is
        // all a format with no width-0 border can keep of it (storytold/wordcraft#5065).
        border: e.border.map(|b| b.as_drawn()).filter(|b| b.is_visible()),
        lang: e.lang.clone().filter(|l| !l.is_empty()),
        font_cs: e.font_cs.clone().filter(|f| !f.is_empty()),
        font_ea: e.font_ea.clone().filter(|f| !f.is_empty()),
        size_cs: e.size_cs.filter(|s| s.is_finite()),
        bold_cs: e.bold_cs,
        italic_cs: e.italic_cs,
        lang_bidi: e.lang_bidi.clone().filter(|l| !l.is_empty()),
        lang_ea: e.lang_ea.clone().filter(|l| !l.is_empty()),
        ..Default::default()
    };
    (x != CharProps::default()).then(|| Box::new(x))
}

/// Whether character style `id` of `doc` is one of its own rather than one WordCraft gives links,
/// note and comment marks or placeholders.
pub fn is_custom_char_style(doc: &Document, id: &str) -> bool {
    let builtin =
        ["DefaultParagraphFont", "Hyperlink", "FollowedHyperlink", "FootnoteReference", "EndnoteReference", "CommentReference", "PlaceholderText"];
    !builtin.contains(&id) && doc.styles.get(id).is_some_and(|s| s.kind == craft_wordmodel::styles::StyleKind::Character)
}

/// Whether paragraph style `id` of `doc` is one of its own rather than one the flow model's
/// paragraph kinds, lists and notes stand for (Normal, the headings, Title, Quote, Code, List
/// Paragraph, the note texts).
pub fn is_custom_style(doc: &Document, id: &str) -> bool {
    // The styles the kinds stand for, and the names formats write fixed styles under.
    let kinds =
        ["Normal", "Title", "Quote", super::types::CODE_STYLE, "FootnoteText", "EndnoteText", "Standard", "Footnote", "Endnote", "Quotations"];
    let heading = id.strip_prefix("Heading").is_some_and(|n| n.len() == 1 && n.chars().all(|c| c.is_ascii_digit()));
    !heading && !kinds.contains(&id) && doc.styles.get(id).is_some_and(|s| s.kind == craft_wordmodel::styles::StyleKind::Paragraph)
}

/// Whether `doc`'s tab stops are measured from each paragraph's indent (an ODF document whose
/// file says so): [`Para::extra`]'s tab stops then are too.
pub fn tabs_from_indent(doc: &Document) -> bool {
    doc.settings.odf.is_some_and(|o| o.tabs_from_indent)
}

/// [`Para::extra`] of a paragraph for `opts`: all of [`para_extra`] with [`FlowOpts::paras`]; a
/// tracked flow (RTF's writer) holds the one thing of it that it needs, widow control off.
fn flow_para_extra(doc: &Document, p: &craft_wordmodel::props::ParaProps, opts: FlowOpts) -> Option<Box<craft_wordmodel::props::ParaProps>> {
    if opts.paras {
        para_extra(doc, p)
    } else if opts.tracked && !doc.styles.resolve_para(p).widow_control {
        Some(Box::new(craft_wordmodel::props::ParaProps { widow_control: Some(false), ..Default::default() }))
    } else {
        None
    }
}

/// The paragraph formatting only [`Para::extra`] holds that `p` sets itself; `None` when none.
fn para_extra(doc: &Document, p: &craft_wordmodel::props::ParaProps) -> Option<Box<craft_wordmodel::props::ParaProps>> {
    let tabs = p.tabs.clone().filter(|t| !t.is_empty()).map(|mut tabs| {
        // Measured from the paragraph's indent where the document measures them so (ODT).
        if tabs_from_indent(doc) {
            let indent = doc.styles.resolve_para(p).indent_left;
            for t in &mut tabs {
                t.pos = (t.pos - indent).clamp(-1584.0, 1584.0);
            }
        }
        tabs
    });
    let style = p.style.clone().filter(|id| is_custom_style(doc, id));
    // Its own, else its custom style's: the kind doesn't say (it stops at Heading 6, and is the
    // heading style's where the style is based on one).
    let outline_level = p.outline_level.or_else(|| style.as_ref().and_then(|_| doc.styles.resolve_para(p).outline_level));
    let shading = doc.styles.resolve_para(p);
    let x = craft_wordmodel::props::ParaProps {
        tabs,
        shading: shading.shading,
        shading_auto: shading.shading_auto,
        style,
        contextual_spacing: p.contextual_spacing,
        bidi: p.bidi.filter(|b| *b),
        drop_cap: p.drop_cap.filter(|l| *l > 1),
        drop_cap_distance: p.drop_cap_distance.filter(|_| p.drop_cap.is_some_and(|l| l > 1)),
        keep_lines: p.keep_lines.filter(|k| *k),
        outline_level,
        widow_control: p.widow_control.filter(|w| !*w),
        // Hyphenated (the document hyphenates and the paragraph doesn't opt out): `Some(false)`.
        suppress_hyphens: (doc.settings.auto_hyphenation && p.suppress_hyphens != Some(true)).then_some(false),
        ..Default::default()
    };
    (x != craft_wordmodel::props::ParaProps::default()).then(|| Box::new(x))
}

/// Revision `i` as a flow mark (unknown author and date when there is none).
fn rev_mark(doc: &Document, i: u32) -> RevMark {
    doc.revisions.get(i as usize).map(|r| RevMark { author: r.author.clone(), date: r.date.clone(), id: Some(i) }).unwrap_or_default()
}

/// The insertion and deletion `cp` tracks, as flow marks.
fn rev_marks(doc: &Document, cp: &CharProps) -> (Option<RevMark>, Option<RevMark>) {
    (cp.ins.map(|i| rev_mark(doc, i)), cp.del.map(|i| rev_mark(doc, i)))
}

/// Paragraph kind and list membership of a document paragraph.
pub fn para_kind(doc: &Document, p: &Paragraph) -> (Kind, Option<ListInfo>) {
    let blank = p.plain_text().trim().is_empty() && p.objects.iter().all(|o| o.is_marker());
    props_kind(doc, &p.props, blank)
}

/// Paragraph kind and list membership of paragraph properties; `blank` = the paragraph shows
/// nothing (a bottom border then makes it a rule).
fn props_kind(doc: &Document, props: &ParaProps, blank: bool) -> (Kind, Option<ListInfo>) {
    let rp = doc.styles.resolve_para(props);
    let style = props.style.as_deref().unwrap_or("Normal");
    // A heading's kind is its style's (Heading 2 looks as Heading 2 whatever its outline level,
    // which the paragraph may set apart); else its outline level's.
    let style_level =
        doc.styles.chain(style).iter().find_map(|s| s.id.strip_prefix("Heading").and_then(|n| n.parse::<u8>().ok()).filter(|n| (1..=9).contains(n)));
    let kind = if let Some(l) = style_level.filter(|_| rp.outline_level.is_some()) {
        Kind::Heading(l.min(6))
    } else if let Some(l) = rp.outline_level {
        Kind::Heading((l + 1).min(6))
    } else if doc.styles.chain(style).iter().any(|s| s.id == "Title") {
        Kind::Title
    } else if doc.styles.chain(style).iter().any(|s| s.id == "Quote" || s.id == "IntenseQuote") {
        Kind::Quote
    } else if is_code_style(doc, style) {
        Kind::Code
    } else if blank && rp.borders.and_then(|b| b.bottom).is_some_and(|b| b.is_drawn()) {
        Kind::Rule
    } else {
        Kind::Normal
    };
    let list = rp.numbering.and_then(|n| {
        let lv = doc.numbering.level(n.num, n.level)?;
        Some(ListInfo {
            ordered: !matches!(lv.format, NumFormat::Bullet | NumFormat::None),
            level: n.level.min(8),
            // The num's own start override for this level wins over the level definition's, as in
            // the model's counters (Word's "Set numbering value").
            start: doc
                .numbering
                .num(n.num)
                .and_then(|x| x.start_overrides.iter().find(|(l, _)| (*l).min(8) == n.level.min(8)))
                .map_or(lv.start, |(_, s)| *s),
            list: n.num,
            num: n.num,
            label: Some(super::types::Label::of_level(lv.format, &lv.text).placed(lv.indent, lv.hanging, lv.align)),
        })
    });
    (kind, list)
}

fn media_ext(key: &str, data: &[u8]) -> String {
    match image::guess_format(data) {
        Ok(image::ImageFormat::Png) => "png".into(),
        Ok(image::ImageFormat::Jpeg) => "jpeg".into(),
        Ok(image::ImageFormat::Gif) => "gif".into(),
        Ok(image::ImageFormat::WebP) => "webp".into(),
        Ok(image::ImageFormat::Bmp) => "bmp".into(),
        _ => key.rsplit('.').next().filter(|e| e.len() <= 5 && *e != key).unwrap_or("png").to_ascii_lowercase(),
    }
}

/// Whether the note's story holds its mark as a NoteRef object (ODF): the object is the mark
/// there, so the story's leading text is the note's own body, not a literal mark to strip.
fn story_holds_a_note_ref(blocks: Option<&Blocks>) -> bool {
    blocks
        .is_some_and(|blocks| blocks.iter().any(|b| b.as_para().is_some_and(|p| p.objects.iter().any(|o| matches!(o, InlineObject::NoteRef { .. })))))
}

/// Whether the note's story starts with its custom mark `custom` as a run of its own in the
/// note-reference character style (how Word writes it), not just text that begins with the same
/// characters. Word in other languages names the style's id in that language, so the style's
/// name counts as well as its id.
fn story_starts_with_mark_run(doc: &Document, blocks: Option<&Blocks>, custom: &str) -> bool {
    let Some(p) = blocks.and_then(|b| b.first()).and_then(|b| b.as_para()) else { return false };
    let Some(run) = p.runs.first() else { return false };
    let reference_style = run.props.style.as_deref().is_some_and(|id| {
        matches!(id, "FootnoteReference" | "EndnoteReference")
            || doc.styles.get(id).is_some_and(|s| ["footnote reference", "endnote reference"].iter().any(|n| s.name.eq_ignore_ascii_case(n)))
    });
    reference_style && p.text.get(..run.len) == Some(custom)
}

/// Whether comment `id` - a reply Word ranged inside its thread - is written with the thread at a
/// ranged ancestor: some ancestor above it in `doc.comments` has a `CommentStart` this conversion
/// emits (in the body, in a footnote/endnote when `opts.notes` keeps them, or in any footnote/
/// endnote while converting inside a note story, whose own conversion runs with `notes: false`), so
/// the thread is emitted there whenever that start comes and this reply's own marks would write it
/// again. The ranged ids are scanned once per conversion and cached on `links` under that setting:
/// starts in deleted (or hidden, unkept) runs do not count, as the conversion leaves those objects
/// out, and neither do starts in header, footer, comment or text-box stories, which no conversion
/// here emits with comments. The full ancestor chain is walked first: a cycle anywhere in it keeps
/// the reply's own marks (checking on the way would suppress both members of a 1<->2 cycle and lose
/// the thread); a missing parent merely ends the chain.
fn written_with_a_ranged_ancestor(doc: &Document, id: u32, opts: FlowOpts, links: &mut DrawingLinks) -> bool {
    if doc.comments.get(&id).and_then(|c| c.parent).is_none() {
        return false;
    }
    let scan_notes = opts.notes || links.in_note;
    if links.comment_starts.as_ref().map(|(notes, _)| *notes) != Some(scan_notes) {
        let mut starts = std::collections::BTreeSet::new();
        let mut scan = |blocks: &Blocks| {
            for block in blocks.iter() {
                craft_wordmodel::walk::each_para(block, 0, &mut |p| {
                    let mut k = 0usize;
                    for (range, props) in p.run_ranges() {
                        let Some(text) = p.text.get(range) else { continue };
                        // The same gate `flow_paras_in` leaves objects out by.
                        let hidden_obj = (props.hidden.unwrap_or(false) && !opts.chars) || props.del.is_some();
                        for c in text.chars() {
                            if c != OBJ {
                                continue;
                            }
                            let obj = p.objects.get(k);
                            k += 1;
                            if !hidden_obj
                                && let Some(InlineObject::CommentStart { id }) = obj
                                && doc.comments.contains_key(id)
                            {
                                starts.insert(*id);
                            }
                        }
                    }
                });
            }
        };
        scan(&doc.body);
        if scan_notes {
            for part in doc.parts.values() {
                if matches!(part.kind, craft_wordmodel::PartKind::Footnote | craft_wordmodel::PartKind::Endnote) {
                    scan(&part.blocks);
                }
            }
        }
        links.comment_starts = Some((scan_notes, starts));
    }
    let Some((_, ranged)) = &links.comment_starts else { return false };
    let mut seen = std::collections::BTreeSet::from([id]);
    let mut ancestors = Vec::new();
    let mut at = doc.comments.get(&id).and_then(|c| c.parent);
    while let Some(parent) = at {
        if !seen.insert(parent) {
            return false;
        }
        ancestors.push(parent);
        at = doc.comments.get(&parent).and_then(|c| c.parent);
    }
    ancestors.iter().any(|a| ranged.contains(a))
}

/// The flow inlines for a note reference, comment mark or field `o` of `doc`, when `opts` asks
/// for them; `None` for other objects. `f` is the formatting of the run `o` is in.
fn rich_inlines(doc: &Document, o: &InlineObject, f: &Fmt, opts: FlowOpts, links: &mut DrawingLinks) -> Option<Vec<Inline>> {
    Some(match o {
        InlineObject::NoteRef { kind, id, custom } if opts.notes => {
            // The note's content without its own mark (a note holds no notes).
            let story = doc.parts.get(id).map(|part| &part.blocks);
            let was_in_note = std::mem::replace(&mut links.in_note, true);
            let mut blocks = story.map(|b| flow_blocks(doc, b, 0, FlowOpts { notes: false, ..opts }, links)).unwrap_or_default();
            links.in_note = was_in_note;
            // The space after the mark is the mark's (see `to_doc`'s `note`); a tab or more
            // spaces there are the note's own.
            if let Some(FBlock::Para(first)) = blocks.first_mut() {
                let k = first.inlines.iter().take_while(|i| matches!(i, Inline::Text(t, _) if t.is_empty())).count();
                first.inlines.drain(..k);
                if let Some(Inline::Text(t, _)) = first.inlines.first_mut()
                    && t.starts_with(' ')
                {
                    t.remove(0);
                }
                // A custom mark is written as literal text at the start of a note's own story (a
                // DOCX read has no NoteRef object there), so strip that mark here or the writer
                // would write it again in the body beside the citation label. A story that holds
                // its mark in a NoteRef object (ODF) keeps its leading text — the object is the
                // mark there, and the text is the note's own body — and auto-numbered notes have
                // an empty mark, so neither is touched. Strip only a first run that is exactly
                // the mark in the note-reference style: a body that starts with the same
                // characters, even one that is only those characters, stays.
                if !custom.is_empty()
                    && !story_holds_a_note_ref(story)
                    && story_starts_with_mark_run(doc, story, custom)
                    && matches!(first.inlines.first(), Some(Inline::Text(t, _)) if t.as_str() == custom.as_str())
                {
                    first.inlines.remove(0);
                }
            }
            let endnote = *kind == craft_wordmodel::para::NoteKind::Endnote;
            vec![Inline::Note { endnote, custom: custom.clone(), blocks, fmt: f.clone() }]
        }
        // The comment, then the replies in its thread (replies to replies too, each answering the
        // comment that starts the thread), which have no place of their own.
        InlineObject::CommentStart { id } if opts.comments => {
            let Some(c) = doc.comments.get(id) else { return Some(Vec::new()) };
            // A reply Word ranged inside its thread is written with the thread at the ranged
            // ancestor's start; its own start would write it (and its replies) again.
            if written_with_a_ranged_ancestor(doc, *id, opts, links) {
                return Some(Vec::new());
            }
            let mut out = vec![Inline::Comment { id: *id, comment: Box::new(flow_comment(doc, c, None, opts, links)) }];
            let mut thread = std::collections::BTreeSet::from([*id]);
            let mut k = 0;
            while let Some(Inline::Comment { id: at, .. }) = out.get(k) {
                let at = *at;
                k += 1;
                for (rid, r) in doc.comments.iter().filter(|(_, r)| r.parent == Some(at)) {
                    if thread.insert(*rid) {
                        out.push(Inline::Comment { id: *rid, comment: Box::new(flow_comment(doc, r, Some(*id), opts, links)) });
                    }
                }
            }
            out
        }
        InlineObject::CommentEnd { id } if opts.comments => {
            if doc.comments.contains_key(id) && !written_with_a_ranged_ancestor(doc, *id, opts, links) {
                vec![Inline::CommentEnd(*id)]
            } else {
                Vec::new()
            }
        }
        // A text box's content, without notes, comments or boxes of its own.
        // A drawing shape, text box or group (pictures have their own place below).
        InlineObject::Shape { .. } | InlineObject::Group { .. } if opts.boxes => {
            let mut inline = drawing_inline(doc, o, opts, 0, (1.0, 1.0), links)?;
            if let Inline::Shape { link, .. } | Inline::Group { link, .. } = &mut inline {
                *link = links.keep(f.link.as_deref());
            }
            vec![inline]
        }
        InlineObject::FieldStart { instr, .. } if opts.fields => vec![Inline::FieldStart(instr.clone())],
        InlineObject::FieldEnd if opts.fields => vec![Inline::FieldEnd],
        // Where a bookmark ends, so it covers its text (Word's `_GoBack` is the last edit's spot).
        InlineObject::BookmarkEnd { name } if opts.fields && name != "_GoBack" => vec![Inline::AnchorEnd(name.clone())],
        InlineObject::Field { instr, result, locked, .. } if opts.fields => {
            vec![Inline::Field { instr: instr.clone(), result: result.clone(), fmt: f.clone(), locked: *locked }]
        }
        _ => return None,
    })
}

/// The freeform a `w` × `h` frame shape with border `corner` (see
/// [`craft_wordmodel::connector::frame_width`]) draws: its outline clockwise and its hole the
/// other way, so the hole stays empty under either fill rule.
fn frame_freeform(corner: Option<u32>, w: f32, h: f32) -> craft_wordmodel::freeform::Freeform {
    use craft_wordmodel::freeform::{FreePath, Freeform};
    let (w, h) = (craft_wordmodel::geom::finite(w).max(0.0), craft_wordmodel::geom::finite(h).max(0.0));
    let t = craft_wordmodel::connector::frame_width(corner, w, h);
    let mut paths = vec![FreePath { pts: vec![[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]], closed: true }];
    if w - 2.0 * t > 0.0 && h - 2.0 * t > 0.0 {
        paths.push(FreePath { pts: vec![[t, t], [t, h - t], [w - t, h - t], [w - t, t]], closed: true });
    }
    Freeform { w, h, paths, ..Default::default() }
}

/// Comment `c` (a reply to `parent`) of `doc` as a flow comment: its text holds no comments or
/// notes of its own.
/// The flow inline for picture, shape or group `o` of `doc` (a member of groups `depth` deep),
/// its size scaled by `scale` (a group's members are in its own coordinates). A shape or text
/// box keeps its text, but not notes, comments or boxes of its own. `None` for what a flow has
/// no drawing for: a freeform's paths, a picture whose data is missing.
fn drawing_inline(doc: &Document, o: &InlineObject, opts: FlowOpts, depth: usize, scale: (f32, f32), links: &mut DrawingLinks) -> Option<Inline> {
    use craft_wordmodel::para::ShapeKind;
    let (sx, sy) = scale;
    match o {
        // A freeform needs its paths.
        InlineObject::Shape { kind, w, h, float, story, fill, stroke, stroke_width, extra, freeform, .. }
            if *kind != ShapeKind::Freeform || freeform.is_some() =>
        {
            // A connector stays one in formats that glue them (ODT, with boxes); elsewhere it is a
            // straight line.
            // A frame (a border with a hole), which the other formats have no shape for, is the
            // freeform it draws: its outline and, wound the other way, its hole.
            let frame = (*kind == ShapeKind::Frame).then(|| std::sync::Arc::new(frame_freeform(extra.corner, *w, *h)));
            let kind = match kind {
                ShapeKind::StraightConnector | ShapeKind::ElbowConnector | ShapeKind::CurvedConnector if !opts.boxes => ShapeKind::Line,
                ShapeKind::Frame => ShapeKind::Freeform,
                k => *k,
            };
            let inner = FlowOpts { notes: false, comments: false, boxes: false, ..opts };
            let part = story.and_then(|id| doc.parts.get(&id));
            let blocks = part.map(|p| flow_blocks(doc, &p.blocks, 0, inner, links)).unwrap_or_default();
            let look = BoxLook {
                fill: fill.clone().filter(|_| kind != ShapeKind::Line),
                line: stroke.filter(|_| stroke_width.is_finite() && *stroke_width > 0.0).map(|c| (c, stroke_width.min(12.0))),
                dash: extra.dash.clone(),
                arrows: (extra.arrow_start, extra.arrow_end),
                inset: part.and_then(|p| p.body.inset.is_some().then(|| p.body.insets_pt())),
                auto_fit: part.is_some_and(|p| p.body.auto_fit),
                vert: part.map(|p| p.body.vert).unwrap_or_default(),
                // Kept only while it is still the freeform it was read as.
                geometry: extra.odf_geometry.clone().filter(|_| (kind == ShapeKind::Freeform && freeform.is_some()) || kind == ShapeKind::Rectangle),
                conn: (opts.boxes && (extra.id != 0 || extra.start.is_some() || extra.end.is_some()))
                    .then(|| Box::new(crate::Conn { id: extra.id, start: extra.start, end: extra.end })),
                // A text box is named after its story; a linked one names the box it continues in.
                chain: story.filter(|_| opts.boxes).map(|id| {
                    let next = part.and_then(|p| p.body.next).map(|n| format!("Frame{n}"));
                    Box::new(crate::Chain { name: format!("Frame{id}"), next })
                }),
            };
            let path = frame.or_else(|| freeform.clone()).filter(|_| kind == ShapeKind::Freeform);
            Some(Inline::Shape { kind, w: w * sx, h: h * sy, float: kept_float(float), blocks, look, path, link: None })
        }
        InlineObject::Image { media, w, h, alt, float, ole, crop, .. } => {
            let data = doc.media.get(media)?;
            let alt = if o.is_decorative() { "" } else { alt.as_str() };
            Some(Inline::Image(Img {
                link: None,
                data: data.clone(),
                ext: media_ext(media, data),
                w: w * sx,
                h: h * sy,
                alt: alt.to_string(),
                float: kept_float(float),
                object: ole.as_deref().filter(|_| opts.boxes).and_then(|e| super::odf_object::load(doc, e)),
                crop: if opts.paras { *crop } else { [0.0; 4] },
            }))
        }
        InlineObject::Group { w, h, float, ch_w, ch_h, children, .. } if depth <= MAX_GROUP_DEPTH => {
            let ratio = |outer: f32, inner: f32| {
                let r = outer / inner;
                if r.is_finite() && r > 0.0 { r } else { 1.0 }
            };
            let inner = (sx * ratio(*w, *ch_w), sy * ratio(*h, *ch_h));
            let members: Vec<Member> = children
                .iter()
                .filter_map(|c| {
                    drawing_inline(doc, &c.obj, opts, depth + 1, inner, links).map(|inline| Member {
                        link: links.keep(c.link.as_deref()),
                        x: c.x * inner.0,
                        y: c.y * inner.1,
                        inline,
                    })
                })
                .collect();
            (!members.is_empty()).then(|| Inline::Group { w: w * sx, h: h * sy, float: kept_float(float), members, link: None })
        }
        _ => None,
    }
}

/// Keep placement, transforms, and explicit stacking metadata even for inline drawings.
/// Presence alone does not imply anchoring: the retained Float keeps its original wrap.
fn kept_float(f: &craft_wordmodel::para::Float) -> Option<Box<craft_wordmodel::para::Float>> {
    let turned = f.rot.is_finite() && f.rot.rem_euclid(360.0) > 0.001 && f.rot.rem_euclid(360.0) < 359.999;
    (f.wrap != craft_wordmodel::para::Wrap::Inline || turned || f.flip_h || f.flip_v || f.z != 0).then(|| Box::new(f.clone()))
}

fn flow_comment(doc: &Document, c: &craft_wordmodel::Comment, parent: Option<u32>, opts: FlowOpts, links: &mut DrawingLinks) -> FComment {
    let story = doc.parts.get(&c.part).map(|p| &p.blocks);
    let blocks = story.map(|b| flow_blocks(doc, b, 0, FlowOpts { notes: false, comments: false, ..opts }, links)).unwrap_or_default();
    FComment { author: c.author.clone(), initials: c.initials.clone(), date: c.date.clone(), resolved: c.resolved, parent, blocks }
}

/// Whether `li`, the list of heading `p`, is the number its outline level has from its heading
/// style's list, not a list of its own: it states that level, and the heading style of that level
/// numbers with that list there. Past Heading 6 no such style gives the written outline a number.
fn numbered_by_outline(doc: &Document, p: &Paragraph, li: &ListInfo) -> bool {
    use craft_wordmodel::props::NumRef;
    p.props.outline_level == Some(li.level)
        && li.level < 6
        && doc.styles.para_style_props(&format!("Heading{}", li.level + 1)).0.numbering == Some(NumRef { num: li.list, level: li.level })
}

/// A paragraph's list membership as the flow keeps it: without the list's identity and label
/// unless `opts` asks for them, and none for a heading numbered only through its style or
/// [`numbered_by_outline`], which a format with heading numbering of its own (ODT's outline style)
/// numbers instead, in its first six levels.
fn flow_list(doc: &Document, kind: Kind, list: Option<ListInfo>, p: &Paragraph, opts: FlowOpts) -> Option<ListInfo> {
    let mut li = list?;
    if !opts.numbering {
        li.num = 0;
    }
    if !opts.lists {
        (li.list, li.label) = (0, None);
    } else if !opts.numbered_headings
        && matches!(kind, Kind::Heading(_))
        && li.level < 6
        && (p.props.numbering.is_none() || numbered_by_outline(doc, p, &li))
    {
        return None;
    }
    li.list = list_identity(doc, li.list);
    Some(li)
}

/// The identity of `num`'s list, the same at every level so its nested items stay in it: the
/// model counts per abstract list, so nums of one abstract list with no start override are one
/// continuing sequence and share the first such num's id; a num with a start override is a list
/// of its own.
fn list_identity(doc: &Document, num: u32) -> u32 {
    let restarts = |n: &craft_wordmodel::numbering::Num| !n.start_overrides.is_empty();
    let Some(n) = doc.numbering.num(num) else { return num };
    if restarts(n) {
        return num;
    }
    doc.numbering.nums.iter().find(|m| m.abstract_id == n.abstract_id && !restarts(m)).map_or(num, |m| m.id)
}

/// The spacing and indents a paragraph sets itself (its style's are not included).
fn direct_spacing(p: &craft_wordmodel::props::ParaProps) -> Spacing {
    Spacing {
        before: p.space_before,
        after: p.space_after,
        line: p.line_spacing,
        left: p.indent_left,
        right: p.indent_right,
        first: p.indent_first,
        ..Default::default()
    }
}

/// A document paragraph as flow paragraphs: a page break character inside the text ends the
/// paragraph, and the text after it starts a new one that carries `page_break`.
/// An object's text in the flow: ASK and SET show nothing, whatever result they hold.
fn shown_text(o: &InlineObject) -> &str {
    match o {
        InlineObject::Field { instr, .. } if super::shows_nothing(instr) => "",
        o => o.plain_text(),
    }
}

pub fn flow_paras(doc: &Document, p: &Paragraph) -> Vec<Para> {
    flow_paras_in(doc, p, FlowOpts::default(), &mut DrawingLinks::default())
}

/// [`flow_paras`]; `tracked` keeps tracked changes: deleted text stays, and text carries its
/// insertion and deletion marks.
fn flow_paras_in(doc: &Document, p: &Paragraph, opts: FlowOpts, links: &mut DrawingLinks) -> Vec<Para> {
    let tracked = opts.tracked;
    let (kind, list) = para_kind(doc, p);
    let list = flow_list(doc, kind, list, p, opts);
    let mut done: Vec<Para> = Vec::new();
    // A side of width 0 (a DOCX border without `w:sz`) is drawn at the thinnest line here: no
    // format below has a border that is drawn and still takes no room (storytold/wordcraft#5065).
    let borders = if kind == Kind::Rule { None } else { p.props.borders.map(|b| b.as_drawn()).filter(|b| b.takes_room()) };
    let mut out = Para {
        kind,
        list,
        align: p.props.align,
        // Direction can come from the paragraph's style (`w:bidi` in the style's pPr).
        rtl: doc.styles.resolve_para(&p.props).bidi,
        page_break: p.props.page_break_before.unwrap_or(false),
        keep_next: p.props.keep_next.unwrap_or(false),
        inlines: Vec::new(),
        spacing: direct_spacing(&p.props),
        borders,
        section: None,
        mark_ins: None,
        mark_del: None,
        fmt_change: None,
        extra: None,
        mark: None,
        kept: None,
        wrap: None,
        index: None,
        group: None,
        item: p.props.list_item.filter(|_| list.is_none()).map(|l| l.min(8)),
    };
    out.extra = flow_para_extra(doc, &p.props, opts);
    let in_code = kind == Kind::Code;
    let mut k = 0usize;
    let mut control = OpenControl::default();
    for (range, props) in p.run_ranges() {
        let Some(text) = p.text.get(range.clone()) else { continue };
        // Deleted objects and page breaks stay out even when tracking: the flow has no marks for them.
        let hidden = props.hidden.unwrap_or(false) || props.del.is_some();
        // Formats that keep hidden text get it, marked hidden.
        let hidden_text = (props.hidden.unwrap_or(false) && !opts.chars) || (props.del.is_some() && !tracked);
        let hidden_obj = (props.hidden.unwrap_or(false) && !opts.chars) || props.del.is_some();
        let mut f = run_fmt(doc, p.props.style.as_deref(), props, in_code, opts);
        if tracked {
            (f.ins, f.del) = rev_marks(doc, props);
            f.fmt_change = props.fmt_change.as_deref().map(|c| {
                let mut old = fmt_of(&doc.styles, &c.old, in_code, opts.highlights);
                if opts.chars {
                    // Like the run itself: a monospaced font stays a font of its name, not the code flag.
                    if old.code {
                        old.code = false;
                        old.font = effective(&doc.styles, &c.old).shown_font().map(Arc::from);
                    }
                    // Hidden is carried in extra for the run itself; the old formatting needs it
                    // too, or a hidden run changed while hidden reports its old state as visible.
                    if effective(&doc.styles, &c.old).hidden == Some(true) {
                        old.extra.get_or_insert_with(Default::default).hidden = Some(true);
                    }
                }
                Box::new(FmtChange { mark: rev_mark(doc, c.rev), old })
            });
        }
        let mut buf = String::new();
        for c in text.chars() {
            if c == PAGE_BREAK {
                if !hidden {
                    out.push_text(&std::mem::take(&mut buf), &f);
                    let extra = out.extra.as_ref().and_then(|x| {
                        let mut x = (**x).clone();
                        x.drop_cap = None;
                        x.drop_cap_distance = None;
                        (x != craft_wordmodel::props::ParaProps::default()).then(|| Box::new(x))
                    });
                    let next = Para {
                        kind,
                        list: None,
                        align: p.props.align,
                        rtl: out.rtl,
                        page_break: true,
                        keep_next: p.props.keep_next.unwrap_or(false),
                        inlines: Vec::new(),
                        spacing: direct_spacing(&p.props),
                        borders,
                        section: None,
                        mark_ins: None,
                        mark_del: None,
                        fmt_change: None,
                        extra,
                        mark: None,
                        kept: None,
                        wrap: None,
                        index: None,
                        group: None,
                        // A list item's further paragraph, each piece of it.
                        item: out.item,
                    };
                    let prev = std::mem::replace(&mut out, next);
                    if prev.inlines.is_empty() {
                        out.page_break |= prev.page_break;
                        out.list = prev.list;
                    } else {
                        done.push(prev);
                    }
                }
                continue;
            }
            if c != OBJ {
                buf.push(c);
                continue;
            }
            let obj = p.objects.get(k);
            k += 1;
            control.interrupt(obj, &mut out, &f);
            // Hidden text a format leaves out, a deleted object, or a hidden drawing: not in the
            // copy (a format keeping hidden text keeps its objects too, as it keeps the text).
            if hidden_obj || obj.and_then(InlineObject::frame).is_some_and(|(_, _, f)| f.hidden) {
                continue;
            }
            let from = out.inlines.len();
            if let Some(items) = obj.and_then(|o| rich_inlines(doc, o, &f, opts, links)) {
                if !buf.is_empty() {
                    out.push_text(&std::mem::take(&mut buf), &f);
                }
                out.inlines.extend(items);
                raise_drawings(&mut out.inlines, from, props.position.filter(|_| opts.paras));
                continue;
            }
            match obj {
                Some(o @ InlineObject::Image { media, w, h, alt, float, ole, crop, .. }) => {
                    if !buf.is_empty() {
                        out.push_text(&std::mem::take(&mut buf), &f);
                    }
                    // A picture marked decorative keeps its description in the document, but
                    // exports with none (`alt=""`), so screen readers skip it.
                    let alt = if o.is_decorative() { "" } else { alt.as_str() };
                    match doc.media.get(media) {
                        Some(data) => out.inlines.push(Inline::Image(Img {
                            link: links.keep(f.link.as_deref()),
                            data: data.clone(),
                            ext: media_ext(media, data),
                            w: *w,
                            h: *h,
                            alt: alt.to_string(),
                            float: kept_float(float).filter(|_| opts.paras),
                            object: ole.as_deref().filter(|_| opts.boxes).and_then(|e| super::odf_object::load(doc, e)),
                            crop: if opts.paras { *crop } else { [0.0; 4] },
                        })),
                        None if !alt.is_empty() => buf.push_str(alt),
                        None => {}
                    }
                }
                Some(InlineObject::Graphic { alt, w, h, float, graphic }) => {
                    if !buf.is_empty() {
                        out.push_text(&std::mem::take(&mut buf), &f);
                    }
                    out.inlines.extend(graphic_inline(doc, (alt, *w, *h), float, graphic, opts));
                }
                Some(InlineObject::Equation { linear, display, math }) => {
                    if !buf.is_empty() {
                        out.push_text(&std::mem::take(&mut buf), &f);
                    }
                    // The linear format is the shared form; an equation known only by its
                    // structure gets it from there.
                    let linear = if linear.is_empty() { craft_wordmodel::math::to_linear(&math.nodes) } else { linear.clone() };
                    out.inlines.push(Inline::Equation { linear, display: *display });
                }
                Some(InlineObject::Ruby { base, ruby, .. }) => {
                    if !buf.is_empty() {
                        out.push_text(&std::mem::take(&mut buf), &f);
                    }
                    // The base text and reading, in the run's formatting; the guide's own
                    // attributes (alignment, size, raise) stay in the document model.
                    out.inlines.push(Inline::Ruby { base: base.clone(), ruby: ruby.clone(), fmt: f.clone() });
                }
                Some(InlineObject::BookmarkStart { name }) if name != "_GoBack" => {
                    if !buf.is_empty() {
                        out.push_text(&std::mem::take(&mut buf), &f);
                    }
                    out.inlines.push(Inline::Anchor(name.clone()));
                }
                Some(o @ (InlineObject::ControlStart { .. } | InlineObject::ControlEnd)) if control.object(o, opts, &mut buf, &mut out, &f) => {}
                Some(o) => buf.push_str(shown_text(o)),
                None => {}
            }
            raise_drawings(&mut out.inlines, from, props.position.filter(|_| opts.paras));
        }
        if !hidden_text {
            control.run_end(&buf, &mut out, &f);
        }
    }
    control.finish(&mut out);
    if tracked {
        let (ins, del) = rev_marks(doc, &p.mark);
        (out.mark_ins, out.mark_del) = (ins.map(Box::new), del.map(Box::new));
        // The formatting change belongs to the paragraph the mark ends.
        out.fmt_change = p.props.fmt_change.as_deref().map(|c| {
            let blank = out.inlines.is_empty();
            let (kind, mut list) = props_kind(doc, &c.old, blank);
            if let Some(li) = &mut list
                && !opts.numbering
            {
                li.num = 0;
            }
            if !opts.lists
                && let Some(li) = &mut list
            {
                (li.list, li.label) = (0, None);
            }
            // Direction resolved like the current paragraph's: the old properties' own `w:bidi`, else
            // the style's. Widow control is carried the same way, so a rejected change restores it.
            let rtl = doc.styles.resolve_para(&c.old).bidi;
            let old = Para {
                kind,
                list,
                align: c.old.align,
                rtl,
                page_break: c.old.page_break_before.unwrap_or(false),
                spacing: direct_spacing(&c.old),
                borders: c.old.borders,
                extra: flow_para_extra(doc, &c.old, opts),
                ..Default::default()
            };
            Box::new(FmtChange { mark: rev_mark(doc, c.rev), old })
        });
    }
    // The paragraph that ends a section carries its properties (the last piece of it does).
    out.section.clone_from(&p.section);
    out.mark = empty_mark(&out, p, opts);
    // Still what the file it came from had (a whole paragraph): its markup, for its format. Not
    // for one starting a page: the break may be its element's or the one before's (a break after
    // it), and only the model says which is written where.
    if opts.paras && done.is_empty() && p.props.page_break_before != Some(true) {
        // With its comments and its text boxes' text, while they're as read.
        out.kept = doc
            .kept
            .of("odt")
            .and_then(|k| {
                k.para(p).filter(|xml| (!xml.contains("<office:annotation") || k.comments_as_read(doc, p, xml)) && k.stories_as_read(doc, p))
            })
            .cloned();
        // With the group it is written as read with, if any (see `model::Group`).
        out.group = out.kept.as_ref().and_then(|_| doc.kept.of("odt")?.group(p)).map(|id| Box::new(crate::Group { links: Vec::new(), id: Some(id) }));
    }
    // The sections kept as read that it opens or closes.
    if opts.paras {
        out.wrap = doc.kept.of("odt").and_then(|k| k.wrap(p)).map(|w| Box::new(w.clone()));
    }
    done.push(out);
    done
}

/// A chart or diagram in a flow: an editable chart for formats that keep charts (ODT), a
/// diagram's drawing as a group for formats that keep shapes, else its alt text.
fn graphic_inline(
    doc: &Document,
    (alt, w, h): (&str, f32, f32),
    float: &craft_wordmodel::para::Float,
    graphic: &craft_wordmodel::graphic::Graphic,
    opts: FlowOpts,
) -> Option<Inline> {
    if let Some(spec) = graphic.chart.as_ref().filter(|_| opts.boxes) {
        return Some(Inline::Chart(crate::Chart {
            spec: spec.clone(),
            w,
            h,
            alt: alt.to_string(),
            float: kept_float(float).filter(|_| opts.paras),
            source: graphic.source.as_deref().and_then(|e| super::odf_object::load(doc, e)),
        }));
    }
    // A diagram (SmartArt) for formats without one: its drawing as a group of shapes, text boxes
    // and pictures every reader draws.
    if opts.boxes
        && let Some(group) = graphic_group(doc, (w, h), float, graphic)
    {
        return Some(group);
    }
    (!alt.trim().is_empty()).then(|| Inline::Figure(alt.to_string()))
}

/// A graphic's drawing items ([`craft_wordmodel::graphic::GraphicItem`]) as a group `w` × `h`
/// points: its shapes as shapes, its text as borderless text boxes centred on their places, its
/// pictures as pictures. `None` when nothing in it can be drawn so (paths are left out).
fn graphic_group(
    doc: &Document,
    (w, h): (f32, f32),
    float: &craft_wordmodel::para::Float,
    graphic: &craft_wordmodel::graphic::Graphic,
) -> Option<Inline> {
    use craft_wordmodel::graphic::{GraphicItem, TextAlign};
    use craft_wordmodel::para::ShapeKind;
    let ratio = |outer: f32, inner: f32| {
        let r = outer / inner;
        if r.is_finite() && r > 0.0 { r } else { 1.0 }
    };
    let (sx, sy) = (ratio(w, graphic.w), ratio(h, graphic.h));
    let finite = |r: &[f32; 4]| r.iter().all(|v| v.is_finite()) && r[2] >= 0.0 && r[3] >= 0.0;
    let plain = BoxLook { fill: None, line: None, inset: Some([0.0; 4]), ..BoxLook::default() };
    let members: Vec<Member> = graphic
        .items
        .iter()
        .take(10_000)
        .filter_map(|item| match item {
            GraphicItem::Shape { rect, kind, fill, stroke, stroke_width, alpha } if finite(rect) => {
                let look = BoxLook {
                    fill: fill
                        .map(|color| craft_wordmodel::fill::Fill::Solid {
                            color,
                            transparency: (1.0 - if alpha.is_finite() { alpha.clamp(0.0, 1.0) } else { 1.0 }) * 100.0,
                        })
                        .filter(|_| *kind != ShapeKind::Line),
                    line: stroke.filter(|_| stroke_width.is_finite() && *stroke_width > 0.0).map(|c| (c, stroke_width.min(12.0))),
                    ..plain.clone()
                };
                let inline =
                    Inline::Shape { kind: *kind, w: rect[2] * sx, h: rect[3] * sy, float: None, blocks: Vec::new(), look, path: None, link: None };
                Some(Member { link: None, x: rect[0] * sx, y: rect[1] * sy, inline })
            }
            GraphicItem::Text { rect, text, size, color, bold, align, font, .. } if finite(rect) && !text.trim().is_empty() => {
                let size = if size.is_finite() { size.clamp(1.0, 400.0) } else { 11.0 };
                // One line, centred vertically in its place as the graphic draws it.
                let line = size * 1.2;
                let (bw, bh) = (rect[2] * sx, line.max(1.0));
                let y = rect[1] * sy + (rect[3] * sy - bh) / 2.0;
                let fmt = Fmt { bold: *bold, color: Some(*color), size: Some(size), font: font.as_deref().map(Arc::from), ..Fmt::default() };
                let para = Para {
                    align: Some(match align {
                        TextAlign::Left => craft_wordmodel::Align::Left,
                        TextAlign::Right => craft_wordmodel::Align::Right,
                        _ => craft_wordmodel::Align::Center,
                    }),
                    inlines: vec![Inline::Text(text.clone(), fmt)],
                    spacing: Spacing { before: Some(0.0), after: Some(0.0), ..Spacing::default() },
                    ..Para::default()
                };
                let inline = Inline::Shape {
                    link: None,
                    kind: ShapeKind::Rectangle,
                    w: bw,
                    h: bh,
                    float: None,
                    blocks: vec![FBlock::Para(para)],
                    look: plain.clone(),
                    path: None,
                };
                Some(Member { link: None, x: rect[0] * sx, y, inline })
            }
            GraphicItem::Image { rect, media } if finite(rect) => {
                let data = doc.media.get(media)?;
                let img = Img {
                    link: None,
                    data: data.clone(),
                    ext: media_ext(media, data),
                    w: rect[2] * sx,
                    h: rect[3] * sy,
                    alt: String::new(),
                    float: None,
                    object: None,
                    crop: [0.0; 4],
                };
                Some(Member { link: None, x: rect[0] * sx, y: rect[1] * sy, inline: Inline::Image(img) })
            }
            _ => None,
        })
        .collect();
    if members.is_empty() {
        return None;
    }
    // A group is as big as its members together (ODF 1.3 §10.3.15): an invisible rectangle the
    // size of the graphic keeps the room around its drawing.
    let frame = Inline::Shape { kind: ShapeKind::Rectangle, w, h, float: None, blocks: Vec::new(), look: plain, path: None, link: None };
    let all = std::iter::once(Member { link: None, x: 0.0, y: 0.0, inline: frame }).chain(members).collect();
    Some(Inline::Group { w, h, float: kept_float(float), members: all, link: None })
}

/// The mark formatting of `out`, the last piece of `p`, when it holds no text (its height, its
/// drawings' formatting), for
/// formats that keep it (flows asked for paragraph formatting).
fn empty_mark(out: &Para, p: &Paragraph, opts: FlowOpts) -> Option<Box<CharProps>> {
    let m = CharProps { ins: None, del: None, fmt_change: None, ..p.mark.clone() };
    (opts.paras && out.textless() && !m.is_empty()).then(|| Box::new(m))
}

/// The drawings from `from` on (just added) raised by their run's position `raise` (points): a
/// drawing in line keeps it as its float's `y` (see [`crate::Img::float`]).
fn raise_drawings(inlines: &mut [Inline], from: usize, raise: Option<f32>) {
    let Some(r) = raise.filter(|r| r.is_finite() && *r != 0.0) else { return };
    for i in inlines.iter_mut().skip(from) {
        let float = match i {
            Inline::Image(img) => &mut img.float,
            Inline::Chart(c) => &mut c.float,
            Inline::Shape { float, .. } | Inline::Group { float, .. } => float,
            _ => continue,
        };
        let f = float.get_or_insert_with(Default::default);
        if f.wrap == craft_wordmodel::para::Wrap::Inline {
            f.y = r;
        }
    }
}

/// A content control of plain text being read (formats with form controls): it, its text so
/// far and that text's formatting.
#[derive(Default)]
struct OpenControl(Option<(Box<craft_wordmodel::control::ContentControl>, String, Option<Fmt>)>);

impl OpenControl {
    /// Object `obj` comes: anything but the control's end makes the control its text after all.
    fn interrupt(&mut self, obj: Option<&InlineObject>, out: &mut Para, f: &Fmt) {
        if !matches!(obj, Some(InlineObject::ControlEnd))
            && let Some((_, text, fmt)) = self.0.take()
        {
            out.push_text(&text, &fmt.unwrap_or_else(|| f.clone()));
        }
    }

    /// A content control starts or ends (`o`): whether it is one read here (a plain-text
    /// control, in a flow that keeps them).
    fn object(&mut self, o: &InlineObject, opts: FlowOpts, buf: &mut String, out: &mut Para, f: &Fmt) -> bool {
        match o {
            InlineObject::ControlStart { control: c } if opts.boxes && !c.block && plain_control(&c.kind) => {
                if !buf.is_empty() {
                    out.push_text(&std::mem::take(buf), f);
                }
                self.0 = Some((c.clone(), String::new(), None));
                true
            }
            InlineObject::ControlEnd if self.0.is_some() => {
                self.close(buf, out, f);
                true
            }
            _ => false,
        }
    }

    /// The control ends: it, with its text (the rest in `buf`), goes into `out`.
    fn close(&mut self, buf: &mut String, out: &mut Para, f: &Fmt) {
        if let Some((c, mut text, fmt)) = self.0.take() {
            text.push_str(&std::mem::take(buf));
            out.inlines.push(Inline::Control { control: c, text, fmt: fmt.unwrap_or_else(|| f.clone()) });
        }
    }

    /// A run ends with `buf`: the control's text when one is open, else the paragraph's.
    fn run_end(&mut self, buf: &str, out: &mut Para, f: &Fmt) {
        match &mut self.0 {
            Some((_, text, fmt)) => {
                text.push_str(buf);
                fmt.get_or_insert_with(|| f.clone());
            }
            None => out.push_text(buf, f),
        }
    }

    /// The paragraph ends: a control it doesn't close is its text.
    fn finish(&mut self, out: &mut Para) {
        if let Some((_, text, fmt)) = self.0.take() {
            out.push_text(&text, &fmt.unwrap_or_default());
        }
    }
}

/// A content control that holds plain text, as a form control does.
fn plain_control(kind: &craft_wordmodel::control::ControlKind) -> bool {
    use craft_wordmodel::control::ControlKind as K;
    matches!(kind, K::Text { .. } | K::CheckBox { .. } | K::DropDown { .. } | K::ComboBox { .. } | K::Date { .. })
}

/// The index kept as read starting at block `i` of `bl`, while the paragraphs it takes are all
/// as read: how many blocks, and its markup.
fn kept_index(doc: &Document, bl: &Blocks, i: usize) -> Option<(usize, std::sync::Arc<str>)> {
    let k = doc.kept.of("odt")?;
    let p = bl.get(i)?.as_para()?;
    let (n, run, xml) = k.index(p)?;
    let paras: Vec<&Paragraph> = bl.get(i..i + n)?.iter().filter_map(|b| b.as_para()).collect();
    (paras.len() == *n && craft_wordmodel::kept::run_fingerprint(paras.into_iter()) == *run).then(|| (*n, xml.clone()))
}

/// Where the text of the items before a paragraph starts.
#[derive(Default)]
struct ItemText {
    /// By level, that of its last numbered paragraph, points.
    levels: [Option<f32>; 9],
    /// The same of each level whose list a numbered paragraph further out ended, until the next one of the level.
    ended: [Option<f32>; 9],
    /// A table came after the last numbered paragraph: a list may have started anew since.
    past_table: bool,
    /// The indent of the paragraph moved out of its item last, points, while no numbered paragraph
    /// came after it. It ended the lists, but the next paragraphs may be moved out like it.
    moved_out: Option<f32>,
    /// By level, what [`next_list`] found last, so that many paragraphs in a row look once: with the lists before
    /// them, and past those.
    next: [[Option<NextList>; 2]; 9],
}

/// By level, where the text of a list starts, points: of those that go on, and of those that ended ([`ItemText`]).
type ListTexts = ([Option<f32>; 9], [Option<f32>; 9]);

/// The list that a paragraph without a number may be the header of.
#[derive(Clone, Copy)]
struct NextList {
    /// The block the search for the list ended at.
    end: usize,
    /// Where the text of the level's next numbered paragraph starts, points, when the search came to one.
    text: Option<f32>,
    /// The last block before it that is further out than the list it would head: neither it nor one
    /// before it is in the header.
    moved_out: Option<usize>,
    /// The deeper lists before the search.
    before: ListTexts,
}

impl ItemText {
    /// A numbered paragraph of level `level` with its text at `text`, points. It ends the deeper lists.
    fn numbered(&mut self, level: u8, text: f32) {
        let own = usize::from(level);
        for (list, ended) in self.levels.iter_mut().zip(&mut self.ended).skip(own + 1) {
            *ended = list.take().or(*ended);
        }
        if let (Some(list), Some(ended)) = (self.levels.get_mut(own), self.ended.get_mut(own)) {
            (*list, *ended) = (Some(text), None);
        }
        self.past_table = false;
    }

    /// A new list of level `level` started: the one that ended before it no longer counts.
    fn starts_anew(&mut self, level: u8) {
        if let Some(ended) = self.ended.get_mut(usize::from(level)) {
            *ended = None;
        }
    }

    /// Whether an item further out ended the list of level `level`, and no other one came since.
    fn has_ended(&self, level: u8) -> bool {
        self.ended.get(usize::from(level)).is_some_and(Option::is_some)
    }

    /// Whether a paragraph of level `level` at `left` is further out than the list of its level that an item
    /// further out ended, and no other one came since: it may be the header of a new one.
    fn is_out_of_ended(&self, level: u8, left: f32) -> bool {
        self.ended.get(usize::from(level)).copied().flatten().is_some_and(|text| left < text - 0.5)
    }

    /// Whether a paragraph of level `level` without a number, at `left`, still sits at its item's
    /// text. Before any numbered paragraph of the level there is no text to be out of.
    fn holds(&self, level: u8, left: f32) -> bool {
        self.text(level).is_none_or(|text| left >= text - 0.5)
    }

    /// Where the text of the last numbered paragraph of level `level` starts, points.
    fn text(&self, level: u8) -> Option<f32> {
        self.levels.get(usize::from(level)).copied().flatten()
    }
}

/// The level of numbered paragraph `p`, resolved as `rp`, and where its text starts, points.
fn numbered_text(doc: &Document, p: &Paragraph, rp: &ResolvedPara) -> Option<(u8, f32)> {
    let n = rp.numbering.filter(|n| n.num != 0)?;
    // The paragraph's own indent, else its level's, else its style's (as Word places it).
    let level = doc.numbering.level(n.num, n.level).map(|l| l.indent);
    // Nonzero character indents override point indents, including an explicit zero.
    let text = if rp.indent_chars[0] != 0.0 { rp.indent_left } else { p.props.indent_left.or(level).unwrap_or(rp.indent_left) };
    Some((n.level, text))
}

/// Whether a paragraph of this kind without a number may be in a list item, as
/// [`continues_list`](super::continues_list) has it.
fn continues_item(kind: &Kind) -> bool {
    matches!(kind, Kind::Normal | Kind::Quote | Kind::Heading(_))
}

/// Whether block `k` of `bl` is a paragraph with a tracked deleted mark, which is written as one with
/// the next paragraph.
fn joins_next(bl: &Blocks, k: usize, opts: FlowOpts) -> bool {
    opts.tracked && bl.get(k).and_then(|b| b.as_para()).is_some_and(|p| p.mark.del.is_some())
}

/// Whether block `k` of `bl` is written as one with the paragraph before it. Of one that `splits` at a
/// page break into several flow paragraphs, only the first is: the last one stands alone, and what
/// follows comes after that.
fn joined_whole(bl: &Blocks, k: usize, opts: FlowOpts, splits: impl FnOnce() -> bool) -> bool {
    k.checked_sub(1).is_some_and(|before| joins_next(bl, before, opts)) && !splits()
}

/// Whether a section kept as read ([`Para::wrap`]) opens or closes between block `k` of `bl` and the
/// one before it: a list written anew ends there. Paragraphs joined at tracked deleted marks are
/// written as one, with the sections of the first.
fn at_kept_section(doc: &Document, bl: &Blocks, k: usize, opts: FlowOpts) -> bool {
    let wrap = |k: usize| doc.kept.of("odt")?.wrap(bl.get(k)?.as_para()?);
    let Some(before) = k.checked_sub(1).filter(|before| opts.paras && !joins_next(bl, *before, opts)) else { return false };
    let first = (0..before).rev().take_while(|j| joins_next(bl, *j, opts)).last().unwrap_or(before);
    wrap(k).is_some_and(|w| !w.0.is_empty()) || wrap(first).is_some_and(|w| w.1 > 0)
}

/// The list that a paragraph of level `level` at block `i` of `bl` may be the header of: the one with
/// the level's next numbered paragraph. Other paragraphs of the list's header and its deeper items may
/// stand between, with headers of their own; body text (a heading [`flow_list`] leaves out of lists
/// too, and a kind that [`continues_list`](super::continues_list) does, unless it is written as one
/// with the paragraph before it), a paragraph moved out of a deeper item, a page break inside one, a
/// table, the end of a section, the start or end of one kept as read, an item further out, one of
/// another list and a list kept as read, which has its own header in it, end the search. The items
/// before the paragraph don't count: when it is a header, their lists have ended at every level but
/// for the deeper ones in `before`: a paragraph out of one of those is body text.
fn next_list(doc: &Document, bl: &Blocks, i: usize, level: u8, before: ListTexts, opts: FlowOpts, links: &mut DrawingLinks) -> NextList {
    let (mut list, mut at) = (None, ItemText { levels: before.0, ended: before.1, ..ItemText::default() });
    // By level, the paragraphs before its first numbered one: their blocks and indents, points.
    let mut headers: [Vec<(usize, f32)>; 9] = Default::default();
    // By level, whether an item of a list deeper still came since.
    let mut nested = [false; 9];
    // By level, the first paragraph further out than a list that ended, while no new one of the level came.
    let mut left_at = [None::<usize>; 9];
    let first_out = |left_at: &[Option<usize>; 9], from: usize| left_at.iter().skip(from).copied().flatten().min();
    let last_out = |header: &[(usize, f32)], text: f32| header.iter().rfind(|(_, left)| *left < text - 0.5).map(|(k, _)| *k);
    let mut moved_out = None;
    let none = |end: usize| NextList { end, text: None, moved_out: None, before };
    let ends_section = |k: usize| bl.get(k).and_then(|b| b.as_para()).is_some_and(|p| p.section.is_some());
    for (k, b) in bl.iter().enumerate().skip(i + 1) {
        let Block::Para(p) = &**b else { return none(k) };
        if ends_section(k - 1) || at_kept_section(doc, bl, k, opts) || (opts.paras && kept_index(doc, bl, k).is_some()) {
            return none(k);
        }
        let (kind, info) = para_kind(doc, p);
        let rp = doc.styles.resolve_para(&p.props);
        let mut splits = || {
            if !p.text.contains(PAGE_BREAK) {
                return false;
            }
            // The probe's output is discarded: do not charge its drawing links against the
            // conversion's budget (the scanned comment starts it caches stay - same document).
            let bytes = links.bytes;
            let split = flow_paras_in(doc, p, opts, links).len() > 1;
            links.bytes = bytes;
            split
        };
        let Some((l, text)) = numbered_text(doc, p, &rp) else {
            let item = p.props.list_item.filter(|l| *l >= level && at.holds(*l, rp.indent_left));
            let Some(l) = item.filter(|_| continues_item(&kind) || joined_whole(bl, k, opts, splits)) else { return none(k) };
            let is_out = at.is_out_of_ended(l, rp.indent_left);
            // One at the text of a list that ended is no header of the next one ([`flow_paras_at`]).
            if at.text(l).is_none()
                && (is_out || !at.has_ended(l))
                && let Some(header) = headers.get_mut(usize::from(l))
            {
                header.push((k, rp.indent_left));
            }
            if is_out && let Some(left_at) = left_at.get_mut(usize::from(l)) {
                left_at.get_or_insert(k);
            }
            // One further out ends the search of a deeper one for its list, so that one is body text.
            if let Some(out) = first_out(&left_at, usize::from(l) + 1) {
                return none(out);
            }
            continue;
        };
        let id = info.map(|li| list_identity(doc, li.list));
        if l < level || *list.get_or_insert(id) != id || flow_list(doc, kind, info, p, opts).is_none() {
            return none(k);
        }
        // A list's header is compared with that list, which can come after an item deeper still. A
        // deeper list ends here: its header is compared with this item, but when it had only
        // items deeper still, there is no text to compare it with.
        let own = usize::from(l);
        if let Some(own_list) = left_at.get_mut(own) {
            *own_list = None;
        }
        // No new list came for it, so it is body text.
        if let Some(out) = first_out(&left_at, own) {
            return none(out);
        }
        for (m, (header, nested)) in headers.iter_mut().zip(&mut nested).enumerate() {
            if m < own {
                *nested = true;
                continue;
            }
            let (header, nested) = (std::mem::take(header), std::mem::take(nested));
            if m == own || !nested {
                moved_out = moved_out.max(last_out(&header, text));
            }
        }
        if l == level {
            return NextList { end: k, text: Some(text), moved_out, before };
        }
        at.numbered(l, text);
        // The text after a page break in a deeper item is body text ([`flow_paras_in`]).
        if splits() {
            return none(k);
        }
    }
    none(bl.len())
}

/// The flow paragraphs of `p`, block `i` of `bl`, a list item's further paragraph only while it
/// still sits at its item's text: one moved out of it (Enter, then Decrease Indent to the margin,
/// the ruler, the Paragraph dialog…) is body text after the list. Asked of the paragraph itself,
/// so whichever command moved it, the paragraph is where it shows. Each of several in a row is
/// compared with the item's text. After a table, after an item further out ended the list of its level,
/// or after one moved out to another indent or on the other side of a kept section's start or end, one
/// further out may also be the header of a new list ([`ItemText::heads_next_list`]).
fn flow_paras_at(doc: &Document, (bl, i, p): (&Blocks, usize, &Paragraph), opts: FlowOpts, at: &mut ItemText, links: &mut DrawingLinks) -> Vec<Para> {
    let rp = doc.styles.resolve_para(&p.props);
    let mut paras = flow_paras_in(doc, p, opts, links);
    if let Some((level, text)) = numbered_text(doc, p, &rp) {
        if at.moved_out.is_some() {
            // The lists before the paragraph moved out have ended: this one is in a list after it.
            *at = ItemText::default();
        }
        at.numbered(level, text);
    } else if let Some(l) = p.props.list_item {
        // (Its own indent, or its style's.)
        let left = rp.indent_left;
        // A title, code or a rule is never in an item: it is body text wherever it is, unless it is
        // written as one with the paragraph before it.
        let in_item = paras.iter().any(|q| continues_item(&q.kind)) || joined_whole(bl, i, opts, || paras.len() > 1);
        let has_ended = at.is_out_of_ended(l, left);
        if has_ended || !at.holds(l, left) {
            let past_lists = at.past_table || at.moved_out.is_some_and(|m| (left - m).abs() > 0.5 || at_kept_section(doc, bl, i, opts));
            // Whether this paragraph heads the next list at its level (see `next_list`): that
            // list's text is no further in than it, nor the rest of its header either. Inlined
            // from the former `ItemText::heads_next_list` so the search shares this pass's links
            // (its page-break probe rescans nothing) without a ninth argument.
            let heads = in_item && (past_lists || has_ended) && {
                let mut before = if past_lists { ListTexts::default() } else { (at.levels, at.ended) };
                for texts in [&mut before.0, &mut before.1] {
                    texts.iter_mut().take(usize::from(l) + 1).for_each(|text| *text = None);
                }
                match at.next.get_mut(usize::from(l)).map(|[within, past]| if past_lists { past } else { within }) {
                    Some(next) => {
                        let list = match *next {
                            // Only paragraphs without a number came since, which the search went past.
                            Some(found) if i < found.end && found.before == before => found,
                            _ => *next.insert(next_list(doc, bl, i, l, before, opts, links)),
                        };
                        list.text.is_some_and(|text| left >= text - 0.5) && list.moved_out.is_none_or(|out| i > out)
                    }
                    None => false,
                }
            };
            if heads {
                if past_lists {
                    // The lists before the one it heads have ended.
                    *at = ItemText::default();
                } else {
                    // That one is in the item further out. Of deeper levels nothing started anew.
                    at.starts_anew(l);
                }
            } else {
                for q in &mut paras {
                    q.item = None;
                }
                if p.section.is_none() && in_item {
                    at.moved_out = Some(left);
                } else {
                    // The next paragraph is in a new section, or this one ended the lists as body text.
                    *at = ItemText::default();
                }
            }
        } else if at.moved_out.is_some() || !in_item {
            // Back in a list after the one moved out, or body text at the item's text: the items
            // before it no longer count.
            *at = ItemText::default();
        }
    } else {
        // Body text: the lists before it have ended, and where their items' text was with them.
        *at = ItemText::default();
    }
    paras
}

fn flow_blocks(doc: &Document, bl: &Blocks, depth: usize, tracked: FlowOpts, links: &mut DrawingLinks) -> Vec<FBlock> {
    let mut out = Vec::new();
    let mut skip = 0usize;
    let mut at = ItemText::default();
    for (i, b) in bl.iter().enumerate() {
        if skip > 0 {
            skip -= 1;
            continue;
        }
        // An index kept as read, while every paragraph it takes still is what was read: its
        // flow paragraphs, the first carrying its markup and how many there are.
        if tracked.paras
            && depth == 0
            && let Some(ix) = kept_index(doc, bl, i)
        {
            let from = out.len();
            for (k, b) in bl.iter().enumerate().skip(i).take(ix.0) {
                if let Block::Para(p) = &**b {
                    out.extend(flow_paras_at(doc, (bl, k, p), tracked, &mut at, links).into_iter().map(FBlock::Para));
                }
            }
            let n = out.len() - from;
            if let Some(FBlock::Para(first)) = out.get_mut(from) {
                first.index = Some(Box::new((ix.1, n)));
            }
            skip = ix.0.saturating_sub(1);
            continue;
        }
        match &**b {
            Block::Para(p) => out.extend(flow_paras_at(doc, (bl, i, p), tracked, &mut at, links).into_iter().map(FBlock::Para)),
            Block::Table(t) if depth < MAX_DEPTH => {
                at.past_table = true;
                out.push(FBlock::Table(flow_table(doc, t, depth, tracked, links)));
            }
            Block::Table(t) => {
                at.past_table = true;
                for r in &t.rows {
                    for c in &r.cells {
                        out.extend(flow_blocks(doc, &c.blocks, depth, tracked, links));
                    }
                }
            }
        }
    }
    out
}

/// Word's default cell margins (top, left, bottom, right), points.
const WORD_CELL_MARGINS: [f32; 4] = [0.0, 5.4, 0.0, 5.4];

/// What a table's style and borders give one cell, worked out as the layout does, for formats
/// that keep cell formatting (ODT) but have no table styles of Word's kind: its shading, its four
/// edges (a side without a line is a "none" border), its vertical alignment, and its text's
/// character formatting and alignment.
struct StyledCell {
    fill: Option<craft_wordmodel::props::Rgb>,
    borders: craft_wordmodel::props::Borders,
    v_align: Option<craft_wordmodel::props::VAlign>,
    chr: CharProps,
    align: Option<craft_wordmodel::Align>,
    /// The style's paragraph formatting (spacing, line spacing) under each paragraph's own.
    para: ParaProps,
}

fn styled_cell(t: &Table, style: Option<&craft_wordmodel::styles::TableStyleProps>, (ri, ci): (usize, usize), ncols: usize) -> Option<StyledCell> {
    use craft_wordmodel::props::{Border, BorderStyle, Borders};
    use craft_wordmodel::styles::{PartSet, TablePart};
    let row = t.rows.get(ri)?;
    let cell = row.cells.get(ci)?;
    let nrows = t.rows.len();
    let g = t.grid_col(ri, ci);
    let span = cell.span();
    let mut out = StyledCell {
        fill: None,
        borders: Borders::default(),
        v_align: None,
        chr: CharProps::default(),
        align: None,
        para: style.map(|s| s.para.clone()).unwrap_or_default(),
    };
    let mut part_borders = Vec::new();
    if let Some(st) = style {
        let sizes = (st.parts.band_size.unwrap_or(0), st.parts.col_band_size.unwrap_or(0));
        for part in PartSet::of_cell(&t.props.look, sizes, (ri, nrows), (g, span, ncols)).iter() {
            let f = st.part(part);
            out.fill = f.fill.or(out.fill);
            out.v_align = f.v_align.or(out.v_align);
            out.chr.overlay(&f.chr);
            out.align = f.align.or(out.align);
            if part != TablePart::WholeTable
                && let Some(b) = f.borders
            {
                part_borders.push((part, b));
            }
        }
    }
    let mut tb = style.and_then(|s| s.parts.borders).unwrap_or_default();
    if let Some(own) = t.props.borders {
        tb.overlay(&own);
    }
    let cb = cell.props.borders.unwrap_or_default();
    let rowb = row.props.exceptions.as_ref().and_then(|e| e.borders).unwrap_or_default();
    let (first_g, last_g) = (g == row.first_grid(), g + span >= ncols.saturating_sub(row.grid_after()));
    let rb = craft_wordmodel::styles::part_borders(&part_borders, (ri, nrows), (first_g, last_g));
    let edge = |own: Option<Border>, outer: bool, outer_b: Option<Border>, inner_b: Option<Border>| own.or(if outer { outer_b } else { inner_b });
    let none = Border { style: BorderStyle::None, width: 0.0, color: None, space: 0.0 };
    let top = edge(cb.top.or(if ri == 0 { rowb.top } else { rowb.between }).or(rb.top), ri == 0, tb.top, tb.between);
    let bottom = edge(cb.bottom.or(if ri + 1 == nrows { rowb.bottom } else { rowb.between }).or(rb.bottom), ri + 1 == nrows, tb.bottom, tb.between);
    let left = edge(
        cb.left.or(if first_g { rowb.left } else { rowb.inside_v }).or(if first_g { rb.left } else { rb.inside_v }),
        first_g,
        tb.left,
        tb.inside_v,
    );
    let right = edge(
        cb.right.or(if last_g { rowb.right } else { rowb.inside_v }).or(if last_g { rb.right } else { rb.inside_v }),
        last_g,
        tb.right,
        tb.inside_v,
    );
    out.borders = Borders {
        top: top.or(Some(none)),
        bottom: bottom.or(Some(none)),
        left: left.or(Some(none)),
        right: right.or(Some(none)),
        between: None,
        inside_v: None,
    };
    Some(out)
}

/// `blocks` with what a table style's character and paragraph formatting changes (see
/// [`craft_wordmodel::styles::StyleSheet::table_para_patch`]) stated on each paragraph and run.
fn with_cell_text(doc: &Document, blocks: &Blocks, styled: &StyledCell, margins: bool) -> Blocks {
    let StyledCell { chr, align, para, .. } = styled;
    if chr.is_empty() && align.is_none() && para.is_empty() && !margins {
        return blocks.clone();
    }
    blocks
        .iter()
        .enumerate()
        .map(|(index, b)| match &**b {
            Block::Para(p) => {
                let mut p = p.clone();
                let pstyle = p.props.style.clone();
                if !chr.is_empty() {
                    for r in &mut p.runs {
                        let mut props = doc.styles.table_char_patch(pstyle.as_deref(), r.props.style.as_deref(), chr);
                        props.overlay(&r.props);
                        r.props = props;
                    }
                    let mut mark = doc.styles.table_char_patch(pstyle.as_deref(), p.mark.style.as_deref(), chr);
                    mark.overlay(&p.mark);
                    p.mark = mark;
                }
                // A part's alignment is table style paragraph formatting too, under the paragraph's styles.
                let table = ParaProps { align: align.or(para.align), ..para.clone() };
                if !table.is_empty() {
                    let mut props = doc.styles.table_para_patch(&p.props, &table);
                    props.overlay(&p.props);
                    // Direct only, so no overlay carries it: a list item's further paragraph stays one.
                    props.list_item = p.props.list_item;
                    p.props = props;
                }
                if margins {
                    let resolved = doc.styles.resolve_para(&p.props);
                    // Word suppresses automatic spacing at the first and last blocks of each cell.
                    p.props.space_before = Some(if resolved.before_auto && index == 0 { 0.0 } else { resolved.space_before });
                    p.props.space_after = Some(if resolved.after_auto && index + 1 == blocks.len() { 0.0 } else { resolved.space_after });
                    // The style's or the document default's line spacing, as the margins are.
                    p.props.line_spacing = Some(resolved.line_spacing);
                }
                Arc::new(Block::Para(p))
            }
            _ => b.clone(),
        })
        .collect()
}

fn flow_table(doc: &Document, t: &Table, depth: usize, tracked: FlowOpts, links: &mut DrawingLinks) -> FTable {
    let mut rows = Vec::new();
    // Formats that keep cell formatting get the table style's and the table's borders cell by cell.
    let style = t.props.style.as_deref().and_then(|id| doc.styles.table_style(id));
    let bake = tracked.paras || tracked.cell_paragraph_margins;
    let ncols =
        t.rows.iter().map(|r| r.first_grid() + r.cells.iter().map(|c| c.span()).sum::<usize>() + r.grid_after()).max().unwrap_or(0).max(t.grid.len());
    for (ri, r) in t.rows.iter().enumerate() {
        // The look's header row is an option of the table's style (`w:tblLook/@w:firstRow`): with
        // no table style there is nothing to apply, so the first row stays an ordinary row, as in
        // Word. Only Repeat as header row makes it one then.
        let header = r.props.header || (ri == 0 && style.is_some() && t.props.look.header_row && t.rows.len() > 1);
        let mut cells = Vec::new();
        for _ in 0..r.first_grid() {
            cells.push(Cell::default());
        }
        for (ci, c) in r.cells.iter().enumerate() {
            let styled = if bake { styled_cell(t, style.as_ref(), (ri, ci), ncols) } else { None };
            let mut rowspan = 1;
            if c.props.vmerge == VMerge::Restart {
                let g = t.grid_col(ri, ci);
                for (k, below) in t.rows.iter().enumerate().skip(ri + 1) {
                    let cont = t.cell_at_grid(k, g).and_then(|i| below.cells.get(i)).is_some_and(|bc| bc.props.vmerge == VMerge::Continue);
                    if !cont {
                        break;
                    }
                    rowspan += 1;
                }
            }
            let blocks = match &styled {
                Some(st) => flow_blocks(doc, &with_cell_text(doc, &c.blocks, st, tracked.cell_paragraph_margins), depth + 1, tracked, links),
                None => flow_blocks(doc, &c.blocks, depth + 1, tracked, links),
            };
            cells.push(Cell {
                blocks,
                colspan: c.span() as u32,
                rowspan,
                covered: c.props.vmerge == VMerge::Continue,
                header,
                shading: c.props.shading.or(styled.as_ref().and_then(|s| s.fill)),
                borders: styled.as_ref().map(|s| s.borders).or(c.props.borders),
                valign: c.props.valign.or(styled.as_ref().and_then(|s| s.v_align)),
                // Formats that keep cell padding get each cell's, its table's or Word's default.
                margins: tracked.paras.then(|| c.props.resolved_margins(t.props.cell_margins.unwrap_or(WORD_CELL_MARGINS))),
                direction: c.props.text_direction,
                // Its background picture, for formats that keep cell formatting (ODT).
                picture: c.props.picture.as_deref().filter(|_| tracked.paras).and_then(|p| {
                    let data = doc.media.get(&p.media)?;
                    let img = Img {
                        link: None,
                        data: data.clone(),
                        ext: media_ext(&p.media, data),
                        w: p.size[0],
                        h: p.size[1],
                        alt: String::new(),
                        float: None,
                        object: None,
                        crop: [0.0; 4],
                    };
                    Some(Box::new(crate::CellPic { img, repeat: p.repeat, align: p.align }))
                }),
                width: None,
                vmerge_restart: c.props.vmerge == VMerge::Restart,
                synthetic_covered: false,
            });
        }
        rows.push(cells);
    }
    // Without a table style and without visible table or cell borders the table shows no grid.
    let visible = |b: &Option<craft_wordmodel::props::Borders>| b.as_ref().is_some_and(|b| b.any_visible());
    let borderless =
        t.props.style.is_none() && !visible(&t.props.borders) && t.rows.iter().flat_map(|r| &r.cells).all(|c| !visible(&c.props.borders));
    // Formats that keep them get the table's alignment, width and row heights.
    let extra = tracked.paras.then(|| {
        use craft_wordmodel::props::HeightRule;
        let heights = t
            .rows
            .iter()
            .map(|r| match (r.props.height, r.props.height_rule) {
                (Some(h), HeightRule::Exact) => Some((h, true)),
                (Some(h), HeightRule::AtLeast) => Some((h, false)),
                _ => None,
            })
            .collect::<Vec<_>>();
        super::types::TableExtra {
            align: t.props.align,
            width: t.props.width,
            width_pct: t.props.width_pct,
            heights,
            keep_rows: t.rows.iter().map(|r| r.props.cant_split).collect(),
            fixed: t.props.fixed,
            space: [t.props.space_before, t.props.space_after],
            header_rows: t.rows.iter().take_while(|r| r.props.header).count(),
            rtl: t.props.bidi_visual,
        }
    });
    // The others still get its direction (RTF's `\taprtl`), when it runs right to left.
    let extra = extra.or_else(|| t.props.bidi_visual.then(|| super::types::TableExtra { rtl: true, ..Default::default() }));
    // Kept whole for formats that ask for it: its header rows count even without the rest.
    let extra = extra.map(Box::new);
    let kept = (tracked.paras && depth == 0).then(|| doc.kept.of("odt").and_then(|k| k.table(t)).cloned()).flatten();
    let wrap = (tracked.paras && depth == 0).then(|| doc.kept.of("odt").and_then(|k| k.table_wrap(t)).cloned().map(Box::new)).flatten();
    FTable { rows, widths: t.grid.clone(), borderless, extra, kept, wrap }
}

/// The document body as a flow.
pub fn from_doc(doc: &Document) -> Flow {
    flow_of(doc, FlowOpts::default())
}

/// [`from_doc`] keeping tracked changes: deleted text stays, and text carries its insertion and
/// deletion marks ([`Fmt::ins`], [`Fmt::del`]), for formats that can write revisions (RTF).
pub fn from_doc_tracked(doc: &Document) -> Flow {
    flow_of(doc, FlowOpts { tracked: true, ..Default::default() })
}

/// [`from_doc`] keeping what `opts` asks for.
pub fn from_doc_with(doc: &Document, opts: FlowOpts) -> Flow {
    // Paragraphs kept as read are checked against the document's comments and page setup:
    // worked out once for the whole document, not once per paragraph.
    craft_wordmodel::kept::while_writing(doc, || flow_of(doc, opts))
}

/// `blocks` of `doc` (a header, footer or note) as flow blocks, keeping what `opts` asks for.
pub fn part_flow(doc: &Document, blocks: &Blocks, opts: FlowOpts) -> Vec<FBlock> {
    flow_blocks(doc, blocks, 0, opts, &mut DrawingLinks::default())
}

fn flow_of(doc: &Document, tracked: FlowOpts) -> Flow {
    let c = &doc.core;
    Flow {
        blocks: flow_blocks(doc, &doc.body, 0, tracked, &mut DrawingLinks::default()),
        meta: Meta {
            title: c.title.clone(),
            author: c.creator.clone(),
            subject: c.subject.clone(),
            keywords: c.keywords.clone(),
            description: c.description.clone(),
            created: c.created.clone(),
        },
    }
}

/// List labels in document order for list paragraphs of a flow ("1.", "a.", "•"), computed by a
/// simple per-level counter (what text exports show).
#[derive(Default)]
pub struct ListCounter {
    counts: [u32; 9],
    ordered: [bool; 9],
}

impl ListCounter {
    pub fn reset(&mut self) {
        *self = ListCounter::default();
    }
    /// Advance for `li` and return its number (1-based; bullets also count).
    pub fn next(&mut self, li: ListInfo) -> u32 {
        let lv = li.level.min(8) as usize;
        if self.ordered.get(lv).copied() != Some(li.ordered)
            && let (Some(o), Some(c)) = (self.ordered.get_mut(lv), self.counts.get_mut(lv))
        {
            *o = li.ordered;
            *c = 0;
        }
        let n = match self.counts.get_mut(lv) {
            Some(c) => {
                if *c == 0 {
                    *c = li.start.saturating_sub(1);
                }
                *c = c.saturating_add(1);
                *c
            }
            None => 1,
        };
        for d in self.counts.iter_mut().skip(lv + 1) {
            *d = 0;
        }
        n
    }
    pub fn label(&mut self, li: ListInfo) -> String {
        let n = self.next(li);
        if !li.ordered {
            return ["•", "◦", "▪"].get(li.level as usize % 3).copied().unwrap_or("•").to_string();
        }
        match li.level % 3 {
            0 => format!("{n}."),
            1 => format!("{}.", craft_wordmodel::section::letters(n)),
            _ => format!("{}.", craft_wordmodel::section::roman(n)),
        }
    }
}

#[cfg(test)]
mod stacking_tests {
    #[test]
    fn explicit_inline_stacking_preserves_wrap_without_creating_an_anchor() {
        use craft_wordmodel::para::{Float, Wrap};
        let f = Float { z: u32::MAX, ..Float::default() };
        assert_eq!(f.wrap, Wrap::Inline);
        let kept = super::kept_float(&f).unwrap();
        assert_eq!(kept.wrap, Wrap::Inline);
        assert_eq!(kept.z, u32::MAX);
        assert_eq!(kept.rot, f.rot);
        assert!(super::kept_float(&Float::default()).is_none());
    }

    /// Only a first run that is exactly the custom mark, in the note-reference style, is
    /// stripped. A story that lost its mark run keeps a body that starts with the mark's
    /// characters, even when its first run is exactly those characters.
    #[test]
    fn only_a_mark_run_is_stripped_from_a_custom_mark_note() {
        use super::{FBlock, FlowOpts, Inline, from_doc_with};
        use craft_wordmodel::para::{InlineObject, NoteKind};
        use craft_wordmodel::props::CharProps;
        use craft_wordmodel::{Block, Part, PartKind};
        let mark = || CharProps { style: Some("FootnoteReference".into()), ..Default::default() };
        let first_text = |runs: Vec<(&str, CharProps)>| {
            let mut d = craft_wordmodel::Document::new();
            // As a Portuguese Word file has it: the id translated, the name not.
            std::sync::Arc::make_mut(&mut d.styles).styles.push(craft_wordmodel::styles::Style {
                id: "Refdenotaderodap".into(),
                name: "Footnote Reference".into(),
                kind: craft_wordmodel::styles::StyleKind::Character,
                chr: CharProps { vert_align: Some(craft_wordmodel::props::VertAlign::Superscript), ..Default::default() },
                ..Default::default()
            });
            let mut story = craft_wordmodel::Paragraph::new();
            for (text, props) in runs {
                story.push_text(text, &props);
            }
            d.parts.insert(1, Part { kind: PartKind::Footnote, blocks: vec![std::sync::Arc::new(Block::Para(story))], ..Default::default() });
            let mut body = craft_wordmodel::Paragraph::new();
            body.push_object(InlineObject::NoteRef { kind: NoteKind::Footnote, id: 1, custom: "a".into() }, &Default::default());
            d.body = vec![std::sync::Arc::new(Block::Para(body))];
            let flow = from_doc_with(&d, FlowOpts { notes: true, ..Default::default() });
            let FBlock::Para(p) = &flow.blocks[0] else { panic!("{:?}", flow.blocks) };
            let Some(Inline::Note { blocks, .. }) = p.inlines.first() else { panic!("{:?}", p.inlines) };
            let Some(FBlock::Para(first)) = blocks.first() else { panic!("{blocks:?}") };
            first.inlines.iter().filter_map(|i| if let Inline::Text(t, _) = i { Some(t.as_str()) } else { None }).collect::<String>()
        };
        // The mark run, as Word writes it: its own run in the note-reference style.
        assert_eq!(first_text(vec![("a", mark()), ("and so", CharProps::default())]), "and so");
        let translated = CharProps { style: Some("Refdenotaderodap".into()), ..Default::default() };
        assert_eq!(first_text(vec![("a", translated), ("and so", CharProps::default())]), "and so");
        // The mark run is gone: the body's leading characters are the note's own.
        assert_eq!(first_text(vec![("and so", CharProps::default())]), "and so");
        // Even a first body run that is exactly the mark stays: it lacks the reference style.
        assert_eq!(first_text(vec![("a", CharProps::default()), ("nd so", CharProps { italic: Some(true), ..Default::default() })]), "and so");
        // A mark run the flow leaves out (here a tracked deletion) is not stripped either: the
        // body's own leading characters stay.
        assert_eq!(
            first_text(vec![
                ("a", CharProps { style: Some("FootnoteReference".into()), del: Some(1), ..Default::default() }),
                ("and so", CharProps::default())
            ]),
            "and so"
        );
    }

    /// An ODF-style note holds its mark in a NoteRef object inside its own story: the story's
    /// leading text is the note's body and keeps a literal `#` even when the mark is one.
    #[test]
    fn a_story_with_a_note_ref_object_keeps_its_leading_text() {
        use super::{FBlock, FlowOpts, Inline, from_doc_with};
        use craft_wordmodel::para::{InlineObject, NoteKind};
        use craft_wordmodel::{Block, Part, PartKind};
        let mut d = craft_wordmodel::Document::new();
        let mut story = craft_wordmodel::Paragraph::new();
        story.push_object(InlineObject::NoteRef { kind: NoteKind::Footnote, id: 1, custom: "#".into() }, &Default::default());
        story.push_text("#123", &Default::default());
        d.parts.insert(1, Part { kind: PartKind::Footnote, blocks: vec![std::sync::Arc::new(Block::Para(story))], ..Default::default() });
        let mut body = craft_wordmodel::Paragraph::new();
        body.push_object(InlineObject::NoteRef { kind: NoteKind::Footnote, id: 1, custom: "#".into() }, &Default::default());
        d.body = vec![std::sync::Arc::new(Block::Para(body))];
        let flow = from_doc_with(&d, FlowOpts { notes: true, ..Default::default() });
        let FBlock::Para(p) = &flow.blocks[0] else { panic!("{:?}", flow.blocks) };
        let Some(Inline::Note { blocks: note_blocks, custom, .. }) = p.inlines.first() else { panic!("{:?}", p.inlines) };
        assert_eq!(custom, "#");
        let Some(FBlock::Para(first)) = note_blocks.first() else { panic!("{note_blocks:?}") };
        assert!(matches!(first.inlines.first(), Some(Inline::Text(t, _)) if t == "#123"), "the note body keeps its leading #: {:?}", first.inlines);
    }
}

#[cfg(test)]
mod comment_tests {
    use super::*;
    use craft_wordmodel::{Comment, Part, PartKind};

    #[derive(Clone, Copy)]
    enum Obj {
        Start(u32),
        End(u32),
        Text(&'static str),
    }

    fn para(objects: &[Obj]) -> Paragraph {
        let mut p = Paragraph::new();
        for o in objects {
            match o {
                Obj::Start(id) => p.push_object(InlineObject::CommentStart { id: *id }, &Default::default()),
                Obj::End(id) => p.push_object(InlineObject::CommentEnd { id: *id }, &Default::default()),
                Obj::Text(s) => {
                    p.push_text(s, &Default::default());
                }
            }
        }
        p
    }

    /// A document whose comments are built from the `(id, parent)` pairs in `parents`, each with
    /// its own text part, and whose body is one paragraph holding `objects`.
    fn doc(parents: &[(u32, Option<u32>)], objects: &[Obj]) -> Document {
        let mut d = Document::new();
        for (id, parent) in parents {
            let part = 100 + id;
            d.parts.insert(
                part,
                Part { kind: PartKind::Comment, blocks: vec![Arc::new(Block::Para(para(&[Obj::Text("words")])))], ..Default::default() },
            );
            d.comments.insert(*id, Comment { parent: *parent, part, ..Default::default() });
        }
        d.body = vec![Arc::new(Block::Para(para(objects)))];
        d
    }

    /// The (comment ids, comment-end ids) the flow conversion of `flow` holds, in order, in its
    /// top-level paragraphs and tables.
    fn marks(flow: &Flow) -> (Vec<u32>, Vec<u32>) {
        fn walk(blocks: &[FBlock], comments: &mut Vec<u32>, ends: &mut Vec<u32>) {
            for b in blocks {
                match b {
                    FBlock::Para(p) => {
                        for i in &p.inlines {
                            match i {
                                Inline::Comment { id, comment } => {
                                    comments.push(*id);
                                    walk(&comment.blocks, comments, ends);
                                }
                                Inline::CommentEnd(id) => ends.push(*id),
                                Inline::Note { blocks, .. } => walk(blocks, comments, ends),
                                _ => {}
                            }
                        }
                    }
                    FBlock::Table(t) => {
                        for row in &t.rows {
                            for cell in row {
                                walk(&cell.blocks, comments, ends);
                            }
                        }
                    }
                }
            }
        }
        let (mut comments, mut ends) = (Vec::new(), Vec::new());
        walk(&flow.blocks, &mut comments, &mut ends);
        (comments, ends)
    }

    fn converted(d: &Document) -> (Vec<u32>, Vec<u32>) {
        marks(&from_doc_with(d, FlowOpts { comments: true, ..Default::default() }))
    }

    fn converted_with(d: &Document, notes: bool) -> (Vec<u32>, Vec<u32>) {
        marks(&from_doc_with(d, FlowOpts { comments: true, notes, ..Default::default() }))
    }

    #[test]
    fn a_ranged_reply_is_written_once_with_its_thread() {
        // Word's shape: the reply has its own range inside the comment's.
        let d = doc(&[(0, None), (1, Some(0))], &[Obj::Start(0), Obj::Start(1), Obj::Text("hello"), Obj::End(0), Obj::End(1)]);
        assert_eq!(converted(&d), (vec![0, 1], vec![0]));
    }

    #[test]
    fn sibling_and_nested_ranged_replies_are_written_once_with_the_thread() {
        // One shared set of ranges, two thread shapes: siblings under 0, and 2 under 1.
        let objects = [Obj::Start(0), Obj::Start(1), Obj::Start(2), Obj::Text("hello"), Obj::End(0), Obj::End(1), Obj::End(2)];
        let two_replies = doc(&[(0, None), (1, Some(0)), (2, Some(0))], &objects);
        assert_eq!(converted(&two_replies), (vec![0, 1, 2], vec![0]));
        let nested = doc(&[(0, None), (1, Some(0)), (2, Some(1))], &objects);
        assert_eq!(converted(&nested), (vec![0, 1, 2], vec![0]));
    }

    #[test]
    fn replies_of_a_reference_only_comment_keep_their_marks() {
        // The root has no CommentStart (the reader still pushes its CommentEnd); its replies'
        // own marks are their only place, so both replies keep theirs.
        let d =
            doc(&[(0, None), (1, Some(0)), (2, Some(0))], &[Obj::Start(1), Obj::Start(2), Obj::Text("hello"), Obj::End(0), Obj::End(1), Obj::End(2)]);
        assert_eq!(converted(&d), (vec![1, 2], vec![0, 1, 2]));
    }

    #[test]
    fn unranged_replies_stay_rangeless() {
        // Today's shape: only the root is ranged; replies live in doc.comments alone.
        let d = doc(&[(0, None), (1, Some(0)), (2, Some(0))], &[Obj::Start(0), Obj::Text("hello"), Obj::End(0)]);
        assert_eq!(converted(&d), (vec![0, 1, 2], vec![0]));
    }

    #[test]
    fn a_reply_under_a_ranged_reply_is_written_once() {
        // Reference-only root, ranged reply 1, and 2 ranged under 1: 2's marks go, 1's stay.
        let d =
            doc(&[(0, None), (1, Some(0)), (2, Some(1))], &[Obj::Start(1), Obj::Start(2), Obj::Text("hello"), Obj::End(0), Obj::End(1), Obj::End(2)]);
        assert_eq!(converted(&d), (vec![1, 2], vec![0, 1]));
    }

    #[test]
    fn a_reply_is_suppressed_by_a_root_ranged_in_a_table() {
        let mut d = doc(&[(0, None), (1, Some(0))], &[]);
        let cell = craft_wordmodel::Cell {
            blocks: vec![Arc::new(Block::Para(para(&[Obj::Start(0), Obj::Text("hello"), Obj::End(0)])))],
            ..Default::default()
        };
        let table = craft_wordmodel::Table {
            grid: vec![100.0],
            rows: vec![craft_wordmodel::Row { cells: vec![cell], ..Default::default() }],
            ..Default::default()
        };
        d.body = vec![Arc::new(Block::Table(table)), Arc::new(Block::Para(para(&[Obj::Start(1), Obj::Text("world"), Obj::End(1)])))];
        assert_eq!(converted(&d), (vec![0, 1], vec![0]));
    }

    #[test]
    fn a_corrupt_comment_chain_keeps_its_marks_and_terminates() {
        // A parent cycle: converting must terminate and neither comment may be lost.
        let cyclic = doc(&[(1, Some(2)), (2, Some(1))], &[Obj::Start(1), Obj::Start(2), Obj::Text("hello"), Obj::End(1), Obj::End(2)]);
        // The chosen semantics, locked: each cyclic comment keeps its marks, so each thread
        // expansion emits both - corrupt input only; what matters is that nothing is lost.
        let (comments, ends) = converted(&cyclic);
        assert_eq!(comments, vec![1, 2, 2, 1]);
        assert_eq!(ends, vec![1, 2]);
        // A missing parent: the reply keeps its own marks. A dangling CommentStart for the absent
        // id counts for nothing (its thread is never emitted), so it cannot suppress the reply.
        let dangling = doc(&[(1, Some(99))], &[Obj::Start(99), Obj::Start(1), Obj::Text("hello"), Obj::End(1)]);
        assert_eq!(converted(&dangling), (vec![1], vec![1]));
    }

    #[test]
    fn a_reply_under_an_unranged_reply_is_written_once_with_the_thread() {
        // Root ranged, its reply 1 unranged, and 2 ranged under 1: 2 is written with the thread
        // through 1, so its own marks go even though its immediate parent has none.
        let d = doc(&[(0, None), (1, Some(0)), (2, Some(1))], &[Obj::Start(0), Obj::Start(2), Obj::Text("hello"), Obj::End(0), Obj::End(2)]);
        assert_eq!(converted(&d), (vec![0, 1, 2], vec![0]));
    }

    #[test]
    fn a_reply_before_its_ranged_ancestor_is_written_once_with_the_thread() {
        // The reply's marks come first in the text; the ancestor's later start still emits the
        // whole thread, and an ancestor with a start but no end still ranges its replies.
        let d = doc(&[(0, None), (1, Some(0))], &[Obj::Start(1), Obj::Start(0), Obj::Text("hello"), Obj::End(0), Obj::End(1)]);
        assert_eq!(converted(&d), (vec![0, 1], vec![0]));
        let no_root_end = doc(&[(0, None), (1, Some(0))], &[Obj::Start(0), Obj::Start(1), Obj::Text("hello"), Obj::End(1)]);
        assert_eq!(converted(&no_root_end), (vec![0, 1], vec![]));
    }

    #[test]
    fn a_root_ranged_only_where_the_conversion_never_emits_keeps_the_reply() {
        // A root start in a header part, or in a comment/text-box story, is converted without
        // comments (or not at all here): it must not suppress the body reply's only marks.
        for kind in [PartKind::Header, PartKind::Comment, PartKind::TextBox] {
            let mut d = doc(&[(0, None), (1, Some(0))], &[Obj::Start(1), Obj::Text("hello"), Obj::End(1)]);
            d.parts.insert(
                200,
                Part { kind, blocks: vec![Arc::new(Block::Para(para(&[Obj::Start(0), Obj::Text("words"), Obj::End(0)])))], ..Default::default() },
            );
            assert_eq!(converted(&d), (vec![1], vec![1]), "{kind:?}");
        }
        // A root start in a deleted run is left out with the run: same answer.
        let mut d = doc(&[(0, None), (1, Some(0))], &[]);
        let mut body = Paragraph::new();
        body.push_object(InlineObject::CommentStart { id: 0 }, &CharProps { del: Some(1), ..Default::default() });
        body.push_object(InlineObject::CommentStart { id: 1 }, &Default::default());
        body.push_text("hello", &Default::default());
        body.push_object(InlineObject::CommentEnd { id: 0 }, &Default::default());
        body.push_object(InlineObject::CommentEnd { id: 1 }, &Default::default());
        d.body = vec![Arc::new(Block::Para(body))];
        assert_eq!(converted(&d), (vec![1], vec![0, 1]));
    }

    #[test]
    fn a_root_ranged_in_a_footnote_suppresses_only_when_notes_are_kept() {
        let mut d = doc(&[(0, None), (1, Some(0))], &[Obj::Start(1), Obj::Text("hello"), Obj::End(1)]);
        d.parts.insert(
            200,
            Part {
                kind: PartKind::Footnote,
                blocks: vec![Arc::new(Block::Para(para(&[Obj::Start(0), Obj::Text("words"), Obj::End(0)])))],
                ..Default::default()
            },
        );
        assert_eq!(converted_with(&d, true), (vec![], vec![]));
        assert_eq!(converted_with(&d, false), (vec![1], vec![1]));
    }

    #[test]
    fn a_chain_into_a_cycle_keeps_every_marks_place() {
        // 3 hangs under the 1<->2 cycle: the walk from 3 repeats an id, so 3 keeps its marks
        // like the cycle members themselves.
        let d = doc(
            &[(1, Some(2)), (2, Some(1)), (3, Some(1))],
            &[Obj::Start(1), Obj::Start(2), Obj::Start(3), Obj::Text("hello"), Obj::End(1), Obj::End(2), Obj::End(3)],
        );
        let (comments, ends) = converted(&d);
        assert!(comments.contains(&1) && comments.contains(&2) && comments.contains(&3), "{comments:?}");
        assert_eq!(ends, vec![1, 2, 3]);
        // A comment that is its own parent keeps its marks.
        let self_parent = doc(&[(1, Some(1))], &[Obj::Start(1), Obj::Text("hello"), Obj::End(1)]);
        assert_eq!(converted(&self_parent), (vec![1], vec![1]));
    }

    #[test]
    fn a_ranged_reply_inside_a_footnote_is_written_once_with_its_thread() {
        // The comment and its ranged reply both live in the footnote story; the note converts
        // with `notes: false`, which must not blind the scan to that story's starts.
        let mut d = doc(&[(0, None), (1, Some(0))], &[]);
        d.parts.insert(
            200,
            Part {
                kind: PartKind::Footnote,
                blocks: vec![Arc::new(Block::Para(para(&[Obj::Start(0), Obj::Start(1), Obj::Text("hello"), Obj::End(0), Obj::End(1)])))],
                ..Default::default()
            },
        );
        let mut body = Paragraph::new();
        body.push_object(InlineObject::NoteRef { kind: craft_wordmodel::para::NoteKind::Footnote, id: 200, custom: "1".into() }, &Default::default());
        d.body = vec![Arc::new(Block::Para(body))];
        let flow = from_doc_with(&d, FlowOpts { comments: true, notes: true, ..Default::default() });
        assert_eq!(marks(&flow), (vec![0, 1], vec![0]));
    }
}

#[cfg(test)]
mod drawing_link_tests {
    use super::*;

    #[test]
    fn vml_hyperlinks_share_one_conversion_budget() {
        let group = || Inline::Group {
            w: 12.0,
            h: 8.0,
            float: None,
            link: Some("root".into()),
            members: vec![Member {
                x: 0.0,
                y: 0.0,
                link: Some("member".into()),
                inline: Inline::Shape {
                    kind: craft_wordmodel::para::ShapeKind::Rectangle,
                    w: 12.0,
                    h: 8.0,
                    float: None,
                    blocks: Vec::new(),
                    look: BoxLook::default(),
                    path: None,
                    link: None,
                },
            }],
        };
        let flow = Flow {
            blocks: vec![
                FBlock::Para(Para { kind: Kind::Normal, inlines: vec![group()], ..Default::default() }),
                FBlock::Para(Para { kind: Kind::Normal, inlines: vec![group()], ..Default::default() }),
            ],
            ..Default::default()
        };
        let doc = crate::to_doc(&flow);
        // Use the real conversion consumer near its existing limit, without a
        // 64 MiB fixture. Both groups and both paragraphs share this same counter.
        let mut links = DrawingLinks { bytes: MAX_RUN_STRINGS - 14, ..Default::default() };
        let blocks = flow_blocks(&doc, &doc.body, 0, FlowOpts { boxes: true, paras: true, ..Default::default() }, &mut links);
        assert_eq!(blocks.len(), 2);
        let FBlock::Para(first) = &blocks[0] else { panic!() };
        let FBlock::Para(second) = &blocks[1] else { panic!() };
        let [Inline::Group { link: first_root, members: first_members, .. }] = first.inlines.as_slice() else { panic!("first group") };
        let [Inline::Group { link: second_root, members: second_members, .. }] = second.inlines.as_slice() else { panic!("second group") };
        assert_eq!(first_root.as_deref(), Some("root"));
        assert_eq!(first_members.len(), 1);
        assert_eq!(first_members[0].link.as_deref(), Some("member"));
        assert_eq!(second_members.len(), 1);
        assert!(second_members[0].link.is_none(), "later member exceeds the conversion's remaining bytes");
        assert_eq!(second_root.as_deref(), Some("root"), "a fitting root target remains independent of its member");
        assert_eq!(links.bytes, MAX_RUN_STRINGS);
    }
}
