//! "Import as copy": a free id for a library file whose id is taken, and the file with only its
//! id changed.

use craft_theme::IdError;
use serde_json::Value;

/// The id an "import as copy" gives a file whose id is taken: `<id>-<n>`, shortening `<id>` so
/// the result keeps the id length limit. The result is checked against the id rules again, with `parse`.
pub(crate) fn copy_id<T>(id: &str, n: u32, parse: impl FnOnce(&str) -> Result<T, IdError>) -> Result<T, IdError> {
    const MAX_ID: usize = 64;
    let suffix = format!("-{n}");
    let keep = MAX_ID.saturating_sub(suffix.len()).min(id.len());
    // Ids are ASCII, so any byte index is a char boundary.
    let stem = id.get(..keep).unwrap_or_default();
    parse(&format!("{stem}{suffix}"))
}

/// `bytes` with every top-level `"id"` member's value replaced by `id`, everything else byte for byte. `bytes` must be
/// a JSON object that a library file parser accepted.
pub(crate) fn replace_top_level_id(bytes: &[u8], id: &str) -> Option<Vec<u8>> {
    edit_top_level(bytes, &[("id", Some(id))])
}

/// `bytes` with top-level members edited, everything else byte for byte: for each `(key, Some(text))` every member
/// named `key` gets the string `text` as its value, and there must be one; for each `(key, None)` the member named
/// `key` is removed with its separating comma, and there may be at most one. `bytes` must be a JSON object that a file parser accepted.
pub(crate) fn edit_top_level(bytes: &[u8], edits: &[(&str, Option<&str>)]) -> Option<Vec<u8>> {
    /// One member: where its key starts, where its value starts and ends.
    struct Member {
        key: usize,
        value: usize,
        end: usize,
        name: String,
    }
    let mut scan = Scanner { bytes, pos: bytes.len() - strip_bom(bytes).len() };
    let mut members = Vec::new();
    scan.ws();
    scan.expect(b'{')?;
    scan.ws();
    if scan.peek()? != b'}' {
        loop {
            let key = scan.pos;
            scan.string()?;
            let name: String = serde_json::from_slice(bytes.get(key..scan.pos)?).ok()?;
            scan.ws();
            scan.expect(b':')?;
            scan.ws();
            let value = scan.pos;
            scan.value()?;
            members.push(Member { key, value, end: scan.pos, name });
            scan.ws();
            match scan.next()? {
                b',' => scan.ws(),
                b'}' => break,
                _ => return None,
            }
        }
    }
    let mut spans: Vec<(usize, usize, String)> = Vec::new();
    for (key, text) in edits {
        let named: Vec<usize> = members.iter().enumerate().filter(|(_, m)| m.name == *key).map(|(i, _)| i).collect();
        match text {
            Some(text) => {
                if named.is_empty() {
                    return None;
                }
                spans.extend(named.iter().map(|&i| (members[i].value, members[i].end, json_string(text))));
            }
            None => match named[..] {
                [] => {}
                [i] => {
                    // The member and the comma after it; the last member takes the comma before it instead.
                    let (start, end) = match (members.get(i + 1), i.checked_sub(1).and_then(|p| members.get(p))) {
                        (Some(next), _) => (members[i].key, next.key),
                        (None, Some(prev)) => (prev.end, members[i].end),
                        (None, None) => (members[i].key, members[i].end),
                    };
                    spans.push((start, end, String::new()));
                }
                _ => return None,
            },
        }
    }
    spans.sort_by_key(|&(start, _, _)| start);
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    for (start, end, replacement) in spans {
        out.extend_from_slice(bytes.get(at..start)?);
        out.extend_from_slice(replacement.as_bytes());
        at = end;
    }
    out.extend_from_slice(bytes.get(at..)?);
    Some(out)
}

/// Just enough of a JSON scanner to find value spans in text serde_json has already accepted.
struct Scanner<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl Scanner<'_> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.pos += 1;
        Some(b)
    }

    fn expect(&mut self, b: u8) -> Option<()> {
        (self.next()? == b).then_some(())
    }

    fn ws(&mut self) {
        while self.peek().is_some_and(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    fn string(&mut self) -> Option<()> {
        self.expect(b'"')?;
        loop {
            match self.next()? {
                b'\\' => {
                    self.next()?;
                }
                b'"' => return Some(()),
                _ => {}
            }
        }
    }

    fn value(&mut self) -> Option<()> {
        match self.peek()? {
            b'"' => self.string(),
            b'{' | b'[' => self.container(),
            _ => {
                while self.peek().is_some_and(|b| !matches!(b, b',' | b'}' | b']' | b' ' | b'\t' | b'\n' | b'\r')) {
                    self.pos += 1;
                }
                Some(())
            }
        }
    }

    /// Skips an object or array; strings inside may contain brackets.
    fn container(&mut self) -> Option<()> {
        let mut depth = 0usize;
        loop {
            match self.peek()? {
                b'"' => self.string()?,
                b'{' | b'[' => {
                    depth += 1;
                    self.pos += 1;
                }
                b'}' | b']' => {
                    depth = depth.saturating_sub(1);
                    self.pos += 1;
                    if depth == 0 {
                        return Some(());
                    }
                }
                _ => self.pos += 1,
            }
        }
    }
}

fn strip_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes)
}

fn json_string(s: &str) -> String {
    Value::String(s.to_owned()).to_string()
}
