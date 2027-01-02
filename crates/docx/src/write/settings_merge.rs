//! `word/settings.xml` merged into the file's original settings part.
//!
//! The model owns only some settings (`super::settings_xml`). Regenerating the part from the
//! model alone drops everything else Word stores there: compatibility options, rsids, document
//! variables, proofing state, the colour scheme mapping, "remove personal information on save"…
//! So when a file brought settings the model doesn't hold ([`has_unowned`]; the reader keeps its
//! bytes under `SETTINGS_ORIG`), the writer merges instead ([`merge`]): the original root start
//! tag (namespace declarations, `mc:Ignorable`) and every child the model doesn't own are kept
//! byte for byte; owned children come from the generated part (or go, when the model turned
//! them off); owned children the original lacks are inserted at their CT_Settings position; in
//! `w:compat` only the switches the model writes and the `compatibilityMode` setting come from the
//! generated part, and a block left empty goes. Kept children that refer to a
//! relationship are dropped unless owned: mail merge is regenerated with remapped external
//! sources by `mail_merge`. Anything unexpected returns `None`, and the generated part is written as before.

/// Children of `w:settings` the model writes (`super::settings_xml`).
const OWNED: &[&str] = &[
    "w:zoom",
    "w:removePersonalInformation",
    "w:removeDateAndTime",
    "w:displayBackgroundShape",
    "w:mirrorMargins",
    "w:gutterAtTop",
    "w:hideSpellingErrors",
    "w:hideGrammaticalErrors",
    "w:embedTrueTypeFonts",
    "w:embedSystemFonts",
    "w:saveSubsetFonts",
    "w:attachedTemplate",
    "w:linkStyles",
    "w:mailMerge",
    "w:trackRevisions",
    "w:doNotTrackMoves",
    "w:documentProtection",
    "w:defaultTabStop",
    "w:autoHyphenation",
    "w:consecutiveHyphenLimit",
    "w:hyphenationZone",
    "w:doNotHyphenateCaps",
    "w:evenAndOddHeaders",
    "w:drawingGridHorizontalSpacing",
    "w:drawingGridVerticalSpacing",
    "w:characterSpacingControl",
    "w:footnotePr",
    "w:endnotePr",
    "m:mathPr",
];

/// Owned children whose original, when there is one, is kept as is.
const KEEP_ORIGINAL: &[&str] = &["m:mathPr", "w:displayBackgroundShape"];

/// CT_Settings' sequence (ECMA-376 §17.15.1.78), for placing inserted children.
const ORDER: &[&str] = &[
    "w:writeProtection",
    "w:view",
    "w:zoom",
    "w:removePersonalInformation",
    "w:removeDateAndTime",
    "w:doNotDisplayPageBoundaries",
    "w:displayBackgroundShape",
    "w:printPostScriptOverText",
    "w:printFractionalCharacterWidth",
    "w:printFormsData",
    "w:embedTrueTypeFonts",
    "w:embedSystemFonts",
    "w:saveSubsetFonts",
    "w:saveFormsData",
    "w:mirrorMargins",
    "w:alignBordersAndEdges",
    "w:bordersDoNotSurroundHeader",
    "w:bordersDoNotSurroundFooter",
    "w:gutterAtTop",
    "w:hideSpellingErrors",
    "w:hideGrammaticalErrors",
    "w:activeWritingStyle",
    "w:proofState",
    "w:formsDesign",
    "w:attachedTemplate",
    "w:linkStyles",
    "w:stylePaneFormatFilter",
    "w:stylePaneSortMethod",
    "w:documentType",
    "w:mailMerge",
    "w:revisionView",
    "w:trackRevisions",
    "w:doNotTrackMoves",
    "w:doNotTrackFormatting",
    "w:documentProtection",
    "w:autoFormatOverride",
    "w:styleLockTheme",
    "w:styleLockQFSet",
    "w:defaultTabStop",
    "w:autoHyphenation",
    "w:consecutiveHyphenLimit",
    "w:hyphenationZone",
    "w:doNotHyphenateCaps",
    "w:showEnvelope",
    "w:summaryLength",
    "w:clickAndTypeStyle",
    "w:defaultTableStyle",
    "w:evenAndOddHeaders",
    "w:bookFoldRevPrinting",
    "w:bookFoldPrinting",
    "w:bookFoldPrintingSheets",
    "w:drawingGridHorizontalSpacing",
    "w:drawingGridVerticalSpacing",
    "w:displayHorizontalDrawingGridEvery",
    "w:displayVerticalDrawingGridEvery",
    "w:doNotUseMarginsForDrawingGridOrigin",
    "w:drawingGridHorizontalOrigin",
    "w:drawingGridVerticalOrigin",
    "w:doNotShadeFormData",
    "w:noPunctuationKerning",
    "w:characterSpacingControl",
    "w:printTwoOnOne",
    "w:strictFirstAndLastChars",
    "w:noLineBreaksAfter",
    "w:noLineBreaksBefore",
    "w:savePreviewPicture",
    "w:doNotValidateAgainstSchema",
    "w:saveInvalidXml",
    "w:ignoreMixedContent",
    "w:alwaysShowPlaceholderText",
    "w:doNotDemarcateInvalidXml",
    "w:saveXmlDataOnly",
    "w:useXSLTWhenSaving",
    "w:saveThroughXslt",
    "w:showXMLTags",
    "w:alwaysMergeEmptyNamespace",
    "w:updateFields",
    "w:hdrShapeDefaults",
    "w:footnotePr",
    "w:endnotePr",
    "w:compat",
    "w:docVars",
    "w:rsids",
    "m:mathPr",
    "w:attachedSchema",
    "w:themeFontLang",
    "w:clrSchemeMapping",
    "w:doNotIncludeSubdocsInStats",
    "w:doNotAutoCompressPictures",
    "w:forceUpgrade",
    "w:captions",
    "w:readModeInkLockDown",
    "w:smartTagType",
    "sl:schemaLibrary",
    "w:shapeDefaults",
    "w:doNotEmbedSmartTags",
    "w:decimalSymbol",
    "w:listSeparator",
];

fn rank(name: &str) -> usize {
    ORDER.iter().position(|n| *n == name).unwrap_or(ORDER.len())
}

/// A child element of the root: its qualified name and byte span.
struct Child {
    name: String,
    start: usize,
    end: usize,
    canonical: Option<crate::xml::El>,
}

/// Byte index of the `>` that ends the tag at the start of `s`, skipping quoted attribute values.
fn tag_end(s: &str) -> Option<usize> {
    let mut quote = None;
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '>') => return Some(i),
            _ => {}
        }
    }
    None
}

