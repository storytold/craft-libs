//! Takes text that can be the user's out of the messages of panics.

/// Stands in a message for a path.
const PATH: &str = "<path>";

/// `message` without the text it quotes between backticks and without paths.
pub(super) fn message(message: &str) -> String {
    paths(&quoted(message))
}

/// `message` with each backticked span replaced by `…`, so a panic text carries no quoted user
/// data: std quotes the string it was slicing (``byte index 5 is not a char boundary; … of `<the
/// string>` ``), and that string can be the user's writing. An unpaired backtick leaves the rest
/// of the message out too.
fn quoted(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    for (i, part) in message.split('`').enumerate() {
        if i % 2 == 1 {
            out.push_str("`…");
        } else {
            if i > 0 {
                out.push('`');
            }
            out.push_str(part);
        }
    }
    out
}

/// `message` with each path replaced by `<path>`. This includes paths from the root of a drive or of the file system,
/// Windows paths from the root of the current drive, and paths from a home folder, from `.` or `..`, of a network share,
/// or in a `file:` address.
///
/// A path in double quotes ends with them. Any other can have spaces and punctuation in its names, so the rest of its
/// line goes too, but for the number of a system error at the end (`(os error 2)`). A relative path (`logo.ai`,
/// `drawings/logo.ai`) looks like other text and stays, and so do a lone name without an extension after a backslash
/// (`\logo`) and what follows a line break in a name without quotes.
pub(super) fn paths(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    let mut before = None;
    // The place up to which the message is a path that was replaced.
    let mut skip = 0;
    let mut seen = Seen::default();
    for (at, character) in message.char_indices() {
        if at >= skip {
            let text = message.get(at..).unwrap_or_default();
            if starts_path(before, text, &mut seen) {
                out.push_str(PATH);
                skip = at + path_len(before, text, &mut seen);
            } else {
                out.push(character);
            }
        }
        before = Some(character);
    }
    out
}

/// What the looks at a message have shown about the rest of it, so that no part is read again from each place before it.
/// The time for a message then grows with its length, not with the square of it.
#[derive(Debug, Default, PartialEq, Eq)]
struct Seen {
    /// No path from the root of the current drive starts at a place with more text after its backslash than this.
    /// `None` before the first run of names was rejected.
    rejected_above: Option<usize>,
    /// No double quote closes a path from here on.
    unclosed: bool,
}

/// Whether a path starts with `text`, which follows the character `before`.
fn starts_path(before: Option<char>, text: &str, seen: &mut Seen) -> bool {
    if before.is_some_and(|before| before.is_ascii_alphanumeric()) {
        return false;
    }
    if text.get(..6).is_some_and(|scheme| scheme.eq_ignore_ascii_case("file:/")) {
        return true;
    }
    if let [drive, b':', b'\\' | b'/', ..] = text.as_bytes()
        && drive.is_ascii_alphabetic()
    {
        return true;
    }
    if let Some(share) = text.strip_prefix("\\\\") {
        return share.starts_with(names_file);
    }
    if let Some(rooted) = text.strip_prefix('\\') {
        return before != Some('\\') && is_rooted(rooted, seen);
    }
    if let Some(home) = text.strip_prefix('~') {
        let user_end = |c: char| !(c.is_alphanumeric() || matches!(c, '.' | '_' | '-'));
        return home.trim_start_matches(|c| !user_end(c)).starts_with(['/', '\\']);
    }
    if let Some(folder) = text.strip_prefix("..").or_else(|| text.strip_prefix('.')) {
        return folder.starts_with(['/', '\\']);
    }
    // `</svg>` and `(a)/(b)` are no paths.
    if !text.starts_with('/') || matches!(before, Some('/' | '<' | ')' | ']')) {
        return false;
    }
    let name = text.trim_start_matches('/');
    // `https://host` is no path; `sqlite:///folder` has one.
    let host = before == Some(':') && text.len() - name.len() == 2;
    !host && name.starts_with(names_file)
}

