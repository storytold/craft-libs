//! Keys, passwords and tokens.

use super::is_mark;
use super::path::closing_quote;
use super::quotes::QuoteEnds;
use super::scan::{char_at, char_before, escape_level, line_end, next, part, rest, run};
use crate::text::{Edit, ReportText};

/// Starts of keys whose shape is known, with the least number of characters after them.
const SHAPES: &[(&str, usize)] = &[
    ("ghp_", 20),
    ("gho_", 20),
    ("ghu_", 20),
    ("ghs_", 20),
    ("ghr_", 20),
    ("github_pat_", 20),
    ("glpat-", 16),
    ("sk-", 16),
    ("sk_live_", 12),
    ("sk_test_", 12),
    ("pk_live_", 12),
    ("rk_live_", 12),
    ("xoxa-", 10),
    ("xoxb-", 10),
    ("xoxp-", 10),
    ("npm_", 20),
    ("hf_", 20),
    ("AKIA", 16),
    ("ASIA", 16),
    ("AIza", 30),
    ("eyJ", 20),
];

/// Words after which the value is always hidden.
const PRIVATE: &[&str] = &["password", "passwd", "passphrase", "pwd", "secret", "cookie", "authorization", "bearer"];

/// Words after which a long value with letters and digits is hidden.
const MAYBE_PRIVATE: &[&str] = &["token", "key", "credential", "credentials", "signature", "session", "auth", "nonce"];

/// Credential labels without spaces, hyphens, or underscores.
const LABELS: &[&str] = &[
    "apikey",
    "apitoken",
    "apisecret",
    "accesskey",
    "accesstoken",
    "refreshtoken",
    "authkey",
    "authtoken",
    "authorizationtoken",
    "clientkey",
    "clientsecret",
    "privatekey",
    "secretkey",
    "sessionkey",
    "sessiontoken",
    "idtoken",
    "securitytoken",
    "csrftoken",
    "xsrftoken",
    "signingkey",
    "encryptionkey",
    "accesskeyid",
    "secretaccesskey",
    "awsaccesskeyid",
    "awssecretaccesskey",
    "awssessiontoken",
    "oauthtoken",
    "oauthaccesstoken",
    "oauthrefreshtoken",
    "githubtoken",
    "xapikey",
    "xauthtoken",
];

/// Every key, password and token of the text.
pub(super) fn secrets(text: &ReportText) -> Vec<Edit> {
    let t = text.as_str();
    let mut edits = Vec::new();
    let mut at = 0;
    let mut blocks = t.match_indices("-----END ").peekable();
    let mut labels_end = 0;
    let mut keys = KeyRun::default();
    let mut quotes = QuoteEnds::default();
    while let Some(c) = char_at(t, at) {
        let found = if c == '-' && rest(t, at).starts_with("-----BEGIN ") {
            while blocks.peek().is_some_and(|&(end, _)| end < at) {
                blocks.next();
            }
            let end = blocks.peek().map_or_else(|| block_without_end(t, at), |&(end, _)| line_end(t, end));
            Some((at, end))
        } else if c.is_ascii_alphanumeric() && !char_before(t, at).is_some_and(|c| c.is_ascii_alphanumeric()) {
            shaped_key(t, at, &mut keys).or_else(|| {
                let label = label_at(t, at, &mut labels_end);
                after_word(t, at, label, &mut keys, &mut quotes)
            })
        } else {
            None
        };
        if let Some((start, end)) = found {
            edits.push(Edit::new(start..end, "<secret>"));
            at = end;
        } else {
            at = next(t, at);
        }
    }
    edits
}

/// The end of the key's data when its closing line is missing. Header lines and an empty line can stand before the data, and
/// belong to the key only when data follows.
fn block_without_end(t: &str, at: usize) -> usize {
    let begin = line_end(t, at);
    let (headers, folded_data) = headers_end(t, begin);
    let data = next_line(t, headers).filter(|(line, _)| line.trim().is_empty()).map_or(headers, |(_, end)| end);
    let mut end = data;
    while let Some((_, line)) = next_line(t, end).filter(|(line, _)| is_key_data(line)) {
        end = line;
    }
    // After indented data and an indented line of the log, only an empty line can say that all of them were headers.
    let whole = data > headers || folded_data.is_none_or(|last| last == headers);
    if end > data && whole { end } else { folded_data.unwrap_or(begin) }
}

/// Where the header lines of a key end, such as `Proc-Type: 4,ENCRYPTED`, and where the last of them ends that can be data. A
/// header goes on in the lines after it that start with a space, and data that is indented looks the same.
fn headers_end(t: &str, begin: usize) -> (usize, Option<usize>) {
    let mut end = begin;
    let mut data = None;
    while let Some((line, after)) = next_line(t, end) {
        let folded = end > begin && line.starts_with([' ', '\t']) && !line.trim().is_empty();
        // The next key starts its own block.
        if line.contains("-----BEGIN ") || !(folded || is_header(line)) {
            break;
        }
        if is_key_data(line) {
            data = Some(after);
        }
        end = after;
    }
    (end, data)
}

/// The line after the one that ends at `end`, and where it ends.
fn next_line(t: &str, end: usize) -> Option<(&str, usize)> {
    if end >= t.len() {
        return None;
    }
    let line = line_end(t, end + 1);
    Some((part(t, end + 1, line), line))
}

fn is_header(line: &str) -> bool {
    line.trim_start().split_once(':').is_some_and(|(name, value)| {
        name.starts_with(|c: char| c.is_ascii_alphabetic())
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && (value.is_empty() || value.starts_with([' ', '\t']))
    })
}

