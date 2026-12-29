//! Office Math in RTF (RTF 1.9.1, "Math"): a math zone is `{\mmath{\*\moMath …}{\mmathPict …}}`,
//! or `{\mmath{\*\moMathPara{\*\moMath …}}{\mmathPict …}}` for a display equation. The control
//! words inside `\moMath` are the element names of Office Math Markup (ECMA-376 Part 1 §22.1)
//! with an `m` before them (`\mf`, `\mnum`, `\mr`), and a property's value is its group's text
//! (`{\mtype skw}`). The reader rebuilds the markup from the groups and reads it as OMML does;
//! the equation is kept in the linear format. The picture of the zone (`\mmathPict`), written
//! for readers without equations, is skipped once the equation was read.

use craft_math::math::{MAX_DEPTH, MNode};
use craft_math::math_tree::{child, child_count};

use super::Inline;
use super::reader::Reader;
use super::state::Dest;

/// Most bytes of markup rebuilt for one equation (hostile input); a longer one is left to its
/// picture.
const MAX_MATH_BYTES: usize = 1 << 20;

/// One open math group: an element of the markup being rebuilt.
#[derive(Default)]
pub(super) struct MathEl {
    /// The depth of the group that opened it.
    depth: usize,
    /// The OMML local name (`f`, `num`, `r`).
    name: String,
    /// The control word's parameter (`\msty2`).
    param: Option<i32>,
    /// Text read directly in the group: a run's text, a property's value.
    text: String,
    /// The child elements closed so far.
    xml: String,
    /// A run's math properties (`m:rPr` content).
    rpr: String,
}

/// Whether the element holds math content, so that text read directly in it is a run (Word writes
/// `{\mr …}` around it; the specification's own examples do not).
fn is_arg(name: &str) -> bool {
    matches!(name, "oMath" | "e" | "num" | "den" | "deg" | "sub" | "sup" | "lim" | "fName")
}

fn is_run_prop(name: &str) -> bool {
    matches!(name, "scr" | "sty" | "nor" | "lit")
}

/// Text for element content or an attribute value, without the characters XML can't carry.
fn esc(s: &str, o: &mut String) {
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\t' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}' => o.push(c),
            _ => {}
        }
    }
}

fn run_xml(rpr: &str, text: &str, o: &mut String) {
    o.push_str("<m:r>");
    if !rpr.is_empty() {
        o.push_str("<m:rPr>");
        o.push_str(rpr);
        o.push_str("</m:rPr>");
    }
    o.push_str("<m:t xml:space=\"preserve\">");
    esc(text, o);
    o.push_str("</m:t></m:r>");
}

/// A property's value: its group's text, else the control word's parameter. A run's style and
/// script are numbered in the order of their OMML values (`\msty2` is italic, `\mscr0` roman).
fn prop_value(name: &str, text: &str, param: Option<i32>) -> Option<String> {
    let text = text.trim();
    if !text.is_empty() {
        return Some(text.to_owned());
    }
    let p = param?;
    let named: &[&str] = match name {
        "sty" => &["p", "b", "i", "bi"],
        "scr" => &["roman", "script", "fraktur", "double-struck", "sans-serif", "monospace"],
        _ => &[],
    };
    Some(usize::try_from(p).ok().and_then(|i| named.get(i)).map_or_else(|| p.to_string(), |v| (*v).to_owned()))
}

fn prop_xml(name: &str, value: Option<&str>, o: &mut String) {
    o.push_str("<m:");
    o.push_str(name);
    if let Some(v) = value {
        o.push_str(" m:val=\"");
        esc(v, o);
        o.push('"');
    }
    o.push_str("/>");
}

/// The structure of an equation without what the linear format is free to change: where runs
/// end and how they are styled, spaces, and whether brackets and function names are objects or
/// text.
fn shape(nodes: &[MNode]) -> String {
    fn go(nodes: &[MNode], depth: usize, o: &mut String) {
        if depth > MAX_DEPTH {
            return;
        }
        for n in nodes {
            match n {
                MNode::Run(r) => o.extend(r.text.chars().filter(|c| !c.is_whitespace())),
                MNode::Delim { beg, end, sep, elems, .. } => {
                    o.extend(*beg);
                    for (i, e) in elems.iter().enumerate() {
                        if i > 0 {
                            o.extend(*sep);
                        }
                        go(e, depth + 1, o);
                    }
                    o.extend(*end);
                }
                MNode::Func { name, e } => {
                    go(name, depth + 1, o);
                    go(e, depth + 1, o);
                }
                _ => {
                    o.push_str(&format!("\u{1}{:?}", std::mem::discriminant(n)));
                    for i in 0..child_count(n) {
                        o.push('\u{2}');
                        go(child(n, i).map_or(&[], Vec::as_slice), depth + 1, o);
                    }
                    o.push('\u{3}');
                }
            }
        }
    }
    let mut o = String::new();
    go(nodes, 0, &mut o);
    o
}

impl MathEl {
    /// Text read directly in an argument becomes a run, before the element that follows it.
    fn flush_text(&mut self) {
        if is_arg(&self.name) {
            let text = std::mem::take(&mut self.text);
            if !text.trim().is_empty() {
                run_xml("", &text, &mut self.xml);
            }
        }
    }

