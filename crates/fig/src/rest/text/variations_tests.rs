//! Variable font axis values of a `.fig` text (`fontVariations`), on the whole text and on a run,
//! as `{tag: value}`. The tags are the numbers a Figma file stores: `wght` and `slnt` packed
//! big-endian (2003265652 and 1936486004).
#![allow(clippy::unwrap_used)]

use serde_json::json;

use super::super::tests::{arr, o, s};
use super::super::{Kv, Obj, View};
use super::{char_styles, text_style};

const WGHT: u64 = 2_003_265_652;
const SLNT: u64 = 1_936_486_004;

fn axis(tag: u64, name: &str, value: f64) -> Kv<'static> {
    o(vec![("axisTag", Kv::Uint(tag)), ("axisName", s(name)), ("value", Kv::Float(value as f32))])
}

fn inter(axes: Option<Vec<Kv<'static>>>) -> Kv<'static> {
    let mut fields = vec![("fontName", o(vec![("family", s("Inter")), ("style", s("Regular")), ("postscript", s("Inter-Regular"))]))];
    if let Some(axes) = axes {
        fields.push(("fontVariations", arr(axes)));
    }
    o(fields)
}

#[test]
fn a_texts_axis_values_come_through_by_tag() {
    let n = inter(Some(vec![axis(SLNT, "Slant", 0.0), axis(WGHT, "Weight", 330.0)]));
    let st = text_style(&View::of(&n), None);
    assert_eq!(st.get("fontVariations"), Some(&json!({"slnt": 0.0, "wght": 330.0})));
    assert_eq!(st.get("fontStyle"), Some(&json!("Regular")));
}

#[test]
fn an_empty_list_says_no_axis_values_and_no_list_says_nothing() {
    let empty = inter(Some(vec![]));
    assert_eq!(text_style(&View::of(&empty), None).get("fontVariations"), Some(&json!({})));
    let none = inter(None);
    assert_eq!(text_style(&View::of(&none), None).get("fontVariations"), None);
}

fn bold() -> Kv<'static> {
    o(vec![("fontName", o(vec![("family", s("Inter")), ("style", s("Bold")), ("postscript", s("Inter-Bold"))]))])
}

#[test]
fn a_linked_styles_font_drops_the_texts_axis_values() {
    let text = inter(Some(vec![axis(WGHT, "Weight", 330.0)]));
    let style = bold();
    let st = text_style(&View::of(&text).styled(Some(&style), "styleIdForText", "inheritTextStyleID"), None);
    assert_eq!(st.get("fontStyle"), Some(&json!("Bold")));
    assert_eq!(st.get("fontVariations"), Some(&json!({})));
}

#[test]
fn an_override_rows_font_drops_the_axis_values_below_it() {
    let text = inter(Some(vec![axis(WGHT, "Weight", 330.0)]));
    let row = bold();
    let st = text_style(&View::of(&text).with([(&row, 1.0)]), None);
    assert_eq!(st.get("fontStyle"), Some(&json!("Bold")));
    assert_eq!(st.get("fontVariations"), Some(&json!({})));
    // Axis values set above the font are for it.
    let above = o(vec![("fontVariations", arr(vec![axis(WGHT, "Weight", 650.0)]))]);
    let st = text_style(&View::of(&text).with([(&row, 1.0), (&above, 1.0)]), None);
    assert_eq!(st.get("fontVariations"), Some(&json!({"wght": 650.0})));
}

#[test]
fn unreadable_tags_and_values_are_left_out() {
    let n = inter(Some(vec![
        axis(1, "Control bytes", 5.0),
        o(vec![("axisName", s("No tag")), ("value", Kv::Float(1.0))]),
        o(vec![("axisTag", Kv::Uint(WGHT)), ("axisName", s("Weight")), ("value", Kv::Float(f32::NAN))]),
        axis(SLNT, "Slant", -10.0),
    ]));
    assert_eq!(text_style(&View::of(&n), None).get("fontVariations"), Some(&json!({"slnt": -10.0})));
}

#[test]
fn a_runs_axis_values_go_into_its_style_override() {
    let mut run = match inter(Some(vec![axis(WGHT, "Weight", 650.0)])) {
        Kv::Object(f) => f,
        _ => Vec::new(),
    };
    run.push(("styleID", Kv::Uint(3)));
    let td = o(vec![
        ("characters", s("Hi there")),
        ("characterStyleIDs", arr(vec![Kv::Uint(0), Kv::Uint(0), Kv::Uint(3), Kv::Uint(3)])),
        ("styleOverrideTable", arr(vec![Kv::Object(run)])),
    ]);
    let mut out = Obj::new();
    char_styles(&mut out, &td, 1.0, Some(16.0), &mut |_| {});
    assert_eq!(out["styleOverrideTable"]["3"]["fontVariations"], json!({"wght": 650.0}));
}

#[test]
fn a_run_that_picks_another_font_without_axis_values_drops_the_texts() {
    let bold =
        o(vec![("fontName", o(vec![("family", s("Inter")), ("style", s("Bold")), ("postscript", s("Inter-Bold"))])), ("styleID", Kv::Uint(4))]);
    let colour = o(vec![("textCase", Kv::Enum("UPPER")), ("styleID", Kv::Uint(5))]);
    let td = o(vec![
        ("characters", s("Hi there")),
        ("characterStyleIDs", arr(vec![Kv::Uint(0), Kv::Uint(4), Kv::Uint(5)])),
        ("styleOverrideTable", arr(vec![bold, colour])),
    ]);
    let mut out = Obj::new();
    char_styles(&mut out, &td, 1.0, Some(16.0), &mut |_| {});
    assert_eq!(out["styleOverrideTable"]["4"]["fontVariations"], json!({}), "another font: its named instance");
    assert!(out["styleOverrideTable"]["5"].get("fontVariations").is_none(), "the same font: the text's axis values stay");
}
