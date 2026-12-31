//! A file with many styles (#13355): the pass that gives every script one size finds each style
//! by its id and follows its chain once, and leaves the document as the style sheet's own
//! resolution would.

use crate::text::import;
use crate::text::import::{ComplexSizes, SIZE_WORK, SizeSource, StyleSizes, one_size_with};
use crate::text::tests::{NS_T, package};
use craft_wordmodel::props::CharProps;
use craft_wordmodel::styles::{Style, StyleKind, StyleSheet};
use craft_wordmodel::{Block, Document};
use std::sync::Arc;

/// A run's complex size as the style sheet resolves it: a search of the sheet for each style of
/// each chain, which is what the pass did for every run before #13355.
struct BySheet(Arc<StyleSheet>);

impl ComplexSizes for BySheet {
    fn of(styles: &Arc<StyleSheet>) -> Self {
        BySheet(Arc::clone(styles))
    }
    fn size_cs(&mut self, (para, chr, size, size_cs): &SizeSource) -> f32 {
        let run =
            CharProps { style: chr.map(str::to_string), size: size.map(f32::from_bits), size_cs: size_cs.map(f32::from_bits), ..Default::default() };
        self.0.resolve_char(*para, &run).size_cs
    }
}

/// The text properties stating size and complex size as sort `n` does: both alike, neither, the
/// size alone, each its own, the complex size alone.
fn sizes(n: usize) -> String {
    let pt = 8 + n % 9;
    match n % 5 {
        0 => format!(r#"fo:font-size="{pt}pt" style:font-size-complex="{pt}pt""#),
        1 => String::new(),
        2 => format!(r#"fo:font-size="{pt}pt""#),
        3 => format!(r#"fo:font-size="{pt}pt" style:font-size-complex="{}pt""#, pt + 2),
        _ => format!(r#"style:font-size-complex="{pt}pt""#),
    }
}

/// A text in Latin, Hebrew, Arabic and Thai whose `runs` spans are in `styles` character styles
/// in chains `chain` long (each span through an automatic style when `automatic`), its paragraphs
/// in a tenth as many paragraph styles or in none, the last of them in a table. `sort` picks how style `i`
/// states its sizes ([`sizes`]).
fn text(styles: usize, chain: usize, runs: usize, automatic: bool, sort: impl Fn(usize) -> usize) -> Vec<u8> {
    let parent = |p: &str, i: usize| if !i.is_multiple_of(chain) { format!(r#" style:parent-style-name="{p}{}""#, i - 1) } else { String::new() };
    let paras = (styles / 10).max(1);
    let mut s = format!(
        r#"<office:document-styles {NS_T}><office:styles><style:default-style style:family="paragraph"><style:text-properties fo:font-size="12pt" style:font-size-complex="12pt"/></style:default-style>"#
    );
    for i in 0..paras {
        s += &format!(
            r#"<style:style style:name="P{i}" style:family="paragraph"{}><style:text-properties {}/></style:style>"#,
            parent("P", i),
            sizes(sort(i + 3))
        );
    }
    for i in 0..styles {
        s += &format!(
            r#"<style:style style:name="S{i}" style:family="text"{}><style:text-properties {}/></style:style>"#,
            parent("S", i),
            sizes(sort(i))
        );
    }
    s += "</office:styles></office:document-styles>";
    let mut c = format!("<office:document-content {NS_T}><office:automatic-styles>");
    for i in 0..styles {
        let own = [r#"fo:font-size="14pt" style:font-size-complex="14pt""#, r#"fo:font-size="15pt""#, ""][i % 3];
        c += &format!(
            r#"<style:style style:name="T{i}" style:family="text" style:parent-style-name="S{i}"><style:text-properties {own}/></style:style>"#
        );
    }
    c += "</office:automatic-styles><office:body><office:text>";
    let words = ["word ", "שלום ", "مرحبا ", "สวัสดี ", "plain "];
    let para = |from: usize, to: usize| {
        // Every third paragraph in no style of its own.
        let mut p = if from / 7 % 3 == 2 { "<text:p>".to_string() } else { format!(r#"<text:p text:style-name="P{}">"#, (from / 7) % paras) };
        for r in from..to {
            let (w, style) = (words[r % words.len()], styles - 1 - r % styles);
            p += &match r % 4 {
                0 if !automatic => w.to_string(),
                1 if !automatic => format!(r#"<text:span text:style-name="S{style}">{w}</text:span>"#),
                _ => format!(r#"<text:span text:style-name="T{style}">{w}</text:span>"#),
            };
        }
        p + "</text:p>"
    };
    let last = runs.saturating_sub(7);
    for from in (0..last).step_by(7) {
        c += &para(from, (from + 7).min(last));
    }
    c += &format!(
        "<table:table><table:table-column/><table:table-row><table:table-cell>{}</table:table-cell></table:table-row></table:table>",
        para(last, runs)
    );
    c += "</office:text></office:body></office:document-content>";
    package(&c, Some(&s))
}

/// Each run's and each style's own text properties in `d`, the runs in tables too.
fn each_props(d: &mut Document, f: &mut dyn FnMut(&mut CharProps)) {
    fn walk(blocks: &mut [Arc<Block>], f: &mut dyn FnMut(&mut CharProps)) {
        for b in blocks {
            match Arc::make_mut(b) {
                Block::Para(p) => p.runs.iter_mut().for_each(|r| f(&mut r.props)),
                Block::Table(t) => t.rows.iter_mut().flat_map(|r| r.cells.iter_mut()).for_each(|c| walk(&mut c.blocks, f)),
            }
        }
    }
    walk(&mut d.body, f);
    Arc::make_mut(&mut d.styles).styles.iter_mut().for_each(|s| f(&mut s.chr));
}

/// `d` with the complex size the reader took from its runs and styles stated again, as the pass
/// meets them.
fn restated(mut d: Document) -> Document {
    each_props(&mut d, &mut |c| c.size_cs = c.size_cs.or(c.size));
    d
}

/// How many styles of `d`, and how many of its runs, state a complex size.
fn complex_sizes(d: &Document) -> (usize, usize) {
    let mut d = d.clone();
    let (styles, mut all) = (d.styles.styles.iter().filter(|s| s.chr.size_cs.is_some()).count(), 0);
    each_props(&mut d, &mut |c| all += usize::from(c.size_cs.is_some()));
    (styles, all - styles)
}

#[test]
fn every_script_gets_one_size_as_the_style_sheet_resolves_it() {
    // Styles whose sizes can go together, and styles with a complex size of their own that keeps
    // them as the file says.
    for (settles, sort) in [(true, (|i| i % 3) as fn(usize) -> usize), (false, |i| i)] {
        let before = restated(import(&text(40, 6, 180, false, sort)).unwrap());
        let (mut by_sheet, mut indexed) = (before.clone(), before.clone());
        one_size_with::<BySheet>(&mut by_sheet);
        one_size_with::<StyleSizes>(&mut indexed);
        assert!(indexed == by_sheet, "the document differs from the style sheet's own resolution (settles: {settles})");
        // The pass had something to do, and did it to the styles only where they settle.
        let (was, now) = (complex_sizes(&before), complex_sizes(&indexed));
        assert!(now.1 < was.1, "runs with a complex size: {was:?} then {now:?}");
        assert_eq!(now.0 == 0, settles, "styles with a complex size: {was:?} then {now:?}");
        assert!(was.0 > 0);
        // And no run is shown in another size for it.
        assert!(shown_sizes(&indexed) == shown_sizes(&before), "a run's size changed (settles: {settles})");
    }
}

/// The size and complex size each run of `d` is shown in, the runs in tables too.
fn shown_sizes(d: &Document) -> Vec<(u32, u32)> {
    fn walk(blocks: &[Arc<Block>], styles: &StyleSheet, out: &mut Vec<(u32, u32)>) {
        for b in blocks {
            match &**b {
                Block::Para(p) => out.extend(p.runs.iter().map(|r| {
                    let c = styles.resolve_char(p.props.style.as_deref(), &r.props);
                    (c.size.to_bits(), c.size_cs.to_bits())
                })),
                Block::Table(t) => t.rows.iter().flat_map(|r| r.cells.iter()).for_each(|c| walk(&c.blocks, styles, out)),
            }
        }
    }
    let mut out = Vec::new();
    walk(&d.body, &d.styles, &mut out);
    out
}

#[test]
fn a_complex_size_is_the_style_sheets_for_any_chain() {
    let style = |id: &str, kind: StyleKind, based_on: Option<&str>, size: Option<f32>, size_cs: Option<f32>| Style {
        id: id.into(),
        name: id.into(),
        kind,
        based_on: based_on.map(str::to_string),
        chr: CharProps { size, size_cs, ..Default::default() },
        ..Default::default()
    };
    let mut sheet = StyleSheet::builtin();
    sheet.default_chr.size_cs = Some(9.5);
    let (para, chr) = (StyleKind::Paragraph, StyleKind::Character);
    // A chain longer than the 32 styles the sheet follows, of both kinds. Only its first styles
    // state sizes, so a style far down the chain shows whether the walk stopped where the sheet's does.
    for i in 0..40 {
        let based_on = (i > 0).then(|| format!("Long{}", i - 1));
        let kind = if i % 7 == 3 { chr } else { para };
        let (size, size_cs) = ((i < 9 && i % 2 == 0).then_some(20.0 + i as f32), (i < 9 && i % 2 == 1).then_some(40.0 + i as f32));
        sheet.styles.push(style(&format!("Long{i}"), kind, based_on.as_deref(), size, size_cs));
    }
    sheet.styles.extend([
        // Loops, a style based on itself, on a style that isn't there, on a table style.
        style("LoopA", para, Some("LoopC"), Some(13.0), None),
        style("LoopB", chr, Some("LoopA"), None, Some(17.0)),
        style("LoopC", para, Some("LoopB"), None, None),
        style("Self", chr, Some("Self"), Some(21.0), Some(21.0)),
        style("Orphan", para, Some("Nowhere"), None, Some(8.0)),
        style("Grid", StyleKind::Table, Some("Long5"), Some(30.0), Some(31.0)),
        style("OnGrid", chr, Some("Grid"), None, None),
        // Sizes outside what a run can have.
        style("Tiny", chr, None, Some(0.25), None),
        style("Huge", para, Some("Heading1"), Some(5000.0), Some(4000.0)),
        style("NotANumber", chr, None, Some(f32::NAN), None),
        // An id twice: the first is the style.
        style("Twice", chr, Some("Tiny"), Some(18.0), None),
        style("Twice", para, Some("Huge"), None, Some(19.0)),
    ]);
    let sheet = Arc::new(sheet);
    let mut ids: Vec<Option<&str>> = sheet.styles.iter().map(|s| Some(s.id.as_str())).collect();
    ids.extend([None, Some("Missing"), Some("")]);
    let (mut by_sheet, mut indexed) = (BySheet::of(&sheet), StyleSizes::of(&sheet));
    let direct = [None, Some(16.0f32.to_bits()), Some(0.0f32.to_bits()), Some(9000.0f32.to_bits())];
    for para in &ids {
        for chr in &ids {
            for (size, size_cs) in direct.iter().flat_map(|a| direct.iter().map(move |b| (*a, *b))) {
                let source = (*para, *chr, size, size_cs);
                let (want, got) = (by_sheet.size_cs(&source), indexed.size_cs(&source));
                assert!(want.to_bits() == got.to_bits(), "{source:?}: {got}, the style sheet gives {want}");
            }
        }
    }
}

#[test]
fn the_work_of_the_size_pass_is_linear_in_the_styles_and_runs() {
    // Every span in a character style at the far end of a chain of 16, with a size for both scripts.
    let (styles, runs) = (64, 6400);
    let bytes = text(styles, 16, runs, true, |_| 0);
    SIZE_WORK.with(|w| w.set(0));
    let d = import(&bytes).unwrap();
    let work = SIZE_WORK.with(std::cell::Cell::get);
    let (in_doc, read) = (d.styles.styles.len(), d.body.iter().filter_map(|b| b.as_para()).map(|p| p.runs.len()).sum::<usize>());
    assert!(in_doc > styles && read > runs / 2, "{in_doc} styles, {read} runs");
    // A lookup or two for each run and each chain followed once for each style; following the
    // chain for every run with a size steps through 16 styles each time, past this bound.
    assert!(work > 0 && work <= 2 * read + 64 * in_doc, "{work} styles looked up or stepped through for {in_doc} styles and {read} runs");
}