/// Whether `text`, which follows a backslash, goes on as a path from the root of the current drive. Escapes (`\n`, `\d\s`)
/// look like names of one character, so one of its names has to be longer, or its only name has an extension.
///
/// A run of one-character names that leads to no path is rejected as a whole: a look from a later name of it reads the
/// same names to the same end.
fn is_rooted(text: &str, seen: &mut Seen) -> bool {
    if seen.rejected_above.is_some_and(|rejected| text.len() > rejected) {
        return false;
    }
    let in_name = |c: char| c.is_ascii_alphanumeric() || matches!(c, ' ' | '.' | '_' | '-') || !c.is_ascii();
    let mut only = true;
    // The length of the text from the current name on.
    let mut left = text.len();
    for part in text.split('\\') {
        let name = part.split(|c| !in_name(c)).next().unwrap_or_default();
        let ends = name.len() < part.len();
        let long = name.chars().nth(1).is_some();
        if only && (ends || name.len() == text.len()) {
            return name.split_once('.').is_some_and(|(stem, extension)| !stem.is_empty() && extension.starts_with(char::is_alphanumeric));
        }
        if long {
            return true;
        }
        if ends || name.is_empty() {
            break;
        }
        only = false;
        left = left.saturating_sub(part.len() + 1);
    }
    seen.rejected_above = Some(left);
    false
}

/// Whether the name of a file or folder can be expected to start with `character`.
fn names_file(character: char) -> bool {
    !character.is_whitespace() && !matches!(character, '*' | '=' | '>' | ')' | ',' | ';' | '"' | '\'' | '`' | '|' | '\\')
}

/// The length of the path that `text` starts with, after the character `before`.
fn path_len(before: Option<char>, text: &str, seen: &mut Seen) -> usize {
    if before == Some('"') && !seen.unclosed {
        if let Some(end) = closing_quote(text) {
            return end;
        }
        // A look from a later quote reads the same characters: a backslash before that quote does not reach past it.
        seen.unclosed = true;
    }
    let text = text.split('\n').next().unwrap_or_default();
    text.rfind(" (os error ").filter(|at| text.get(*at..).is_some_and(is_error_number)).unwrap_or(text.len())
}

/// The place of the double quote that ends the quoted `text`. One after a backslash, or with a letter or a digit after
/// it, is in the text.
fn closing_quote(text: &str) -> Option<usize> {
    let mut escaped = false;
    for (at, character) in text.char_indices() {
        if escaped {
            escaped = false;
        } else if character == '\\' {
            escaped = true;
        } else if character == '"' && !text.get(at + 1..).is_some_and(|after| after.starts_with(char::is_alphanumeric)) {
            return Some(at);
        }
    }
    None
}

/// Whether `text` is ` (os error <number>)` with no more than punctuation after it.
fn is_error_number(text: &str) -> bool {
    let Some((number, after)) = text.strip_prefix(" (os error ").and_then(|rest| rest.split_once(')')) else { return false };
    let digits = number.strip_prefix('-').unwrap_or(number);
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) && after.chars().all(|c| c.is_ascii_punctuation() || c == ' ')
}

#[cfg(test)]
mod tests {
    use super::{Seen, is_rooted, message, path_len, paths, starts_path};