/// The root start tag's span end and the root's direct children, or `None` for anything the
/// scanner doesn't expect (CDATA, DOCTYPE, a different root).
fn children(xml: &str, root: &str) -> Option<(usize, usize, Vec<Child>)> {
    if let Some((open, close, namespaced)) = crate::children::namespaced_children(xml, root, false) {
        return Some((
            open,
            close,
            namespaced.into_iter().map(|child| Child { name: child.name, start: child.start, end: child.end, canonical: child.canonical }).collect(),
        ));
    }
    let open = xml.find(&format!("<{root}"))?;
    let open_end = open + tag_end(xml.get(open..)?)? + 1;
    if xml.get(open_end - 2..open_end)? == "/>" {
        return None;
    }
    let close = xml.rfind(&format!("</{root}>"))?;
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut i = open_end;
    let mut cur: Option<(String, usize)> = None;
    while i < close {
        let rest = xml.get(i..close)?;
        let Some(lt) = rest.find('<') else { break };
        let at = i + lt;
        let tail = xml.get(at..close)?;
        if tail.starts_with("<!--") {
            i = at + tail.find("-->")? + 3;
            continue;
        }
        if tail.starts_with("<![CDATA[") || tail.starts_with("<!") {
            return None;
        }
        if tail.starts_with("<?") {
            i = at + tail.find("?>")? + 2;
            continue;
        }
        let gt = at + tag_end(tail)? + 1;
        let tag = xml.get(at..gt)?;
        if tag.starts_with("</") {
            depth = depth.checked_sub(1)?;
            if depth == 0 {
                let (name, s) = cur.take()?;
                out.push(Child { name, start: s, end: gt, canonical: None });
            }
        } else {
            let name: String = tag.get(1..)?.chars().take_while(|c| !c.is_whitespace() && *c != '>' && *c != '/').collect();
            let selfclose = tag.ends_with("/>");
            if depth == 0 {
                if selfclose {
                    out.push(Child { name, start: at, end: gt, canonical: None });
                } else {
                    cur = Some((name, at));
                    depth = 1;
                }
            } else if !selfclose {
                depth += 1;
            }
        }
        i = gt;
    }
    if depth != 0 {
        return None;
    }
    Some((open_end, close, out))
}

/// The WordprocessingML namespace, transitional: what a settings root names the Word namespace
/// with unless it is a Strict document.
const WORD_URI: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

/// The `w:compat` switches the model writes (`super::settings`).
const OWNED_COMPAT_SWITCHES: &[&str] =
    &["w:doNotExpandShiftReturn", "w:adjustLineHeightInTable", "w:doNotUseHTMLParagraphAutoSpacing", "w:allowSpaceOfSameStyleInTable"];

/// CT_Compat's sequence (ECMA-376 §17.15.3.9), for placing inserted switches.
const CT_COMPAT_ORDER: &[&str] = &[
    "useSingleBorderforContiguousCells",
    "wpJustification",
    "noTabHangInd",
    "noLeading",
    "spaceForUL",
    "noColumnBalance",
    "balanceSingleByteDoubleByteWidth",
    "noExtraLineSpacing",
    "doNotLeaveBackslashAlone",
    "ulTrailSpace",
    "doNotExpandShiftReturn",
    "spacingInWholePoints",
    "lineWrapLikeWord6",
    "printBodyTextBeforeHeader",
    "printColBlack",
    "wpSpaceWidth",
    "showBreaksInFrames",
    "subFontBySize",
    "suppressBottomSpacing",
    "suppressTopSpacing",
    "suppressSpacingAtTopOfPage",
    "suppressTopSpacingWP",
    "suppressSpBfAfterPgBrk",
    "swapBordersFacingPages",
    "convMailMergeEsc",
    "truncateFontHeightsLikeWP6",
    "mwSmallCaps",
    "usePrinterMetrics",
    "doNotSuppressParagraphBorders",
    "wrapTrailSpaces",
    "footnoteLayoutLikeWW8",
    "shapeLayoutLikeWW8",
    "alignTablesRowByRow",
    "forgetLastTabAlignment",
    "adjustLineHeightInTable",
    "autoSpaceLikeWord95",
    "noSpaceRaiseLower",
    "doNotUseHTMLParagraphAutoSpacing",
    "layoutRawTableWidth",
    "layoutTableRowsApart",
    "useWord97LineBreakRules",
    "doNotBreakWrappedTables",
    "doNotSnapToGridInCell",
    "selectFldWithFirstOrLastChar",
    "applyBreakingRules",
    "doNotWrapTextWithPunct",
    "doNotUseEastAsianBreakRules",
    "useWord2002TableStyleRules",
    "growAutofit",
    "useFELayout",
    "useNormalStyleForList",
    "doNotUseIndentAsNumberingTabStop",
    "useAltKinsokuLineBreakRules",
    "allowSpaceOfSameStyleInTable",
    "doNotSuppressIndentation",
    "doNotAutofitConstrainedTables",
    "autofitToFirstFixedWidthCell",
    "underlineTabInNumList",
    "displayHangulFixedWidth",
    "splitPgBreakAndParaMark",
    "doNotVertAlignCellWithSp",
    "doNotBreakConstrainedForcedTable",
    "doNotVertAlignInTxbx",
    "useAnsiKerningPairs",
    "cachedColBalance",
    "compatSetting",
];

/// Position of a `w:`-prefixed `w:compat` child in [`CT_COMPAT_ORDER`]; `None` for anything else.
fn compat_rank(local: &str) -> Option<usize> {
    CT_COMPAT_ORDER.iter().position(|n| *n == local)
}

/// Is this `w:compat` child Word's `compatibilityMode` setting? The reader's own rule: the
/// setting's name, and a `w:uri` that names Word's own namespace (another application's
/// setting is not ours to replace).
fn is_compat_mode_child(child: &Child, text: &str) -> bool {
    match &child.canonical {
        Some(element) => {
            element.attr("w:name") == Some("compatibilityMode")
                && element.attr("w:uri").is_none_or(|uri| uri == "http://schemas.microsoft.com/office/word")
        }
        None => is_compat_mode_text(text),
    }
}

/// Is this markup Word's `compatibilityMode` setting? The name is read without its prefix, so
/// an aliased or default-namespace element is recognised too.
fn is_compat_mode_text(child: &str) -> bool {
    let mut reader = quick_xml::Reader::from_str(child);
    let Ok(quick_xml::events::Event::Start(e) | quick_xml::events::Event::Empty(e)) = reader.read_event() else { return false };
    if e.name().local_name().as_ref() != b"compatSetting" {
        return false;
    }
    let mut name = false;
    let mut owned_uri = true;
    for attr in e.attributes().with_checks(false).flatten() {
        match attr.key.local_name().as_ref() {
            b"name" => name = attr.value.as_ref() == b"compatibilityMode",
            b"uri" => owned_uri = attr.value.as_ref() == b"http://schemas.microsoft.com/office/word",
            _ => {}
        }
    }
    name && owned_uri
}

