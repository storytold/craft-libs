//! An empty paragraph's size is the character formatting in effect at its mark (`\par`, `\cell`),
//! as Word reads it (#4386, measured in Word 16: an empty `\fs20` cell is a 10 pt line, an empty
//! `\fs40` paragraph a 20 pt one; a size set only inside a group that closes before the mark
//! doesn't count, and a mark's size doesn't change a line with text). Invented text.

use super::*;
use craft_wordmodel::Block;

/// Each cell of a row holds the same RTF, `cell`.
fn row(cell: &str) -> String {
    format!("\\trowd\\cellx3600\\cellx7200\n{cell}\n{cell}\n\\row\n")
}

/// The mark size of each table row's first cell, then of each paragraph after the table, with
/// the paragraph's text.
fn marks(rtf: &str) -> Vec<(String, Option<f32>)> {
    let d = import(rtf.as_bytes()).unwrap();
    let mut out = Vec::new();
    for b in &d.body {
        match &**b {
            Block::Table(t) => {
                for r in &t.rows {
                    if let Some(Block::Para(p)) = r.cells.first().and_then(|c| c.blocks.first()).map(|b| &**b) {
                        out.push((p.text.clone(), p.mark.size));
                    }
                }
            }
            Block::Para(p) => out.push((p.text.clone(), p.mark.size)),
        }
    }
    out
}

const HEAD: &str = r"{\rtf1\ansi\deff0{\fonttbl{\f0 Courier New;}}";

#[test]
fn an_empty_cell_takes_the_size_in_effect_at_its_mark() {
    let rtf = format!(
        "{HEAD}\n{}{}{}{}}}",
        row(r"\pard\plain\intbl\fs20\cell"),
        row(r"\pard\plain\intbl\fs40\cell"),
        row(r"\pard\plain\intbl{\fs20 {}}\cell"),
        row(r"\pard\plain\intbl\cell"),
    );
    // The rows (the reader closes the document with a paragraph after the table).
    let m: Vec<Option<f32>> = marks(&rtf).into_iter().take(4).map(|(_, s)| s).collect();
    assert_eq!(m, [Some(10.0), Some(20.0), None, None], "in effect at \\cell; a closed group's size and nothing set leave the default");
}

#[test]
fn the_sas_empty_cell_is_the_documents_top_level_size() {
    // SAS sets the size once, outside every group, and `\pard` keeps it.
    let rtf = format!("{HEAD}\n\\fs20\n{}{}}}", row(r"\pard\intbl{\fs20 {}}\cell"), row(r"\pard\intbl{\fs20 Made-up}\cell"));
    let rows: Vec<_> = marks(&rtf).into_iter().take(2).collect();
    assert_eq!(rows, [(String::new(), Some(10.0)), ("Made-up".to_string(), None)], "the text cell's mark is unchanged");
}

#[test]
fn an_empty_paragraph_takes_the_size_in_effect_at_its_mark() {
    let rtf = format!(
        r"{HEAD}
\pard\plain\fs20 Line A\par
\pard\plain\fs20\par
\pard\plain\fs40\par
\pard\plain\par
\pard\plain\fs20 Line B\par}}"
    );
    let m = marks(&rtf);
    let sizes: Vec<Option<f32>> = m.iter().map(|(_, s)| *s).collect();
    assert_eq!(sizes, [None, Some(10.0), Some(20.0), None, None], "{m:?}");
}

/// A code-styled paragraph's text takes its size from the style, but an empty one is as tall as
/// a size set on it directly: its mark keeps a size other than the style's (10 pt), and its
/// bold. A size equal to the style's stays implicit.
#[test]
fn an_empty_code_paragraph_keeps_a_size_of_its_own() {
    let rtf = format!(
        r"{HEAD}{{\stylesheet{{\s1 Code;}}}}
\pard\plain\s1\fs40\b\par
\pard\plain\s1\fs20\par
\pard\plain\s1\fs40 Made-up code\par}}"
    );
    let d = import(rtf.as_bytes()).unwrap();
    let paras: Vec<_> = d.body.iter().filter_map(|b| if let Block::Para(p) = &**b { Some(p) } else { None }).collect();
    assert_eq!((paras[0].mark.size, paras[0].mark.bold), (Some(20.0), Some(true)), "{:?}", paras[0].mark);
    assert_eq!(paras[1].mark.size, None, "the style's own size stays implicit");
    assert_eq!(paras[2].mark.size, None, "a paragraph with text is unchanged");
}

/// The size a code paragraph's mark keeps is measured against the Code style the document gets
/// (10 pt), not the file's own: an empty paragraph at the file's Code style size (14 pt here)
/// keeps it, since the document's Code style would make it 10 pt.
#[test]
fn an_empty_code_paragraph_keeps_the_files_code_size() {
    let rtf = format!(
        r"{HEAD}{{\stylesheet{{\s1\fs28 Code;}}}}
\pard\plain\s1\fs28\par
\pard\plain\s1\fs20\par}}"
    );
    let d = import(rtf.as_bytes()).unwrap();
    let paras: Vec<_> = d.body.iter().filter_map(|b| if let Block::Para(p) = &**b { Some(p) } else { None }).collect();
    assert_eq!(paras[0].mark.size, Some(14.0), "{:?}", paras[0].mark);
    assert_eq!(paras[1].mark.size, None, "the document's Code size stays implicit");
}