    // One look rejects a whole run of short names, and one look finds that no quote closes, so a long message is not read
    // again from each of its backslashes or quotes.
    #[test]
    fn rejected_text_is_read_once() {
        let mut seen = Seen::default();
        assert!(!is_rooted(&r"_\".repeat(1000), &mut seen));
        assert_eq!(seen, Seen { rejected_above: Some(0), unclosed: false }, "the run goes to the end");
        let mut seen = Seen::default();
        assert!(!is_rooted(r"_\_\_! and more", &mut seen));
        assert_eq!(seen, Seen { rejected_above: Some("_! and more".len()), unclosed: false }, "the run ends at its last name");
        let mut seen = Seen::default();
        assert_eq!(path_len(Some('"'), "c:/a\n\"c:/b\n", &mut seen), "c:/a".len());
        assert_eq!(seen, Seen { rejected_above: None, unclosed: true });

        let names = r"\_".repeat(1000);
        assert_eq!(paths(&names), names);
        assert_eq!(paths(&"\"c:/a\n".repeat(1000)), "\"<path>\n".repeat(1000));
    }

    // What earlier looks have shown changes no answer, in every text of up to six of these characters.
    #[test]
    fn earlier_looks_change_no_answer() {
        let mut texts = vec![String::new()];
        for _ in 0..6 {
            texts = texts.iter().flat_map(|text| ['\\', '_', '!', '.', '"', '/', 'a'].map(|next| format!("{text}{next}"))).collect();
            for text in &texts {
                let (mut before, mut seen) = (None, Seen::default());
                for (at, character) in text.char_indices() {
                    let rest = text.get(at..).unwrap_or_default();
                    let starts = starts_path(before, rest, &mut seen);
                    assert_eq!(starts, starts_path(before, rest, &mut Seen::default()), "{text} at {at}");
                    if starts {
                        let len = path_len(before, rest, &mut seen);
                        assert_eq!(len, path_len(before, rest, &mut Seen::default()), "{text} at {at}");
                    }
                    before = Some(character);
                }
            }
        }
        assert_eq!(texts.len(), 7_usize.pow(6));
    }

    // Each path goes whole, also with spaces, quotes and punctuation in its names, and what the message says around it stays.
    #[test]
    fn paths_are_replaced() {
        for (text, expected) in [
            ("cannot read /Users/ann/Client X/logo.ai", "cannot read <path>"),
            ("cannot read /home/ann/a: b, c.ai: No such file or directory (os error 2)", "cannot read <path> (os error 2)"),
            (r"cannot read C:\Users\Ann Lee\logo.ai", "cannot read <path>"),
            (r"cannot read \Users\Example\client.ai", "cannot read <path>"),
            (r#"cannot read "\é ._2-\client.ai" now"#, r#"cannot read "<path>" now"#),
            (r"cannot read \a\private.txt", "cannot read <path>"),
            (r"cannot read \a\b\Client", "cannot read <path>"),
            (r"cannot read \private.txt", "cannot read <path>"),
            (r"cannot read \a.txt: denied (os error 5)", "cannot read <path> (os error 5)"),
            (r"cannot read \Client X.v2.txt, then C:\b", "cannot read <path>"),
            (r#"cannot read "\private.txt" now"#, r#"cannot read "<path>" now"#),
            ("path=c:/Users/Ann/logo.ai", "path=<path>"),
            (r"cannot read \\server\share\logo.ai", "cannot read <path>"),
            (r"cannot read \\?\C:\Users\Ann\logo.ai", "cannot read <path>"),
            ("cannot read //server/share/logo.ai", "cannot read <path>"),
            ("no folder ~/Client X", "no folder <path>"),
            ("no folder ~ann/Client X", "no folder <path>"),
            ("no folder ../Client X or ./Client Y", "no folder <path>"),
            ("cannot open FILE:///Users/ann/Client%20X.ai", "cannot open <path>"),
            ("cannot open sqlite:///Users/ann/library", "cannot open sqlite:<path>"),
            ("(/Users/ann/logo.ai) is locked", "(<path>"),
            (
                r#"Custom { path: "/Users/ann/a \"b\" c.ai", other: "C:\\Users\\Ann\\d.ai", code: 2 }"#,
                r#"Custom { path: "<path>", other: "<path>", code: 2 }"#,
            ),
            (r#"cannot read "/Users/ann/a"b.ai""#, r#"cannot read "<path>""#),
            (r#"cannot read "C:\Users\Ann\" now"#, r#"cannot read "<path>"#),
            ("/Users/ann/logo.ai\nthe second line\n", "<path>\nthe second line\n"),
            ("no \"/Users/ann/a\nb.ai\"\n  left: 1", "no \"<path>\"\n  left: 1"),
            ("ouvrir é/Users/ann", "ouvrir é<path>"),
        ] {
            assert_eq!(paths(text), expected, "{text}");
        }
    }

    // Slashes, backslashes, dots and colons of other text are no path.
    #[test]
    fn other_text_stays() {
        for text in [
            "index out of bounds: the len is 3 but the index is 5",
            "a / b, and/or, 1/2, f(x)/g(y), // note, /* note */",
            "unexpected </svg> at 12:30, ratio 16:9",
            "https://example.com/a returned 404",
            "unexpected '\\n' or \"\\\\\"",
            r"\d+\s*",
            r"\n",
            r"\d\s, \r\n, \w+, \.$",
            r"one\nline. The next",
            "wait... then ~5 more",
            "\u{1f980} /",
            "",
        ] {
            assert_eq!(paths(text), text);
        }
    }

    // A path in backticks goes with them, and the rest of a path with a backtick in it goes too.
    #[test]
    fn a_path_with_backticks_goes_whole() {
        assert_eq!(message("no `/Users/ann/logo.ai` here"), "no `…` here");
        assert_eq!(message("no /Users/ann/a`b`c.ai"), "no <path>");
    }
}