    /// The element as markup: a run, an element with its children, or a property with its value.
    fn into_xml(mut self) -> String {
        let mut o = String::new();
        if self.name == "r" {
            run_xml(&self.rpr, &self.text, &mut o);
            return o;
        }
        self.flush_text();
        if self.xml.is_empty() && !is_arg(&self.name) {
            // An empty character property (`{\mbegChr }`) says "none"; any other empty one is on.
            let chr = matches!(self.name.as_str(), "chr" | "begChr" | "endChr" | "sepChr");
            let value = prop_value(&self.name, &self.text, self.param).or_else(|| chr.then(String::new));
            prop_xml(&self.name, value.as_deref(), &mut o);
            return o;
        }
        o.push_str("<m:");
        o.push_str(&self.name);
        o.push('>');
        o.push_str(&self.xml);
        o.push_str("</m:");
        o.push_str(&self.name);
        o.push('>');
        o
    }
}

impl Reader {
    /// The words of a math zone. True when the word was one and needs nothing more.
    pub(super) fn math_word(&mut self, w: &str, p: Option<i32>, starred: bool, first_in_group: bool) -> bool {
        match self.st.dest {
            Dest::Body if first_in_group => match w {
                "mmath" => self.st.dest = Dest::Math,
                "moMathPara" => {
                    self.st.dest = Dest::Math;
                    self.st.math_display = true;
                }
                "moMath" => {
                    self.st.dest = Dest::Math;
                    self.open_math("oMath", None);
                }
                "mmathPict" if self.math_was_read() => self.st.dest = Dest::Skip,
                _ => return false,
            },
            Dest::Math => return self.word_in_math(w, p, starred, first_in_group),
            _ => return false,
        }
        true
    }

    fn word_in_math(&mut self, w: &str, p: Option<i32>, starred: bool, first_in_group: bool) -> bool {
        let Some(name) = w.strip_prefix('m').filter(|n| !n.is_empty()) else {
            // Another destination inside the zone is not math text.
            if first_in_group && (starred || matches!(w, "field" | "shp" | "shpgrp") || self.destination_for_word(w).is_some()) {
                self.st.dest = Dest::Skip;
                return true;
            }
            // Characters are read as everywhere (`\uN`, and `\f` for the code page of `\'hh`);
            // formatting and paragraph words mean nothing to the equation.
            return !matches!(w, "u" | "uc" | "f" | "emdash" | "endash" | "bullet" | "lquote" | "rquote" | "ldblquote" | "rdblquote");
        };
        if !first_in_group {
            // `{\mr\mscr0\msty2 a}`: a run's properties follow its word.
            if is_run_prop(name)
                && let Some(el) = self.math.last_mut()
            {
                let value = prop_value(name, "", p);
                match el.name.as_str() {
                    "r" => prop_xml(name, value.as_deref(), &mut el.rpr),
                    "rPr" => prop_xml(name, value.as_deref(), &mut el.xml),
                    _ => {}
                }
            }
            return true;
        }
        match name {
            "math" => {}
            "oMathPara" => self.st.math_display = true,
            // The picture stands for an equation that was not read.
            "mathPict" => self.st.dest = if self.math_was_read() { Dest::Skip } else { Dest::Body },
            "oMath" => self.open_math(name, p),
            // Outside an equation: the paragraph's properties.
            _ if self.math.is_empty() => self.st.dest = Dest::Skip,
            _ => self.open_math(name, p),
        }
        true
    }

    /// Whether the text just before here is an equation: the zone's picture repeats it.
    fn math_was_read(&self) -> bool {
        matches!(self.para.inlines.last(), Some(Inline::Equation { .. }))
    }

    fn open_math(&mut self, name: &str, param: Option<i32>) {
        if let Some(parent) = self.math.last_mut() {
            parent.flush_text();
        }
        self.math_bytes = self.math_bytes.saturating_add(name.len().saturating_mul(2).saturating_add(24));
        self.math.push(MathEl { depth: self.depth(), name: name.to_owned(), param, ..Default::default() });
    }

    /// Text in a math zone: the open element's.
    pub(super) fn math_text(&mut self, s: &str) {
        let Some(el) = self.math.last_mut() else { return };
        self.math_bytes = self.math_bytes.saturating_add(s.len().saturating_mul(6));
        if self.math_bytes <= MAX_MATH_BYTES {
            el.text.push_str(s);
        }
    }

    /// A group at `depth` closes: the elements opened in it are done.
    pub(super) fn close_math(&mut self, depth: usize) {
        while self.math.last().is_some_and(|e| e.depth >= depth) {
            let Some(el) = self.math.pop() else { return };
            let Some(parent) = self.math.last_mut() else {
                self.finish_equation(el.into_xml());
                return;
            };
            if parent.name != "r" {
                parent.xml.push_str(&el.into_xml());
            } else if el.name == "rPr" {
                parent.rpr.push_str(&el.xml);
            } else if is_run_prop(&el.name) {
                parent.rpr.push_str(&el.into_xml());
            }
        }
    }

    /// The `\moMath` group closed: its equation goes into the paragraph, in the linear format.
    fn finish_equation(&mut self, xml: String) {
        if std::mem::take(&mut self.math_bytes) > MAX_MATH_BYTES {
            return;
        }
        let Some(inner) = xml.strip_prefix("<m:oMath>") else { return };
        let xml = format!("<m:oMath xmlns:m=\"{}\">{inner}", craft_math::omml::MATH_NS);
        let Some(math) = craft_math::omml::read_str(&xml) else { return };
        let linear = craft_math::math::to_linear(&math.nodes);
        // The linear format is all the flow carries of an equation. Where reading it back gives
        // another structure (`2` before a fraction joins its numerator), the equation would be a
        // different one: the zone's picture is kept instead.
        if linear.trim().is_empty() || shape(&craft_math::math::parse_linear(&linear)) != shape(&math.nodes) {
            return;
        }
        self.para.inlines.push(Inline::Equation { linear, display: self.st.math_display });
        self.para_has = true;
    }
}
