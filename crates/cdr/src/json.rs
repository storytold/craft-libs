//! A small, bounded JSON reader for the style texts of version 16 and later text (R108, R110).
//!
//! Those texts are objects of members, strings and nested objects, with an occasional array or
//! number. Members whose values are not strings or objects are kept as [`Value::Other`]: the
//! reader looks for none of them. Reading never recurses: containers wait on an explicit stack
//! no deeper than [`MAX_DEPTH`], and a document may hold at most the nodes the caller allows.

/// The most containers open at once.
const MAX_DEPTH: usize = 32;

/// A value of a document: strings and objects are kept, other values are passed over.
#[derive(Debug, PartialEq)]
pub(crate) enum Value {
    Str(String),
    /// The members in the order of their names, those of one name in the document's order.
    Obj(Vec<(String, Value)>),
    /// A number, literal or array.
    Other,
}

impl Value {
    /// The member `key` of an object, the first of that name.
    pub(crate) fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Obj(members) => {
                let at = members.partition_point(|(k, _)| k.as_str() < key);
                members.get(at).filter(|(k, _)| k == key).map(|(_, v)| v)
            }
            _ => None,
        }
    }

    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }
}

/// A container being read.
enum Open {
    Obj { members: Vec<(String, Value)>, key: Option<String> },
    Arr,
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
    /// Values the document may still hold.
    nodes: usize,
}