/// The WordprocessingML name of a compat child: its local name, when the child is in the
/// WordprocessingML namespace. The canonical tree knows it; otherwise the name is resolved
/// against the block's scope.
fn word_child(child: &Child, scope: &[(String, String)], word_uri: &str) -> Option<String> {
    if let Some(element) = &child.canonical {
        return element.name.strip_prefix("w:").map(str::to_string);
    }
    let (prefix, local) = match child.name.split_once(':') {
        Some((prefix, local)) => (prefix.to_string(), local.to_string()),
        None => (String::new(), child.name.clone()),
    };
    let uri = scope.iter().find(|(declared, _)| declared == &prefix).map(|(_, uri)| uri.as_str())?;
    if uri != word_uri {
        return None;
    }
    Some(local)
}

/// The children of a `w:compat` block, with the canonical names the settings scan resolved for
/// them, and where its closing tag starts. The block's own markup is scanned as it is written,
/// so a block that inherits its namespace from the settings root is read the same way; the
/// names come from the parsed tree.
fn compat_children(fragment: &str, canonical: Option<&crate::xml::El>) -> Option<(Vec<Child>, usize)> {
    let (_, _, root_name, _) = crate::children::first_element(fragment)?;
    let (_, close, written) = crate::children::children(fragment, &root_name)?;
    let mut kids: Vec<Child> = written.into_iter().map(|kid| Child { name: kid.name, start: kid.start, end: kid.end, canonical: None }).collect();
    if let Some(canonical) = canonical {
        let canonical_kids: Vec<_> = canonical.els().collect();
        if canonical_kids.len() != kids.len() {
            return None;
        }
        for (child, element) in kids.iter_mut().zip(canonical_kids) {
            child.name.clone_from(&element.name);
            child.canonical = Some(element.clone());
        }
    }
    Some((kids, close))
}

/// The original `w:compat` with what the model owns in it taken from the generated one (`""`
/// when the model writes none): its switches, and the `compatibilityMode` setting. A block left
/// without children goes (`""`).
fn merge_compat(orig: &str, generated: &str, canonical: Option<&crate::xml::El>, outer_scope: &[(String, String)], word_uri: &str) -> Option<String> {
    let g_kids = children(generated, "w:compat").map(|(_, _, kids)| kids).unwrap_or_default();
    let g_child = |pred: &dyn Fn(&Child, &str) -> bool| g_kids.iter().find_map(|k| generated.get(k.start..k.end).filter(|text| pred(k, text)));
    let (_, open_end, root_name, empty) = crate::children::first_element(orig)?;
    // The block as it is written: an empty block is expanded to hold what the model owns. The
    // slash that closes it is the tag's own, outside any quoted attribute value.
    let slash = orig.get(..open_end).and_then(|tag| tag.strip_suffix('>')).map_or(open_end, |head| head.trim_end().len() - 1);
    let mut base = orig.to_string();
    let root_end = if empty { slash + 1 } else { open_end };
    if empty {
        base.replace_range(slash..open_end, &format!("></{root_name}>"));
    }
    // The block's own declarations come first: they are the ones in scope for its children.
    let mut scope = root_declarations(base.get(..root_end)?, &root_name);
    for (prefix, uri) in outer_scope {
        if !scope.iter().any(|(declared, _)| declared == prefix) {
            scope.push((prefix.clone(), uri.clone()));
        }
    }
    let (kids, close) = compat_children(&base, canonical)?;
    // The prefix the generated markup names the WordprocessingML namespace with: the one the
    // block leaves in scope for it, or a fresh one the block declares. A block that shadows `w`
    // keeps the binding it was written with.
    let w_binding = scope.iter().find(|(prefix, _)| prefix == "w").map(|(_, uri)| uri.as_str());
    let (prefix, declare) = if w_binding == Some(word_uri) {
        ("w".to_string(), false)
    } else if let Some((alias, _)) = scope.iter().find(|(prefix, uri)| !prefix.is_empty() && uri == word_uri) {
        (alias.clone(), false)
    } else {
        (fresh_ns_prefix("w", &scope), true)
    };
    let generated_markup = |text: &str| rewrite_xml_prefix(text, "w", &prefix).unwrap_or_else(|| text.to_string());
    // What the model owns: the switches it writes, and every Word compatibility mode.
    let mut removed = vec![false; kids.len()];
    for (i, kid) in kids.iter().enumerate() {
        let Some(local) = word_child(kid, &scope, word_uri) else { continue };
        let owned_switch = OWNED_COMPAT_SWITCHES.iter().any(|sw| sw.strip_prefix("w:") == Some(local.as_str()));
        let owned_mode = local == "compatSetting" && is_compat_mode_child(kid, base.get(kid.start..kid.end)?);
        if owned_switch || owned_mode {
            removed[i] = true;
        }
    }
    // What the model writes goes in CT_Compat's order among the children that stay.
    let mut inserts: Vec<(usize, String)> = Vec::new();
    let anchor = |local: &str, removed: &[bool]| {
        let Some(rank) = compat_rank(local) else { return close };
        kids.iter()
            .enumerate()
            .filter(|(i, _)| !removed[*i])
            .find(|(_, kid)| word_child(kid, &scope, word_uri).and_then(|kid| compat_rank(&kid)).is_some_and(|r| r > rank))
            .map(|(_, kid)| kid.start)
            .unwrap_or(close)
    };
    for sw in OWNED_COMPAT_SWITCHES {
        let Some(text) = g_child(&|k, _| k.name == *sw) else { continue };
        let Some(local) = sw.strip_prefix("w:") else { continue };
        inserts.push((anchor(local, &removed), generated_markup(text)));
    }
    // The generated mode goes where CT_Compat lists it; the ones the file brought are gone.
    if let Some(text) = g_child(&|_, text| is_compat_mode_text(text)) {
        inserts.push((anchor("compatSetting", &removed), generated_markup(text)));
    }
    // The block, with the model's own markup in it and the rest as it was written.
    let mut out = String::with_capacity(base.len() + 64);
    let mut pos = 0usize;
    for (i, kid) in kids.iter().enumerate() {
        out.push_str(base.get(pos..kid.start)?);
        for (_, text) in inserts.iter().filter(|(at, _)| *at == kid.start) {
            out.push_str(text);
        }
        if !removed[i] {
            out.push_str(base.get(kid.start..kid.end)?);
        }
        pos = kid.end;
    }
    out.push_str(base.get(pos..close)?);
    for (_, text) in inserts.iter().filter(|(at, _)| *at == close) {
        out.push_str(text);
    }
    out.push_str(base.get(close..)?);
    if declare {
        out.insert_str(root_end - 1, &format!(" xmlns:{prefix}=\"{word_uri}\""));
    }
    // A block left without children goes.
    if compat_children(&out, None).is_some_and(|(kids, _)| kids.is_empty()) {
        return Some(String::new());
    }
    Some(out)
}

fn namespace_uri(xml: &str, prefix: &str) -> Option<String> {
    let (_, _, root, _) = crate::children::first_element(xml)?;
    let tag = xml.get(..crate::children::first_element(xml)?.1)?;
    let start = craft_xml::Options::default().first_start(tag.as_bytes(), root.as_str())?;
    start.ns_decls().find(|(declared, _)| *declared == prefix).map(|(_, uri)| uri.to_string())
}