fn is_key_data(line: &str) -> bool {
    let line = line.trim();
    !line.is_empty() && line.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
}

fn in_key(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+' | '/' | '=' | '~')
}

fn shaped_key(t: &str, at: usize, keys: &mut KeyRun) -> Option<(usize, usize)> {
    let (start, least) = SHAPES.iter().find(|(start, _)| rest(t, at).starts_with(start))?;
    keys.read(t, at);
    let end = keys.trimmed_end.max(at);
    (end - at >= start.len() + least && keys.digit.is_some_and(|digit| digit >= at)).then_some((at, end))
}

/// The end of a credential label at `at`. Reads each compound word once.
fn label_at(t: &str, at: usize, labels_end: &mut usize) -> Option<usize> {
    if at < *labels_end {
        return None;
    }
    let end = run(t, at, |c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'));
    *labels_end = end;
    let word = part(t, at, end).trim_end_matches(['_', '-']);
    LABELS.iter().any(|label| matches_label(word, label)).then_some(end)
}

/// Matches a label after an optional prefix such as `OPENAI_`.
fn matches_label(word: &str, label: &str) -> bool {
    let separator = |b| matches!(b, b'_' | b'-');
    let mut bytes = word.bytes().rev();
    for want in label.bytes().rev() {
        if !bytes.find(|&b| !separator(b)).is_some_and(|b| b.eq_ignore_ascii_case(&want)) {
            return false;
        }
    }
    bytes.next().is_none_or(separator)
}

/// The value after a word such as `password` at `at`.
fn after_word(t: &str, at: usize, label: Option<usize>, keys: &mut KeyRun, quotes: &mut QuoteEnds) -> Option<(usize, usize)> {
    let end = label.unwrap_or_else(|| run(t, at, |c| c.is_ascii_alphanumeric()));
    let word = part(t, at, end);
    let ends_with = |list: &[&str]| {
        list.iter().any(|known| {
            let head = word.len().checked_sub(known.len());
            head.and_then(|i| word.get(i..)).is_some_and(|end| end.eq_ignore_ascii_case(known))
        })
    };
    let private = label.is_some() || ends_with(PRIVATE);
    if !private && !ends_with(MAYBE_PRIVATE) {
        return None;
    }
    let mut start = run(t, end, |c| matches!(c, '"' | '\'' | '`' | '\\' | ']'));
    let separator = run(t, start, |c| matches!(c, ' ' | '\t'));
    let sign = char_at(t, separator).is_some_and(|c| matches!(c, '=' | ':'));
    if sign {
        start = next(t, separator);
    }
    let start = run(t, start, |c| matches!(c, ' ' | '\t'));
    let quote_at = run(t, start, |c| c == '\\');
    let quote = char_at(t, quote_at).and_then(closing_quote).map(|close| (close, escape_level(t, quote_at)));
    let start = if quote.is_some() { next(t, quote_at) } else { start };
    value_end(t, start, word, private && sign, quote, keys, quotes).map(|end| (start, end))
}

fn value_end(
    t: &str,
    start: usize,
    word: &str,
    certain: bool,
    quote: Option<(char, u32)>,
    keys: &mut KeyRun,
    quotes: &mut QuoteEnds,
) -> Option<usize> {
    let random = if certain { None } else { Some(random_end(t, start, keys)?) };
    let whole_line = word.eq_ignore_ascii_case("authorization") || word.eq_ignore_ascii_case("cookie");
    let end = match (quote, random) {
        (Some((quote, level)), _) => quotes.find(t, start, quote, level).map_or_else(|_| line_end(t, start), |closing| closing.text_end),
        (None, Some(end)) => end,
        (None, None) if whole_line => start + part(t, start, line_end(t, start)).trim_end().len(),
        _ => run(t, start, |c| !c.is_whitespace() && !matches!(c, '"' | '\'' | '`' | '&')),
    };
    (end > start && !is_mark(part(t, start, end))).then_some(end)
}

/// Where a value ends if it is long and has both letters and digits.
fn random_end(t: &str, start: usize, keys: &mut KeyRun) -> Option<usize> {
    if rest(t, start).starts_with(['/', '~', '.']) {
        return None;
    }
    keys.read(t, start);
    let end = keys.end;
    let stops = char_at(t, end).is_none_or(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | ',' | ';' | ')' | ']' | '}' | '&'));
    (stops && end - start >= 16 && keys.digit.is_some_and(|digit| digit >= start) && keys.letter.is_some_and(|letter| letter >= start)).then_some(end)
}

/// The last characters of each kind in a run of key characters.
#[derive(Default)]
struct KeyRun {
    start: usize,
    end: usize,
    trimmed_end: usize,
    digit: Option<usize>,
    letter: Option<usize>,
}

impl KeyRun {
    fn read(&mut self, t: &str, start: usize) {
        if (self.start..self.end).contains(&start) {
            return;
        }
        *self = Self { start, end: start, trimmed_end: start, ..Self::default() };
        for (i, c) in rest(t, start).char_indices().take_while(|&(_, c)| in_key(c)) {
            let at = start + i;
            self.end = at + c.len_utf8();
            if !matches!(c, '.' | '-') {
                self.trimmed_end = self.end;
            }
            if c.is_ascii_digit() {
                self.digit = Some(at);
            } else if c.is_ascii_alphabetic() {
                self.letter = Some(at);
            }
        }
    }
}
