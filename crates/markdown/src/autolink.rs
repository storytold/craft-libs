//! GitHub's extended autolinks: `www.`, `http://`, `https://` and `ftp://` addresses and email
//! addresses written in running text, without angle brackets.

/// An address found in the text: where it ends and the link target it stands for.
pub(super) struct Found {
    pub end: usize,
    pub dest: String,
}

/// An email address found around an `@`: where it starts and ends, and its link target.
pub(super) struct FoundEmail {
    pub start: usize,
    pub end: usize,
    pub dest: String,
}

fn is_domain_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'-' || c == b'_'
}

/// Whether an address may start after `prev`: at the start of the text, after white space, or
/// after one of `*`, `_`, `~` and `(`.
pub(super) fn starts_after(prev: Option<char>) -> bool {
    prev.is_none_or(|c| c.is_whitespace() || matches!(c, '*' | '_' | '~' | '('))
}

/// An address that starts at byte `at` with `www.` or a scheme. The caller has checked
/// [`starts_after`].
pub(super) fn url_at(s: &str, at: usize) -> Option<Found> {
    let rest = s.get(at..)?;
    let head = rest.as_bytes().get(..8.min(rest.len()))?.to_ascii_lowercase();
    let (prefix, scheme) = if head.starts_with(b"www.") {
        (4, false)
    } else if head.starts_with(b"https://") {
        (8, true)
    } else if head.starts_with(b"http://") {
        (7, true)
    } else if head.starts_with(b"ftp://") {
        (6, true)
    } else {
        return None;
    };
    // The domain: segments of letters, digits, `_` and `-` between periods.
    let after = rest.get(prefix..)?;
    let run = after.bytes().take_while(|c| is_domain_byte(*c) || *c == b'.').count();
    let domain = after.get(..run)?.trim_end_matches('.');
    if domain.is_empty() || domain.starts_with('.') || domain.contains("..") {
        return None;
    }
    // At least one period (the one after `www` counts), and no `_` in the last two segments.
    if scheme && !domain.contains('.') {
        return None;
    }
    let last_two_clean = if scheme {
        domain.rsplit('.').take(2).all(|g| !g.contains('_'))
    } else {
        domain.rsplit('.').chain(["www"]).take(2).all(|g| !g.contains('_'))
    };
    if !last_two_clean {
        return None;
    }
    // The rest runs to white space or `<`, less trailing punctuation.
    let tail = after.get(run..)?;
    let stop = tail.find(|c: char| c.is_whitespace() || c == '<').unwrap_or(tail.len());
    let end = trim_end(rest.get(..prefix + run + stop)?, prefix + domain.len());
    let text = rest.get(..end)?;
    let dest = if scheme { text.to_string() } else { format!("http://{text}") };
    Some(Found { end: at + end, dest })
}

/// The length of `text` without the trailing punctuation that is not part of an address, never
/// cutting into its first `keep` bytes (prefix and domain).
fn trim_end(text: &str, keep: usize) -> usize {
    let mut end = text.len();
    while end > keep {
        let Some(last) = text.get(..end).and_then(|t| t.chars().next_back()) else { break };
        if matches!(last, '?' | '!' | '.' | ',' | ':' | '*' | '_' | '~' | '\'' | '"') {
            end -= last.len_utf8();
        } else if last == ')' {
            let all = text.get(..end).unwrap_or("");
            if all.matches(')').count() <= all.matches('(').count() {
                break;
            }
            end -= 1;
        } else if last == ';' {
            // A trailing `&name;` is a character reference, not part of the address.
            let before = text.get(..end - 1).unwrap_or("");
            let name = before.len() - before.trim_end_matches(|c: char| c.is_ascii_alphanumeric()).len();
            match before.len().checked_sub(name + 1) {
                Some(amp) if name > 0 && before.as_bytes().get(amp) == Some(&b'&') && amp >= keep => end = amp,
                _ => break,
            }
        } else {
            break;
        }
    }
    end
}

/// The address the byte at `at` begins or, for an `@`, sits inside; `floor` is where the text
/// that may hold the start of an email address begins.
pub(super) fn find(s: &str, at: usize, floor: usize) -> Option<FoundEmail> {
    if s.as_bytes().get(at) == Some(&b'@') {
        return email_at(s, at, floor);
    }
    if !starts_after(s.get(..at).and_then(|r| r.chars().next_back())) {
        return None;
    }
    url_at(s, at).map(|f| FoundEmail { start: at, end: f.end, dest: f.dest })
}

/// An email address around the `@` at byte `at`; its local part does not begin before `floor`.
pub(super) fn email_at(s: &str, at: usize, floor: usize) -> Option<FoundEmail> {
    let b = s.as_bytes();
    let mut start = at;
    while start > floor && b.get(start - 1).is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'+' | b'-')) {
        start -= 1;
    }
    if start == at {
        return None;
    }
    let after = s.get(at + 1..)?;
    let run = after.bytes().take_while(|c| is_domain_byte(*c) || *c == b'.').count();
    // A final `-` or `_`, or a final period, is not part of the address.
    let domain = after.get(..run)?.trim_end_matches('.').trim_end_matches(['-', '_']);
    if !domain.contains('.') || domain.starts_with('.') || domain.contains("..") || domain.ends_with('.') {
        return None;
    }
    let end = at + 1 + domain.len();
    Some(FoundEmail { start, end, dest: format!("mailto:{}", s.get(start..end)?) })
}
