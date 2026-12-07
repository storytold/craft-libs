//! Writing HWPX: a new package from a document ([`new`]).
//!
//! 본 제품은 한글과컴퓨터의 한글 문서 파일(.hwp) 공개 문서를 참고하여 개발하였습니다.

pub(crate) mod back;
pub(crate) mod marks;
pub(crate) mod new;
pub(crate) mod restyle;

/// What a save did and left out. Only what was left out is told: each line is logged with
/// `log::warn!` when the save ends (see [`SaveReport::log`]). The counts are of a save back into
/// the file read; a new package fills in only `skipped`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct SaveReport {
    pub modified: usize,
    pub inserted: usize,
    pub deleted: usize,
    pub unchanged: usize,
    /// Paragraphs given another paragraph shape (alignment, indents, spacing).
    pub restyled: usize,
    /// Tables written again or added.
    pub tables: usize,
    /// Pictures added, replaced, resized or removed.
    pub pictures: usize,
    /// Edits not written, with why ("section 1, paragraph 12: text and objects in one run").
    pub skipped: Vec<String>,
}

impl SaveReport {
    /// Log what was left out, one warning each.
    pub fn log(&self) {
        for s in &self.skipped {
            log::warn!("HWPX save: {s}");
        }
    }
}

/// `xml` with each prefix of `prefixes` that it uses (`<pfx:`) and its root element doesn't
/// bind given its namespace there. Written parts copy a source part's root as it was; the
/// elements made for them use the usual prefixes, which a source written with others (or with a
/// default namespace) doesn't declare.
pub(crate) fn bind_prefixes(xml: String, prefixes: &[(&str, &str)]) -> String {
    let mut at = 0;
    // the root start tag: past the declaration, instructions and comments, each skipped whole
    while let Some(i) = xml.get(at..).and_then(|r| r.find('<')) {
        let rest = xml.get(at + i + 1..).unwrap_or("");
        let skip = if let Some(r) = rest.strip_prefix("!--") {
            3 + r.find("-->").map_or(r.len(), |e| e + 3)
        } else if rest.starts_with('?') {
            rest.find("?>").map_or(rest.len(), |e| e + 2)
        } else if rest.starts_with('!') {
            rest.find('>').map_or(rest.len(), |e| e + 1)
        } else {
            at += i;
            break;
        };
        at += i + 1 + skip;
    }
    // its end: the first `>` outside a quoted value; the names of its attributes on the way
    let (mut quote, mut name, mut spaced, mut declared, mut end) = (None, String::new(), false, Vec::new(), None);
    for (k, c) in xml.get(at..).unwrap_or("").char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '=') => declared.push(std::mem::take(&mut name)),
            (None, '>') => {
                end = Some(at + k);
                break;
            }
            (None, c) if c.is_whitespace() => spaced = true,
            (None, c) => {
                // a name after a space starts a new attribute (spaces before `=` don't)
                if std::mem::take(&mut spaced) {
                    name.clear();
                }
                name.push(c);
            }
        }
    }
    let Some(end) = end else { return xml };
    let root = xml.get(at..end).unwrap_or("");
    let name_end = root.find(|c: char| c.is_whitespace() || c == '/').unwrap_or(root.len());
    let mut add = String::new();
    for (pfx, uri) in prefixes {
        let attr = format!("xmlns:{pfx}");
        if xml.contains(&format!("<{pfx}:")) && !declared.contains(&attr) {
            add.push_str(&format!(" xmlns:{pfx}=\"{uri}\""));
        }
    }
    if add.is_empty() {
        return xml;
    }
    let mut out = xml;
    out.insert_str(at + name_end, &add);
    out
}

/// XML text escaping (`&`, `<`, `>`); characters XML 1.0 can't hold are left out.
pub(crate) fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            // characters XML 1.0 has no place for (U+0000, other C0 controls, U+FFFE, U+FFFF):
            // written, they leave the part unreadable
            '\t' | '\n' | '\r' => o.push(c),
            c if c < ' ' || c == '\u{FFFE}' || c == '\u{FFFF}' => {}
            _ => o.push(c),
        }
    }
    o
}

/// A quoted attribute value: double quotes unless the value has some.
pub(crate) fn attr(s: &str) -> String {
    let mut v = esc(s).replace('\n', "&#10;").replace('\r', "&#13;").replace('\t', "&#9;");
    if v.contains('"') {
        if v.contains('\'') {
            v = v.replace('"', "&quot;");
            format!("\"{v}\"")
        } else {
            format!("'{v}'")
        }
    } else {
        format!("\"{v}\"")
    }
}

/// The caller's font for Hangul text whose own font has none ([`crate::WriteOptions::hangul_font`]).
pub(crate) type HangulFont = Option<fn(&str) -> Option<String>>;

#[cfg(test)]
pub(crate) mod tests;
#[cfg(test)]
mod tests_back;