impl Reader<'_> {
    fn peek(&self) -> Option<u8> {
        self.b.get(self.at).copied()
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn eat(&mut self, c: u8) -> bool {
        self.space();
        let found = self.peek() == Some(c);
        self.at += usize::from(found);
        found
    }

    fn hex4(&mut self) -> Option<u32> {
        let digits = self.b.get(self.at..self.at.checked_add(4)?)?;
        let n = digits.iter().try_fold(0u32, |n, d| Some(n * 16 + char::from(*d).to_digit(16)?))?;
        self.at += 4;
        Some(n)
    }

    /// A string whose opening quote is next.
    fn string(&mut self) -> Option<String> {
        self.at += 1;
        let mut out: Vec<u8> = Vec::new();
        loop {
            let c = self.peek()?;
            self.at += 1;
            match c {
                b'"' => return String::from_utf8(out).ok(),
                0..=0x1f => return None,
                b'\\' => {
                    let e = self.peek()?;
                    self.at += 1;
                    let ch = match e {
                        b'"' | b'\\' | b'/' => char::from(e),
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => {
                            let first = self.hex4()?;
                            let unit = if (0xd800..0xdc00).contains(&first) && self.b.get(self.at..self.at + 2) == Some(b"\\u") {
                                let save = self.at;
                                self.at += 2;
                                match self.hex4() {
                                    Some(low) if (0xdc00..0xe000).contains(&low) => 0x1_0000 + ((first - 0xd800) << 10) + (low - 0xdc00),
                                    _ => {
                                        self.at = save;
                                        first
                                    }
                                }
                            } else {
                                first
                            };
                            char::from_u32(unit).unwrap_or('\u{fffd}')
                        }
                        _ => return None,
                    };
                    out.extend(ch.encode_utf8(&mut [0; 4]).as_bytes());
                }
                _ => out.push(c),
            }
        }
    }

    /// A number, `true`, `false` or `null`.
    fn bare(&mut self) -> Option<()> {
        let rest = self.b.get(self.at..)?;
        let end = rest.iter().position(|c| !matches!(c, b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' | b'-' | b'+' | b'.')).unwrap_or(rest.len());
        let token = rest.get(..end)?;
        self.at += end;
        (matches!(token, b"true" | b"false" | b"null") || is_number(token)).then_some(())
    }
}

/// Whether `t` is a JSON number: an integer without leading zeros, then maybe a fraction and an
/// exponent.
fn is_number(t: &[u8]) -> bool {
    /// What follows the digits `t` starts with, of which there must be one.
    fn digits(t: &[u8]) -> Option<&[u8]> {
        let n = t.iter().take_while(|c| c.is_ascii_digit()).count();
        if n == 0 { None } else { t.get(n..) }
    }
    let t = t.strip_prefix(b"-").unwrap_or(t);
    let Some(mut rest) = t.strip_prefix(b"0").or_else(|| digits(t)) else { return false };
    if let Some(fraction) = rest.strip_prefix(b".") {
        let Some(r) = digits(fraction) else { return false };
        rest = r;
    }
    if let Some(e) = rest.strip_prefix(b"e").or_else(|| rest.strip_prefix(b"E")) {
        let Some(r) = digits(e.strip_prefix(b"+").or_else(|| e.strip_prefix(b"-")).unwrap_or(e)) else { return false };
        rest = r;
    }
    rest.is_empty()
}

/// The JSON `text` holds, or `None` when it is not one value alone, nests past [`MAX_DEPTH`] or holds
/// more than `max_nodes` values.
pub(crate) fn parse(text: &str, max_nodes: usize) -> Option<Value> {
    let mut r = Reader { b: text.as_bytes(), at: 0, nodes: max_nodes };
    let mut stack: Vec<Open> = Vec::new();
    loop {
        // A value starts here.
        r.space();
        r.nodes = r.nodes.checked_sub(1)?;
        let mut done = match r.peek()? {
            b'{' => {
                r.at += 1;
                if stack.len() >= MAX_DEPTH {
                    return None;
                }
                if r.eat(b'}') {
                    Some(Value::Obj(Vec::new()))
                } else {
                    r.space();
                    if r.peek()? != b'"' {
                        return None;
                    }
                    let key = r.string()?;
                    if !r.eat(b':') {
                        return None;
                    }
                    stack.push(Open::Obj { members: Vec::new(), key: Some(key) });
                    None
                }
            }
            b'[' => {
                r.at += 1;
                if stack.len() >= MAX_DEPTH {
                    return None;
                }
                if r.eat(b']') {
                    Some(Value::Other)
                } else {
                    stack.push(Open::Arr);
                    None
                }
            }
            b'"' => Some(Value::Str(r.string()?)),
            _ => {
                r.bare()?;
                Some(Value::Other)
            }
        };
        // A value is complete: hand it to its container, and close the containers it ends.
        while let Some(value) = done.take() {
            match stack.last_mut() {
                None => {
                    r.space();
                    return (r.at == r.b.len()).then_some(value);
                }
                Some(Open::Obj { members, key }) => {
                    members.push((key.take()?, value));
                    if r.eat(b',') {
                        r.space();
                        if r.peek()? != b'"' {
                            return None;
                        }
                        *key = Some(r.string()?);
                        if !r.eat(b':') {
                            return None;
                        }
                    } else if r.eat(b'}') {
                        if let Some(Open::Obj { mut members, .. }) = stack.pop() {
                            // Stable, so the first member of a name stays the first.
                            members.sort_by(|a, b| a.0.cmp(&b.0));
                            done = Some(Value::Obj(members));
                        }
                    } else {
                        return None;
                    }
                }
                Some(Open::Arr) => {
                    if r.eat(b',') {
                        // The next element is read by the outer loop.
                    } else if r.eat(b']') {
                        stack.pop();
                        done = Some(Value::Other);
                    } else {
                        return None;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &str) -> Value {
        Value::Str(v.to_string())
    }

    #[test]
    fn objects_strings_and_other_values_read() {
        let v = parse(" {\"a\": {\"b\": \"x\\n\\u00e9\\ud83d\\ude00\"}, \"n\": 12, \"l\": [1, [2], {\"k\": 3}], \"t\": true,\n \"e\": {}} ", 100)
            .unwrap();
        assert_eq!(v.get("a").and_then(|a| a.get("b")), Some(&s("x\n\u{e9}\u{1f600}")));
        assert_eq!((v.get("n"), v.get("l"), v.get("t")), (Some(&Value::Other), Some(&Value::Other), Some(&Value::Other)));
        assert_eq!(v.get("e"), Some(&Value::Obj(Vec::new())));
        assert_eq!(v.get("missing"), None);
        assert_eq!(parse("\"a\"", 1), Some(s("a")));
    }

    /// Members are found whatever their order, and of two with one name the first counts.
    #[test]
    fn members_are_found_in_any_order() {
        let v = parse("{\"z\":\"1\",\"b\":\"2\",\"m\":\"3\",\"b\":\"4\",\"a\":\"5\"}", 100).unwrap();
        assert_eq!(["a", "b", "m", "z"].map(|k| v.get(k).and_then(Value::as_str)), [Some("5"), Some("2"), Some("3"), Some("1")]);
        assert_eq!((v.get(""), v.get("c"), v.get("zz")), (None, None, None));
    }

    #[test]
    fn malformed_documents_are_refused() {
        for bad in [
            "",
            "{",
            "}",
            "{\"a\"}",
            "{\"a\":}",
            "{\"a\":1,}",
            "{\"a\":1 \"b\":2}",
            "[1 2]",
            "{} x",
            "\"a",
            "\"\\q\"",
            "{\"a\":\"\u{1}\"}",
            "{1:2}",
            "[,]",
        ] {
            assert_eq!(parse(bad, 100), None, "{bad:?}");
        }
    }

    /// Values that are not strings or containers are JSON's literals and numbers, nothing near them.
    #[test]
    fn numbers_and_literals_are_checked() {
        for good in ["true", "false", "null", "0", "-0", "12", "-1.50", "0.5", "1e9", "2E+10", "3.25e-7"] {
            assert_eq!(parse(good, 1), Some(Value::Other), "{good}");
        }
        for bad in ["tru", "nullx", "True", "-", "+1", "01", "1.", ".5", "1.2.3", "1e", "1e+", "--1", "NaN", "Infinity"] {
            assert_eq!(parse(bad, 1), None, "{bad}");
        }
    }

    /// A lone surrogate reads as the replacement character.
    #[test]
    fn a_lone_surrogate_is_replaced() {
        assert_eq!(parse("\"\\ud83dx\\udc00\"", 4), Some(s("\u{fffd}x\u{fffd}")));
    }

    /// Nesting is bounded without recursion, and so is the count of values.
    #[test]
    fn depth_and_node_counts_are_bounded() {
        let deep = |n: usize| format!("{}{}", "[".repeat(n), "]".repeat(n));
        assert_eq!(parse(&deep(MAX_DEPTH), 1000), Some(Value::Other));
        assert_eq!(parse(&deep(MAX_DEPTH + 1), 1000), None);
        let objects = |n: usize| format!("{}1{}", "{\"a\":".repeat(n), "}".repeat(n));
        assert!(parse(&objects(MAX_DEPTH), 1000).is_some());
        assert_eq!(parse(&objects(MAX_DEPTH + 1), 1000), None);
        let many = format!("[{}]", vec!["1"; 50].join(","));
        assert_eq!(parse(&many, 51), Some(Value::Other));
        assert_eq!(parse(&many, 50), None);
        assert_eq!(parse(&deep(100_000), usize::MAX), None);
    }
}
