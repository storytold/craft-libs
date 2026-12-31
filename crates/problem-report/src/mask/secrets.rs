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

/// Names of authentication schemes that can stand before a credential.
const SCHEMES: &[&str] = &["basic", "bearer", "digest", "negotiate", "ntlm", "token"];

/// Schemes that make the word after them a credential even when the key alone does not say so, as in `auth: Bearer abc`.
const CLEAR_SCHEMES: &[&str] = &["basic", "bearer"];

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
    is_label(part(t, at, end)).then_some(end)
}

fn is_label(word: &str) -> bool {
    let word = word.trim_end_matches(['_', '-']);
    LABELS.iter().any(|label| matches_label(word, label))
}

/// Whether `word` ends with a word of `list`, in any case.
fn ends_with(word: &str, list: &[&str]) -> bool {
    list.iter().any(|known| {
        let head = word.len().checked_sub(known.len());
        head.and_then(|i| word.get(i..)).is_some_and(|end| end.eq_ignore_ascii_case(known))
    })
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
    let private = label.is_some() || ends_with(word, PRIVATE);
    if !private && !ends_with(word, MAYBE_PRIVATE) {
        return None;
    }
    let key_end = run(t, end, |c| matches!(c, '"' | '\'' | '`' | '\\' | ']'));
    let separator = run(t, key_end, is_space);
    let sign = char_at(t, separator).filter(|c| matches!(c, '=' | ':'));
    let after_sign = if sign.is_some() { next(t, separator) } else { key_end };
    let start = run(t, after_sign, is_space);
    // No value stands before the next key, as in `password= api_key = 7`.
    if sign == Some('=') && separator == key_end && start > after_sign && starts_secret(t, start) {
        return None;
    }
    let quote_at = run(t, start, |c| c == '\\');
    let quote = char_at(t, quote_at).and_then(closing_quote).map(|close| (close, escape_level(t, quote_at)));
    let start = if quote.is_some() { next(t, quote_at) } else { start };
    let whole_line = word.eq_ignore_ascii_case("authorization") || word.eq_ignore_ascii_case("cookie");
    let value = match sign {
        Some(_) if private && (whole_line || has_digest_fields(t, start)) => Value::Line,
        Some(sign) if private && (sign == ':' || ends_with(word, &["passphrase"])) => Value::Words,
        Some(_) if private || after_scheme(t, start, CLEAR_SCHEMES).is_some() => Value::Word,
        _ => Value::Random,
    };
    value_end(t, start, value, quote, keys, quotes).map(|end| (start, end))
}

/// How much text after a key is its value when no quotes hold it.
#[derive(Clone, Copy)]
enum Value {
    /// Everything to the end of the line.
    Line,
    /// Every word up to the next field.
    Words,
    /// One word, and the credential after the name of an authentication scheme.
    Word,
    /// One word that looks random. Anything else is no secret.
    Random,
}

fn value_end(t: &str, start: usize, value: Value, quote: Option<(char, u32)>, keys: &mut KeyRun, quotes: &mut QuoteEnds) -> Option<usize> {
    let random = if matches!(value, Value::Random) { Some(random_end(t, start, keys)?) } else { None };
    let closing = quote.map(|(quote, level)| quotes.find(t, start, quote, level));
    let whole_line = quote.is_some() || matches!(value, Value::Line);
    let end = match closing {
        Some(Ok(closing)) => closing.text_end,
        // The value was hidden before, and what follows it is not a part of it.
        _ if is_hidden(t, start, whole_line) => return None,
        Some(Err(_)) => before_key_block(t, start, line_end(t, start)),
        None => {
            let end = random.unwrap_or_else(|| match value {
                Value::Line => trimmed_line_end(t, start),
                Value::Words => words_end(t, start),
                Value::Word | Value::Random => word_or_credential_end(t, start, quotes),
            });
            before_key_block(t, start, end)
        }
    };
    (end > start && !is_mark(part(t, start, end))).then_some(end)
}

/// Where a value ends, before a private key that starts in it. The key goes on in the next lines and is hidden as a block.
fn before_key_block(t: &str, start: usize, end: usize) -> usize {
    // The value can end inside the first words of the block.
    let mut blocks = part(t, start, end).match_indices("-----BEGIN").map(|(i, _)| start + i);
    let block = blocks.find(|&at| rest(t, at).starts_with("-----BEGIN "));
    block.map_or(end, |at| start + part(t, start, at).trim_end().len())
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t')
}

fn trimmed_line_end(t: &str, start: usize) -> usize {
    start + part(t, start, line_end(t, start)).trim_end().len()
}

/// Whether the value was hidden before: its mark stands at `start`, and nothing that a mask would have hidden follows it. A
/// value that is a `whole_line` can have a private key after it, which has a mark of its own.
fn is_hidden(t: &str, start: usize, whole_line: bool) -> bool {
    let Some(after) = rest(t, start).strip_prefix("<secret>") else { return false };
    if whole_line {
        return part(t, start, line_end(t, start)).replace("<secret>", "").trim().is_empty();
    }
    let at = run(t, t.len() - after.len(), |c| c == '\\');
    match char_at(t, at) {
        Some(c) if is_quote(c) => ends_value(t, at),
        Some(c) => c.is_whitespace() || c == '&' || rest(t, at).starts_with("<secret>"),
        None => true,
    }
}