/// The namespace declarations of a root start tag.
fn root_declarations(tag: &str, root_name: &str) -> Vec<(String, String)> {
    let Some(start) = craft_xml::Options::default().first_start(tag.as_bytes(), root_name) else {
        return Vec::new();
    };
    start.ns_decls().map(|(prefix, uri)| (prefix.to_string(), uri.to_string())).collect()
}

/// Does `original` (a settings part) hold anything the model doesn't write? Then the reader keeps
/// it for [`merge`]. False for parts WordCraft wrote itself, and for anything it can't scan.
pub fn has_unowned(original: &[u8]) -> bool {
    let Some(xml) = std::str::from_utf8(original).ok() else { return false };
    let Some((_, _, kids)) = children(xml, "w:settings") else { return false };
    if kids.iter().any(|child| child.name == "w:mailMerge") {
        let Some(parsed) = crate::xml::parse(original).ok() else { return false };
        if kids.len() == parsed.els().count()
            && kids.iter().zip(parsed.els()).any(|(child, element)| child.name == "w:mailMerge" && element.name != "w:mailMerge")
        {
            return true;
        }
    }
    kids.iter().any(|k| match k.name.as_str() {
        // Anything in `w:compat` beyond its own tag and the compatibility mode.
        "w:compat" => k.canonical.as_ref().map_or_else(
            || {
                xml.get(k.start..k.end).is_some_and(|c| {
                    let mode = usize::from(c.contains("w:name=\"compatibilityMode\""));
                    c.matches("<w:").count().saturating_sub(1 + mode) > 0
                })
            },
            |compat| {
                compat.els().any(|child| {
                    !OWNED_COMPAT_SWITCHES.contains(&child.name.as_str())
                        // The reader's own rule: a mode it reads is a mode it writes back.
                        && !(child.name == "w:compatSetting"
                            && child.attr("w:name") == Some("compatibilityMode")
                            && child.attr("w:uri").is_none_or(|uri| uri == "http://schemas.microsoft.com/office/word"))
                })
            },
        ),
        n => !OWNED.contains(&n),
    })
}

/// The merged settings part, or `None` to fall back to `generated`.
fn root_tag_for_generated(orig: &str, open_end: usize, kids: &[Child]) -> Option<(String, bool, String)> {
    let root_name = crate::children::first_element(orig)?.2;
    let mut root_tag = orig.get(..open_end)?.to_string();
    let start = craft_xml::Options::default().first_start(root_tag.as_bytes(), root_name.as_str())?;
    let declarations: Vec<(String, String)> = start.ns_decls().map(|(prefix, uri)| (prefix.to_string(), uri.to_string())).collect();
    let root_prefix = root_name.split_once(':').map_or("", |(prefix, _)| prefix);
    let root_uri = declarations.iter().find(|(prefix, _)| prefix == root_prefix).map_or("", |(_, uri)| uri.as_str());
    let strict = root_uri == "http://purl.oclc.org/ooxml/wordprocessingml/main";
    let recognized = strict || root_uri == "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    if !recognized {
        for prefix in ["w", "m", "r"] {
            if kids.iter().any(|kid| kid.name.starts_with(&format!("{prefix}:"))) && !declarations.iter().any(|(declared, _)| declared == prefix) {
                return None;
            }
        }
        return Some((root_tag, false, "r".to_string()));
    }
    let expected = [
        (
            "w",
            if strict { "http://purl.oclc.org/ooxml/wordprocessingml/main" } else { "http://schemas.openxmlformats.org/wordprocessingml/2006/main" },
        ),
        ("m", if strict { "http://purl.oclc.org/ooxml/officeDocument/math" } else { "http://schemas.openxmlformats.org/officeDocument/2006/math" }),
        (
            "r",
            if strict {
                "http://purl.oclc.org/ooxml/officeDocument/relationships"
            } else {
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
            },
        ),
    ];
    fn uses(element: &crate::xml::El, prefix: &str) -> bool {
        element.name.starts_with(&format!("{prefix}:"))
            || element.attrs.iter().any(|(name, _)| name.starts_with(&format!("{prefix}:")))
            || element.els().any(|child| uses(child, prefix))
    }
    let mut additions = String::new();
    let mut generated_r = "r".to_string();
    for (prefix, uri) in expected {
        if !kids.iter().any(|kid| kid.name.starts_with(&format!("{prefix}:")) || kid.canonical.as_ref().is_some_and(|element| uses(element, prefix)))
        {
            continue;
        }
        match declarations.iter().find(|(declared, _)| declared == prefix) {
            Some((_, declared)) if declared == uri => {}
            Some(_) if prefix == "r" => {
                if let Some((alias, _)) = declarations.iter().find(|(alias, declared)| !alias.is_empty() && declared == uri) {
                    generated_r.clone_from(alias);
                } else {
                    generated_r = fresh_ns_prefix("r", &declarations);
                    additions.push_str(&format!(" xmlns:{generated_r}=\"{uri}\""));
                }
            }
            Some(_) => return None,
            None => additions.push_str(&format!(" xmlns:{prefix}=\"{uri}\"")),
        }
    }
    if !additions.is_empty() {
        let at = root_tag.rfind('>')?;
        root_tag.insert_str(at, &additions);
    }
    Some((root_tag, strict, generated_r))
}

fn fresh_ns_prefix(base: &str, declarations: &[(String, String)]) -> String {
    let mut n = 1;
    loop {
        let prefix = format!("{base}{n}");
        if !declarations.iter().any(|(declared, _)| declared == &prefix) {
            return prefix;
        }
        n += 1;
    }
}

fn rewrite_xml_prefix(markup: &str, from: &str, to: &str) -> Option<String> {
    if from == to {
        return Some(markup.to_string());
    }
    let mut out = String::with_capacity(markup.len());
    let mut pos = 0;
    while pos < markup.len() {
        let Some(relative) = markup.get(pos..)?.find('<') else {
            out.push_str(markup.get(pos..)?);
            break;
        };
        let at = pos + relative;
        out.push_str(markup.get(pos..at)?);
        let end = at + tag_end(markup.get(at..)?)? + 1;
        let tag = markup.get(at..end)?;
        let mut i = 0;
        let mut quote = None;
        while i < tag.len() {
            let rest = tag.get(i..)?;
            let name_start = i == 1
                || (i == 2 && tag.starts_with("</"))
                || (quote.is_none() && tag.as_bytes().get(i.wrapping_sub(1)).is_some_and(u8::is_ascii_whitespace));
            if quote.is_none() && name_start && rest.starts_with(&format!("{from}:")) {
                out.push_str(to);
                out.push(':');
                i += from.len() + 1;
                continue;
            }
            let ch = rest.chars().next()?;
            out.push(ch);
            if matches!(ch, '\'' | '"') {
                quote = if quote == Some(ch) {
                    None
                } else if quote.is_none() {
                    Some(ch)
                } else {
                    quote
                };
            }
            i += ch.len_utf8();
        }
        pos = end;
    }
    Some(out)
}

pub fn merge(original: &[u8], generated: &[u8]) -> Option<Vec<u8>> {
    let orig = std::str::from_utf8(original).ok()?;
    let gen_s = std::str::from_utf8(generated).ok()?;
    let (o_open, o_close, mut o_kids) = children(orig, "w:settings")?;
    let (_, _, g_kids) = children(gen_s, "w:settings")?;
    // Mail merge is regenerated from the namespace-aware tree. Recognise the same children
    // here, including local/default aliases, so a recovered save can remove the original too.
    // Keep every other child's existing byte-preserving merge policy.
    if o_kids.iter().any(|child| child.name.rsplit(':').next() == Some("mailMerge")) {
        let parsed = crate::xml::parse(original).ok()?;
        if parsed.els().count() != o_kids.len() {
            return None;
        }
        for (child, element) in o_kids.iter_mut().zip(parsed.els()) {
            if element.name == "w:mailMerge" || child.name == "w:mailMerge" {
                child.name.clone_from(&element.name);
            }
        }
    }
    // Generated children use canonical prefixes; add missing bindings without changing the original ones.
    let (root_tag, strict, generated_r) = root_tag_for_generated(orig, o_open, &g_kids)?;
    // The namespace the settings root names WordprocessingML with, and whether the merged root
    // binds the `w` prefix to it.
    let root_name = crate::children::first_element(orig)?.2;
    let root_prefix = root_name.split_once(':').map_or("", |(prefix, _)| prefix);
    let word_uri = namespace_uri(orig, root_prefix).unwrap_or_else(|| WORD_URI.to_string());
    let scope = root_declarations(&root_tag, &root_name);
    let g_text = |k: &Child| {
        let text = gen_s.get(k.start..k.end)?;
        // Only this generated child declares its own canonical aliases. Match the retained
        // settings root; a fallback to the generated part keeps its Transitional declarations.
        let value = if strict && k.name == "w:mailMerge" {
            text.replace(
                r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#,
                r#"xmlns:w="http://purl.oclc.org/ooxml/wordprocessingml/main""#,
            )
            .replace(
                r#"xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#,
                r#"xmlns:r="http://purl.oclc.org/ooxml/officeDocument/relationships""#,
            )
        } else {
            text.to_string()
        };
        rewrite_xml_prefix(&value, "r", &generated_r)
    };
    let mut used = vec![false; g_kids.len()];
    let mark = |name: &str, used: &mut Vec<bool>| -> Option<usize> {
        let gi = g_kids.iter().enumerate().position(|(i, g)| g.name == name && !used.get(i).copied().unwrap_or(true))?;
        if let Some(u) = used.get_mut(gi) {
            *u = true;
        }
        Some(gi)
    };
    let mut out: Vec<(String, String)> = Vec::new();
    for k in &o_kids {
        let text = orig.get(k.start..k.end)?;
        if KEEP_ORIGINAL.contains(&k.name.as_str()) {
            // The model reads these only partly (math settings) or writes them only in one case
            // (the background shape flag, with a page colour): the original wins.
            mark(&k.name, &mut used);
            out.push((k.name.clone(), text.to_string()));
        } else if OWNED.contains(&k.name.as_str()) {
            if let Some(gi) = mark(&k.name, &mut used) {
                out.push((k.name.clone(), g_text(g_kids.get(gi)?)?));
            }
        } else if k.name == "w:compat" {
            let g_compat = mark("w:compat", &mut used).and_then(|gi| g_text(g_kids.get(gi)?));
            let merged = merge_compat(text, g_compat.as_deref().unwrap_or(""), k.canonical.as_ref(), &scope, &word_uri)?;
            if !merged.is_empty() {
                out.push((k.name.clone(), merged));
            }
        } else if !text.contains("r:id=") {
            out.push((k.name.clone(), text.to_string()));
        }
    }
    for (gi, g) in g_kids.iter().enumerate() {
        let owned = OWNED.contains(&g.name.as_str()) || g.name == "w:compat";
        if used.get(gi).copied().unwrap_or(true) || !owned {
            continue;
        }
        let r = rank(&g.name);
        let at = out.iter().position(|(n, _)| rank(n) > r).unwrap_or(out.len());
        out.insert(at, (g.name.clone(), g_text(g)?));
    }
    let mut s = String::with_capacity(orig.len() + 256);
    s.push_str(&root_tag);
    for (_, t) in &out {
        s.push_str(t);
    }
    s.push_str(orig.get(o_close..)?);
    Some(s.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    const GEN: &str = r#"<w:settings xmlns:w="w" xmlns:m="m" xmlns:r="r"><w:zoom w:percent="100"/><w:defaultTabStop w:val="720"/><w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat></w:settings>"#;

    #[test]
    fn odd_or_hostile_originals_fall_back_or_merge_without_panicking() {
        let odd = [
            "",
            "<w:settings",
            "<w:settings/>",
            "<x:other/>",
            r#"<w:settings xmlns:w="w"><w:a><w:b></w:a></w:settings>"#,
            r#"<w:settings xmlns:w="w"><![CDATA[x]]></w:settings>"#,
            r#"<w:settings xmlns:w="w"></w:x></w:settings>"#,
            "<w:settings xmlns:w=\"w\">\u{1F600}<w:rsids/></w:settings>",
            r#"<w:settings xmlns:w="w"><!-- c --><?pi x?><w:rsids/></w:settings>"#,
        ];
        for o in odd {
            let _ = merge(o.as_bytes(), GEN.as_bytes());
            let _ = has_unowned(o.as_bytes());
        }
        assert!(merge(&[0xff, 0xfe], GEN.as_bytes()).is_none());
        // Missing declarations for a prefix the generated part uses: fall back.
        assert!(merge(br#"<w:settings xmlns:x="x"><w:rsids/></w:settings>"#, GEN.as_bytes()).is_none());
    }

    #[test]
    fn a_gt_inside_an_attribute_value_does_not_hide_the_kept_settings() {
        for v in [r#"w:val="x>y""#, "w:val='x>y'"] {
            let orig = format!(
                r#"<w:settings xmlns:w="w" xmlns:m="m" xmlns:r="r"><w:docVar w:name="a" {v}/><w:docVar w:name="b" {v}></w:docVar></w:settings>"#
            );
            assert!(has_unowned(orig.as_bytes()), "{v}");
            let out = String::from_utf8(merge(orig.as_bytes(), GEN.as_bytes()).unwrap()).unwrap();
            assert!(out.contains(r#"w:name="a""#) && out.contains(r#"w:name="b""#), "{v}");
        }
    }

    #[test]
    fn a_compat_block_without_a_mode_gets_the_generated_one() {
        let orig = r#"<w:settings xmlns:w="w" xmlns:m="m" xmlns:r="r"><w:compat><w:useFELayout/></w:compat></w:settings>"#;
        let out = String::from_utf8(merge(orig.as_bytes(), GEN.as_bytes()).unwrap()).unwrap();
        assert!(out.contains("<w:useFELayout/>") && out.contains("compatibilityMode"), "{out}");
        assert!(has_unowned(orig.as_bytes()));
        assert!(!has_unowned(GEN.as_bytes()));
    }

    #[test]
    fn aliased_compat_keeps_unowned_switches_and_sibling_settings() {
        let orig = r#"<x:settings xmlns:x="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><x:compat><x:usePrinterMetrics/></x:compat><x:rsids><x:rsidRoot x:val="00112233"/></x:rsids></x:settings>"#;
        let out = String::from_utf8(merge(orig.as_bytes(), GEN.as_bytes()).unwrap()).unwrap();
        assert!(out.contains("usePrinterMetrics"), "{out}");
        assert!(out.contains("00112233"), "{out}");
        assert!(has_unowned(orig.as_bytes()));
    }

    #[test]
    fn default_namespace_compat_keeps_unowned_markup_and_siblings() {
        let uri = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
        let orig = format!(r#"<settings xmlns="{uri}"><compat><usePrinterMetrics/></compat><rsids><rsidRoot val="00112233"/></rsids></settings>"#);
        let out = String::from_utf8(merge(orig.as_bytes(), GEN.as_bytes()).unwrap()).unwrap();
        assert!(out.contains("usePrinterMetrics"), "{out}");
        assert!(out.contains("00112233"), "{out}");
    }

    #[test]
    fn aliased_empty_compat_is_expanded_before_adding_a_binding() {
        let orig = r#"<x:settings xmlns:x="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><x:compat/></x:settings>"#;
        let out = String::from_utf8(merge(orig.as_bytes(), GEN.as_bytes()).unwrap()).unwrap();
        // The block keeps the prefix it was written with; the merged root binds the `w` prefix
        // the generated markup uses.
        assert!(out.contains("<x:compat>") && out.contains("</x:compat>"), "{out}");
        assert!(out.contains("compatibilityMode"), "{out}");
        assert!(out.contains(r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#), "{out}");
    }

    #[test]
    fn alias_rewriting_does_not_change_quoted_values() {
        let orig = r#"<x:settings xmlns:x="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><x:compat><x:compatSetting x:name="vendorSetting" x:val="keep x:value"/></x:compat><x:rsids/></x:settings>"#;
        let out = String::from_utf8(merge(orig.as_bytes(), GEN.as_bytes()).unwrap()).unwrap();
        // The name keeps the prefix it was written with; the value is untouched.
        assert!(out.contains(r#"x:val="keep x:value""#), "{out}");
        assert!(!out.contains(r#"w:val="keep x:value""#), "{out}");
    }

    #[test]
    fn a_compat_block_whose_attribute_value_ends_in_a_slash_keeps_its_children() {
        let uri = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
        let orig = format!(r#"<w:settings xmlns:w="{uri}"><w:compat w:note="a/"><w:usePrinterMetrics/></w:compat></w:settings>"#);
        let out = String::from_utf8(merge(orig.as_bytes(), GEN.as_bytes()).unwrap()).unwrap();
        let parsed = crate::xml::parse(out.as_bytes()).unwrap_or_else(|_| panic!("not well formed: {out}"));
        let compat = parsed.els().find(|e| e.name == "w:compat").unwrap_or_else(|| panic!("no compat: {out}"));
        let names: Vec<&str> = compat.els().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["w:usePrinterMetrics", "w:compatSetting"], "{out}");
    }

    #[test]
    fn a_compat_block_with_cdata_is_kept() {
        let uri = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
        let orig = format!(r#"<x:settings xmlns:x="{uri}"><x:compat><![CDATA[<x:note/>]]><x:usePrinterMetrics/></x:compat><x:rsids/></x:settings>"#);
        let out = String::from_utf8(merge(orig.as_bytes(), GEN.as_bytes()).unwrap()).unwrap();
        assert!(out.contains("usePrinterMetrics") && out.contains("rsids"), "{out}");
    }

    #[test]
    fn a_compat_block_closing_tag_with_whitespace_is_respected() {
        let uri = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
        let orig = format!(r#"<w:settings xmlns:w="{uri}"><w:compat><w:usePrinterMetrics/></w:compat ></w:settings>"#);
        let out = String::from_utf8(merge(orig.as_bytes(), GEN.as_bytes()).unwrap()).unwrap();
        let parsed = crate::xml::parse(out.as_bytes()).unwrap_or_else(|_| panic!("not well formed: {out}"));
        let compat = parsed.els().find(|e| e.name == "w:compat").unwrap_or_else(|| panic!("no compat: {out}"));
        let names: Vec<&str> = compat.els().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["w:usePrinterMetrics", "w:compatSetting"], "{out}");
    }

    #[test]
    fn stale_word_compatibility_modes_are_removed() {
        let uri = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
        let orig = format!(
            r#"<w:settings xmlns:w="{uri}"><w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="12"/><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="14"/></w:compat></w:settings>"#
        );
        let out = String::from_utf8(merge(orig.as_bytes(), GEN.as_bytes()).unwrap()).unwrap();
        assert_eq!(out.matches("compatibilityMode").count(), 1, "{out}");
        assert!(out.contains(r#"w:val="15""#), "{out}");
    }

    #[test]
    fn generated_compat_markup_avoids_a_shadowed_word_prefix() {
        let uri = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
        let orig = r#"<w:compat xmlns:w="urn:vendor"><w:usePrinterMetrics/></w:compat>"#;
        let generated =
            r#"<w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>"#;
        let out = merge_compat(orig, generated, None, &[("w".to_string(), uri.to_string())], uri).unwrap();
        assert!(out.contains(r#"xmlns:w="urn:vendor""#), "the block keeps the binding it was written with: {out}");
        let parsed = crate::xml::parse(out.as_bytes()).unwrap_or_else(|_| panic!("not well formed: {out}"));
        assert!(parsed.els().any(|e| e.name == "w:compatSetting"), "the generated mode is in the Word namespace: {out}");
    }

    #[test]
    fn a_vendor_mode_with_an_unqualified_uri_is_retained() {
        let uri = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
        let orig = format!(
            r#"<w:settings xmlns:w="{uri}"><w:compat><w:compatSetting w:name="compatibilityMode" uri="urn:vendor" w:val="1"/></w:compat></w:settings>"#
        );
        assert!(has_unowned(orig.as_bytes()), "the reader does not own this mode");
        let out = String::from_utf8(merge(orig.as_bytes(), GEN.as_bytes()).unwrap()).unwrap();
        assert!(out.contains("urn:vendor"), "{out}");
    }

    #[test]
    fn a_default_namespace_compat_keeps_its_prefixed_children() {
        let uri = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
        // The block is in the default namespace and its children use the `w` prefix.
        let orig = format!(r#"<settings xmlns="{uri}" xmlns:w="{uri}"><compat><w:usePrinterMetrics/></compat><w:rsids/></settings>"#);
        let out = String::from_utf8(merge(orig.as_bytes(), GEN.as_bytes()).unwrap()).unwrap();
        assert!(out.contains("<w:usePrinterMetrics/>"), "{out}");
        assert!(!out.contains("w:w:"), "{out}");
    }

    #[test]
    fn a_compat_block_keeps_a_quoted_value_that_looks_like_a_tag() {
        let uri = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
        let orig = format!(r#"<x:settings xmlns:x="{uri}"><x:compat x:note="keep /> here"><x:usePrinterMetrics/></x:compat></x:settings>"#);
        let out = String::from_utf8(merge(orig.as_bytes(), GEN.as_bytes()).unwrap()).unwrap();
        assert!(out.contains(r#"x:note="keep /> here""#), "{out}");
        assert!(out.contains("<x:usePrinterMetrics/>"), "{out}");
    }

    #[test]
    fn vendor_compatibility_mode_is_not_owned() {
        let orig = r#"<w:settings xmlns:w="w"><w:compat><w:doNotExpandShiftReturn/><w:compatSetting w:name="compatibilityMode" w:uri="urn:vendor" w:val="15"/></w:compat></w:settings>"#;
        assert!(has_unowned(orig.as_bytes()));
        let out = String::from_utf8(merge(orig.as_bytes(), GEN.as_bytes()).unwrap()).unwrap();
        assert!(out.contains("urn:vendor"), "{out}");
    }

    #[test]
    fn relationship_prefix_conflicts_reuse_the_relationship_alias() {
        let orig = r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="urn:vendor" xmlns:rel="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:rsids><w:rsidRoot w:val="00112233"/></w:rsids></w:settings>"#;
        let generated = r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:attachedTemplate r:id="rId1"/></w:settings>"#;
        let out = String::from_utf8(merge(orig.as_bytes(), generated.as_bytes()).unwrap()).unwrap();
        assert!(out.contains("xmlns:r=\"urn:vendor\""), "{out}");
        assert!(out.contains("rel:id=\"rId1\""), "{out}");
        assert!(out.contains("00112233"), "{out}");
    }

    #[test]
    fn default_namespace_is_not_used_for_relationship_attributes() {
        let orig = r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:r="urn:vendor"><w:rsids/></w:settings>"#;
        let generated = r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:attachedTemplate r:id="rId1"/></w:settings>"#;
        let out = String::from_utf8(merge(orig.as_bytes(), generated.as_bytes()).unwrap()).unwrap();
        assert!(out.contains(" r1:id=\"rId1\""), "{out}");
        assert!(!out.contains(" r:id=\"rId1\""), "{out}");
    }

    #[test]
    fn relationship_prefix_rewriting_does_not_touch_mail_merge_values() {
        let orig = r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="urn:vendor" xmlns:rel="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:rsids/></w:settings>"#;
        let generated = r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:mailMerge xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:query w:val="SELECT 'r:Name' AS Name"/><w:dataSource r:id="rId1"/></w:mailMerge></w:settings>"#;
        let out = String::from_utf8(merge(orig.as_bytes(), generated.as_bytes()).unwrap()).unwrap();
        assert!(out.contains("rel:id=\"rId1\""), "{out}");
        assert!(out.contains("SELECT 'r:Name' AS Name"), "{out}");
    }

    #[test]
    fn a_self_closing_compat_block_gets_the_generated_mode() {
        let orig = r#"<w:settings xmlns:w="w" xmlns:m="m" xmlns:r="r"><w:compat/><w:rsids><w:rsidRoot w:val="00112233"/></w:rsids></w:settings>"#;
        let out = String::from_utf8(merge(orig.as_bytes(), GEN.as_bytes()).unwrap()).unwrap();
        assert!(out.contains("<w:compat><w:compatSetting") && out.contains("</w:compat>"), "{out}");
        assert!(out.contains("<w:rsidRoot w:val=\"00112233\"/>"), "{out}");
    }

    #[test]
    fn zoom_comes_from_the_generated_part_while_foreign_settings_stay() {
        let original_zoom = r#"<w:zoom w:percent="120"/>"#;
        let updated_zoom = r#"<w:zoom w:val="bestFit" w:percent="145"/>"#;
        let original = format!(
            r#"<w:settings xmlns:w="w" xmlns:mc="mc" mc:Ignorable="w15" xmlns:w15="w15">{original_zoom}<w:proofState w:spelling="clean"/><w:docVars><w:docVar w:name="ClauseSet" w:val="B"/></w:docVars></w:settings>"#
        );
        let generated = format!(r#"<w:settings xmlns:w="w">{updated_zoom}</w:settings>"#);
        for source in [original.clone(), original.replace(original_zoom, "")] {
            assert!(has_unowned(source.as_bytes()));
            let out = String::from_utf8(merge(source.as_bytes(), generated.as_bytes()).unwrap()).unwrap();
            assert_eq!(out, original.replace(original_zoom, updated_zoom));
            assert_eq!(out.matches("<w:zoom ").count(), 1);
        }
    }

    #[test]
    fn gutter_at_top_comes_from_the_generated_part() {
        let orig =
            r#"<w:settings xmlns:w="w" xmlns:m="m" xmlns:r="r"><w:mirrorMargins/><w:gutterAtTop/><w:proofState w:spelling="clean"/></w:settings>"#;
        assert!(has_unowned(orig.as_bytes()));
        // Turned off in the model: the original element goes, the foreign one stays.
        let out = String::from_utf8(merge(orig.as_bytes(), GEN.as_bytes()).unwrap()).unwrap();
        assert!(!out.contains("gutterAtTop") && out.contains("<w:proofState"), "{out}");
        // On in the model: written once, in place.
        let gen_on = GEN.replace("<w:defaultTabStop", "<w:mirrorMargins/><w:gutterAtTop/><w:defaultTabStop");
        let out = String::from_utf8(merge(orig.as_bytes(), gen_on.as_bytes()).unwrap()).unwrap();
        assert_eq!(out.matches("<w:gutterAtTop/>").count(), 1, "{out}");
        let at = |tag: &str| out.find(tag).unwrap_or_else(|| panic!("{tag} missing: {out}"));
        assert!(at("<w:mirrorMargins/>") < at("<w:gutterAtTop/>") && at("<w:gutterAtTop/>") < at("<w:proofState"), "{out}");
        // A file whose only extra setting is this one has nothing foreign to keep.
        assert!(!has_unowned(br#"<w:settings xmlns:w="w"><w:zoom w:percent="100"/><w:gutterAtTop/></w:settings>"#));
    }

    #[test]
    fn compatibility_mode_removal_handles_paired_tags_quotes_and_whitespace() {
        let gen_no_mode = r#"<w:settings xmlns:w="w" xmlns:m="m" xmlns:r="r"><w:zoom w:percent="100"/></w:settings>"#;

        // Paired tag with closing </w:compatSetting>
        let orig_paired = r#"<w:settings xmlns:w="w" xmlns:m="m" xmlns:r="r"><w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"></w:compatSetting><w:compatSetting w:name="overrideTableStyleFontSizeAndJustification" w:uri="http://schemas.microsoft.com/office/word" w:val="1"/></w:compat></w:settings>"#;
        assert!(has_unowned(orig_paired.as_bytes()));
        let out_paired = String::from_utf8(merge(orig_paired.as_bytes(), gen_no_mode.as_bytes()).unwrap()).unwrap();
        assert!(!out_paired.contains("compatibilityMode"), "{out_paired}");
        assert!(!out_paired.contains("</w:compatSetting>"), "{out_paired}");
        assert!(out_paired.contains("overrideTableStyleFontSizeAndJustification"), "{out_paired}");

        // Single quotes
        let orig_single_quotes = r#"<w:settings xmlns:w="w" xmlns:m="m" xmlns:r="r"><w:compat><w:compatSetting w:name='compatibilityMode' w:uri='http://schemas.microsoft.com/office/word' w:val='15'/><w:compatSetting w:name="overrideTableStyleFontSizeAndJustification" w:val="1"/></w:compat></w:settings>"#;
        let out_sq = String::from_utf8(merge(orig_single_quotes.as_bytes(), gen_no_mode.as_bytes()).unwrap()).unwrap();
        assert!(!out_sq.contains("compatibilityMode"), "{out_sq}");
        assert!(out_sq.contains("overrideTableStyleFontSizeAndJustification"), "{out_sq}");

        // Whitespace around equals
        let orig_spaces = r#"<w:settings xmlns:w="w" xmlns:m="m" xmlns:r="r"><w:compat><w:compatSetting w:name = "compatibilityMode" w:uri = "http://schemas.microsoft.com/office/word" w:val = "15"/><w:compatSetting w:name="overrideTableStyleFontSizeAndJustification" w:val="1"/></w:compat></w:settings>"#;
        let out_sp = String::from_utf8(merge(orig_spaces.as_bytes(), gen_no_mode.as_bytes()).unwrap()).unwrap();
        assert!(!out_sp.contains("compatibilityMode"), "{out_sp}");
        assert!(out_sp.contains("overrideTableStyleFontSizeAndJustification"), "{out_sp}");

        // Foreign vendor compatSetting element is preserved
        let orig_foreign = r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:m="m" xmlns:r="r" xmlns:x="urn:vendor"><w:compat><x:compatSetting x:name="compatibilityMode" x:uri="urn:vendor" x:val="1"/><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat></w:settings>"#;
        let gen_foreign =
            r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:zoom w:percent="100"/></w:settings>"#;
        let out_foreign = String::from_utf8(merge(orig_foreign.as_bytes(), gen_foreign.as_bytes()).unwrap()).unwrap();
        assert!(out_foreign.contains("x:compatSetting"), "{out_foreign}");
        assert!(!out_foreign.contains(r#"w:name="compatibilityMode""#), "{out_foreign}");
    }

    #[test]
    fn repeated_compat_switches_are_all_removed_when_disabled_and_deduplicated_when_enabled() {
        let orig_two = r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:compat><w:doNotExpandShiftReturn/><w:useFELayout/><w:doNotExpandShiftReturn/></w:compat></w:settings>"#;
        // Disabled in generated: both must be removed
        let gen_disabled =
            r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:zoom w:percent="100"/></w:settings>"#;
        let out_disabled = String::from_utf8(merge(orig_two.as_bytes(), gen_disabled.as_bytes()).unwrap()).unwrap();
        assert!(!out_disabled.contains("doNotExpandShiftReturn"), "{out_disabled}");
        assert!(out_disabled.contains("<w:useFELayout/>"), "{out_disabled}");

        // Enabled in generated: exactly one occurrence emitted
        let gen_enabled = r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:compat><w:doNotExpandShiftReturn/></w:compat></w:settings>"#;
        let out_enabled = String::from_utf8(merge(orig_two.as_bytes(), gen_enabled.as_bytes()).unwrap()).unwrap();
        assert_eq!(out_enabled.matches("doNotExpandShiftReturn").count(), 1, "{out_enabled}");
        assert!(out_enabled.contains("<w:useFELayout/>"), "{out_enabled}");
    }

    #[test]
    fn new_compat_switches_are_inserted_in_schema_order() {
        // spacingInWholePoints is ranked after doNotExpandShiftReturn in CT_Compat
        let orig = r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:compat><w:spacingInWholePoints/></w:compat></w:settings>"#;
        let gen_xml = r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:compat><w:doNotExpandShiftReturn/></w:compat></w:settings>"#;
        let merged = String::from_utf8(merge(orig.as_bytes(), gen_xml.as_bytes()).unwrap()).unwrap();
        let idx_shift = merged.find("<w:doNotExpandShiftReturn/>").unwrap();
        let idx_spacing = merged.find("<w:spacingInWholePoints/>").unwrap();
        assert!(idx_shift < idx_spacing, "doNotExpandShiftReturn must precede spacingInWholePoints: {merged}");
    }

    #[test]
    fn foreign_child_is_ignored_when_finding_switch_insertion_point() {
        // x:spacingInWholePoints precedes w:ulTrailSpace
        let orig = r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:x="urn:vendor"><w:compat><x:spacingInWholePoints/><w:ulTrailSpace/><w:spacingInWholePoints/></w:compat></w:settings>"#;
        let gen_xml = r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:compat><w:doNotExpandShiftReturn/></w:compat></w:settings>"#;
        let merged = String::from_utf8(merge(orig.as_bytes(), gen_xml.as_bytes()).unwrap()).unwrap();
        let idx_custom = merged.find("<x:spacingInWholePoints/>").unwrap();
        let idx_trail = merged.find("<w:ulTrailSpace/>").unwrap();
        let idx_shift = merged.find("<w:doNotExpandShiftReturn/>").unwrap();
        let idx_spacing = merged.find("<w:spacingInWholePoints/>").unwrap();
        assert!(idx_custom < idx_trail, "custom before trail: {merged}");
        assert!(idx_trail < idx_shift, "trail before shift: {merged}");
        assert!(idx_shift < idx_spacing, "shift before spacing: {merged}");
    }

    #[test]
    fn a_bare_self_closing_compat_block_goes_like_an_empty_paired_one() {
        let gen_xml = r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:zoom w:percent="100"/></w:settings>"#;
        let merged_with = |compat: &str| {
            let orig = format!(
                r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{compat}<w:rsids><w:rsidRoot w:val="00112233"/></w:rsids></w:settings>"#
            );
            String::from_utf8(merge(orig.as_bytes(), gen_xml.as_bytes()).unwrap()).unwrap()
        };
        let self_closing = merged_with("<w:compat/>");
        assert!(!self_closing.contains("compat"), "{self_closing}");
        assert!(self_closing.contains(r#"<w:rsidRoot w:val="00112233"/>"#), "{self_closing}");
        assert_eq!(self_closing, merged_with("<w:compat></w:compat>"));
    }
}