/// Where a value of several words ends: at the next field, at the quote around the whole field, or with the line.
fn words_end(t: &str, start: usize) -> usize {
    let mut open = None;
    let mut starts_word = false;
    for (i, c) in rest(t, start).char_indices().take_while(|&(_, c)| c != '\n') {
        let at = start + i;
        match (open, closing_quote(c)) {
            // Words in quotes belong to the value.
            (Some(quote), _) if c == quote && ends_value(t, at) => open = None,
            (Some(_), _) => {}
            (None, _) if (starts_word || is_quote(c)) && starts_field(rest(t, at)) => return value_before(t, start, at),
            (None, None) if c == '&' && starts_field(rest(t, next(t, at))) => return value_before(t, start, at),
            (None, close @ Some(_)) if starts_word => open = close,
            // An apostrophe can end a word of the value.
            (None, Some('"' | '`')) if ends_value(t, at) => return value_before(t, start, at),
            _ => {}
        }
        // The backslashes that escape a quote belong to it.
        starts_word = c.is_whitespace() || (starts_word && c == '\\');
    }
    trimmed_line_end(t, start)
}

/// Where the word at `start` ends, or the word after it when the first one names an authentication scheme.
fn word_or_credential_end(t: &str, start: usize, quotes: &mut QuoteEnds) -> usize {
    let Some(credential) = after_scheme(t, start, SCHEMES) else { return word_end(t, start) };
    if starts_field(rest(t, credential)) || starts_secret(t, credential) {
        return word_end(t, start);
    }
    let quote_at = run(t, credential, |c| c == '\\');
    let Some(close) = char_at(t, quote_at).and_then(closing_quote) else { return word_end(t, credential) };
    let closing = quotes.find(t, next(t, quote_at), close, escape_level(t, quote_at));
    closing.map_or_else(|_| trimmed_line_end(t, start), |closing| next(t, closing.quote))
}

/// Whether the key at `at` names a secret and has a sign after it, also with spaces between them.
fn starts_secret(t: &str, at: usize) -> bool {
    let end = run(t, at, |c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'));
    let word = part(t, at, end);
    let sign = char_at(t, run(t, end, is_space));
    matches!(sign, Some('=' | ':')) && (is_label(word) || ends_with(word, PRIVATE))
}

fn word_end(t: &str, start: usize) -> usize {
    let ends = |at: usize, c: char| c.is_whitespace() || c == '&' || (is_quote(c) && ends_value(t, at));
    let end = rest(t, start).char_indices().map(|(i, c)| (start + i, c)).find(|&(at, c)| ends(at, c));
    match end {
        Some((at, c)) if is_quote(c) => value_before(t, start, at),
        Some((at, _)) => at,
        None => t.len(),
    }
}

fn is_quote(c: char) -> bool {
    matches!(c, '"' | '\'' | '`')
}

/// Whether the quote at `at` can close the text around a value. In `it's` and `p"@ss` it is a character of the value.
fn ends_value(t: &str, at: usize) -> bool {
    let after = char_at(t, next(t, at));
    after.is_none_or(|c| c.is_whitespace() || is_quote(c) || matches!(c, ',' | ';' | ':' | '.' | '!' | '?' | ')' | ']' | '}' | '>' | '&' | '\\'))
        || starts_field(rest(t, at))
}

/// Where the value before `at` ends, without spaces and without the backslashes that escape a quote at `at`.
fn value_before(t: &str, start: usize, at: usize) -> usize {
    start + part(t, start, at).trim_end_matches('\\').trim_end().len()
}

/// Where the credential starts when one of `schemes` stands before it, as in `Bearer abc`.
fn after_scheme(t: &str, start: usize, schemes: &[&str]) -> Option<usize> {
    let end = run(t, start, |c| c.is_ascii_alphanumeric());
    let scheme = part(t, start, end);
    let credential = run(t, end, is_space);
    let follows = credential > end && char_at(t, credential).is_some_and(|c| !c.is_whitespace());
    (follows && schemes.iter().any(|known| scheme.eq_ignore_ascii_case(known))).then_some(credential)
}

/// Whether the value is a Digest credential, which has fields of its own: `Digest username="ann", response="0f"`.
fn has_digest_fields(t: &str, start: usize) -> bool {
    after_scheme(t, start, &["digest"]).is_some_and(|fields| starts_field(rest(t, fields)))
}

/// Whether `text` starts with the key and the sign of a field, as in `mode=debug`, `mode: debug` and `"mode":"debug"`. The `=`
/// at the end of encoded data is no such sign.
fn starts_field(text: &str) -> bool {
    let quote = char_at(text, 0).filter(|&c| is_quote(c));
    let key = usize::from(quote.is_some());
    let end = run(text, key, |c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    if !rest(text, key).starts_with(|c: char| c.is_ascii_alphabetic()) {
        return false;
    }
    let after = rest(text, end);
    if let Some(quote) = quote {
        let sign = after.trim_start_matches('\\').strip_prefix(quote).map(|after| after.trim_start_matches(is_space));
        return sign.is_some_and(|sign| sign.starts_with(':'));
    }
    let mut signs = after.chars();
    match (signs.next(), signs.next()) {
        (Some('='), Some(c)) => c != '=' && !c.is_whitespace(),
        (Some(':'), Some(c)) => c.is_whitespace(),
        _ => false,
    }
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
