//! Web, e-mail and network addresses.

use std::net::Ipv6Addr;
use std::ops::Range;

use super::scan::{before, char_at, char_before, next, part, rest, run};
use super::{Masks, is_mark, mark_end};
use crate::text::{Edit, ReportText};

/// Endings of the names that a home or office network gives its computers.
const LOCAL_ENDINGS: &[&str] = &[".local", ".lan", ".internal", ".localdomain", ".home.arpa", ".corp"];

/// Web addresses: the host stays when it is a known one. Sign-in parts, path and query always go.
pub(super) fn urls(masks: &Masks, text: &ReportText) -> Vec<Edit> {
    let t = text.as_str();
    let mut edits = Vec::new();
    let mut at = 0;
    while at < t.len() {
        let Some((start, authority)) = next_url(t, at) else { break };
        let end = url_end(t, authority);
        at = end.max(authority);
        if let Some(with) = masked_url(masks, part(t, start, authority), part(t, authority, end)) {
            edits.push(Edit::new(start..end, with));
        }
    }
    edits
}

/// Where the next web address starts, and where its host does. Data addresses count, `file:` addresses are paths.
fn next_url(t: &str, from: usize) -> Option<(usize, usize)> {
    // Where the word before `at` starts, which is the scheme when `://` follows.
    let mut word = from;
    let mut no_comma_before = from;
    for (i, c) in rest(t, from).char_indices() {
        let at = from + i;
        if rest(t, at).starts_with("://") {
            let scheme = part(t, word, at);
            if !scheme.is_empty() && !scheme.eq_ignore_ascii_case("file") {
                return Some((word, at + "://".len()));
            }
        } else if at == word && starts_word(t, at, "www.") {
            return Some((at, at));
        } else if at == word && at >= no_comma_before && starts_word(t, at, "data:") {
            let content = at + "data:".len();
            let typed = rest(t, content).starts_with(|c: char| c.is_ascii_alphabetic());
            if typed {
                let end = url_end(t, content);
                if part(t, content, end).contains(',') {
                    return Some((at, content));
                }
                no_comma_before = end;
            }
        }
        if !(c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) {
            word = at + c.len_utf8();
        }
    }
    None
}

/// Whether `word` starts at `at`, in any case and not inside another word.
fn starts_word(t: &str, at: usize, word: &str) -> bool {
    t.get(at..at + word.len()).is_some_and(|w| w.eq_ignore_ascii_case(word))
        && !char_before(t, at).is_some_and(|c| c.is_alphanumeric() || matches!(c, '/' | '.' | '-' | '_' | '@'))
}

/// Where the address that goes on at `at` ends, without the punctuation of the sentence around it.
fn url_end(t: &str, at: usize) -> usize {
    let mut depth = 0i32;
    let mut end = at;
    for (i, c) in rest(t, at).char_indices() {
        if at + i < end {
            continue;
        }
        // A key or a word that was hidden before is a part of the address.
        if let Some(mark) = mark_end(t, at + i) {
            end = mark;
            continue;
        }
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' if depth == 0 => break,
            ')' | ']' => depth -= 1,
            '"' | '<' | '>' | '`' | '\u{201c}' | '\u{201d}' => break,
            c if c.is_whitespace() || c.is_control() => break,
            _ => {}
        }
        end = at + i + c.len_utf8();
    }
    at + part(t, at, end).trim_end_matches(['.', ',', ';', ':', '!', '?', '\'']).len()
}

/// What the address becomes, or nothing when it has nothing to hide.
fn masked_url(masks: &Masks, scheme: &str, address: &str) -> Option<String> {
    if scheme.eq_ignore_ascii_case("data:") {
        return Some("data:<data>".to_owned());
    }
    let host_end = address.find(['/', '?', '#', '\\']).unwrap_or(address.len());
    let authority = before(address, host_end);
    let after = rest(address, host_end);
    let masked = matches!(after, "" | "/" | "/\u{2026}");
    if authority.is_empty() || (is_mark(authority) && masked) {
        return None;
    }
    let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    let name = if host.starts_with('[') { host } else { host.split(':').next().unwrap_or(host) };
    let name = name.to_ascii_lowercase();
    let known = masks.hosts.contains(&name);
    if known && authority == host && masked {
        return None;
    }
    let shown = if known { name.as_str() } else { "<host>" };
    let more = if matches!(after, "" | "/") { "" } else { "/\u{2026}" };
    Some(format!("{scheme}{shown}{more}"))
}

/// E-mail addresses, network addresses and names of computers on a local network.
pub(super) fn addresses(text: &ReportText) -> Vec<Edit> {
    let t = text.as_str();
    let mut edits = Vec::new();
    let mut at = 0;
    while let Some(c) = char_at(t, at) {
        if let Some(mask) = text.mask_around(at) {
            at = mask.end;
            continue;
        }
        if !in_address(c) {
            at = next(t, at);
            continue;
        }
        let end = run(t, at, in_address);
        let token = part(t, at, end);
        if let Some((range, with)) = address_in(token, before(t, at)) {
            edits.push(Edit::new(at + range.start..at + range.end, with));
        }
        at = end;
    }
    edits
}

fn in_address(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | '+' | '@' | ':' | '%' | '*')
}

fn address_in(token: &str, before: &str) -> Option<(Range<usize>, &'static str)> {
    let start = token.len() - token.trim_start_matches(['.', '-', ':', '+', '*', '%']).len();
    let end = token.trim_end_matches(['.', '-', ':', '_', '+', '*', '%']).len();
    if let Some(range) = email(token, start, end) {
        return Some((range, "<email>"));
    }
    // An IPv6 address can start or end with two colons.
    if let Some(range) = v6(token) {
        return Some((range, "<address>"));
    }
    let core = token.get(start..end)?;
    // `host:445`, `address=...` was cut before the sign, and `label:10.0.0.1`.
    let mut at = start;
    for piece in core.split(':') {
        if v4(piece, before, at == start) || local_name(piece) {
            return Some((at..at + piece.len(), "<address>"));
        }
        at += piece.len() + 1;
    }
    mac(core).then_some((start..end, "<address>"))
}

fn email(token: &str, start: usize, end: usize) -> Option<Range<usize>> {
    let sign = token.find('@')?;
    let from = before(token, sign).rfind(':').map_or(start, |i| i + 1);
    let domain = token.get(sign + 1..end)?;
    let domain = domain.split(':').next().unwrap_or(domain);
    let (site, top) = domain.rsplit_once('.')?;
    // `icon@2x.png` is a file.
    let scale = site.strip_suffix(['x', 'X']).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit() || b == b'.'));
    let real = from < sign && !site.is_empty() && !scale && top.chars().count() >= 2 && top.chars().all(char::is_alphabetic);
    real.then_some(from..sign + 1 + domain.len())
}

fn v4(piece: &str, before: &str, first: bool) -> bool {
    let parts: Vec<&str> = piece.split('.').collect();
    let number = |p: &&str| (1..=3).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u8>().is_ok();
    if parts.len() != 4 || !parts.iter().all(number) || matches!(piece, "127.0.0.1" | "0.0.0.0") {
        return false;
    }
    !(first && follows_version_word(before))
}

/// Whether the words just before a number say that it is a version.
fn follows_version_word(before: &str) -> bool {
    let is = |word: &str, list: &[&str]| list.iter().any(|known| word.eq_ignore_ascii_case(known));
    let (head, last) = previous_word(before);
    let named = |w: &str| is(w, &["version", "driver", "build", "release", "v", "ver", "runtime", "sdk"]);
    // `driver version 1.2.3.4` and `driver Example 1.2.3.4`, but not `driver at 10.0.0.5`.
    named(last) || !is(last, &["address", "at", "for", "from", "host", "ip", "on", "server", "to", "via"]) && named(previous_word(head).1)
}

fn previous_word(text: &str) -> (&str, &str) {
    let text = text.trim_end_matches(|c: char| c != '\n' && !c.is_alphanumeric());
    let head = text.trim_end_matches(char::is_alphanumeric);
    (head, rest(text, head.len()))
}

fn v6(token: &str) -> Option<Range<usize>> {
    let token = token.split('%').next().unwrap_or(token);
    let core = if token.ends_with("::") { token } else { token.trim_end_matches([':', '.']) };
    let address: Ipv6Addr = core.parse().ok()?;
    let local = address.is_loopback() || address.is_unspecified();
    // `f32::add` in a backtrace reads as an address too.
    let groups = core.split(':').filter(|g| !g.is_empty()).count();
    let long = core.split(':').any(|g| g.len() == 4 && g.bytes().any(|b| b.is_ascii_digit()));
    (!local && (long || groups > 2)).then_some(0..core.len())
}

fn mac(core: &str) -> bool {
    [':', '-'].iter().any(|sign| {
        let parts: Vec<&str> = core.split(*sign).collect();
        parts.len() == 6 && parts.iter().all(|p| p.len() == 2 && p.bytes().all(|b| b.is_ascii_hexdigit()))
    })
}

fn local_name(piece: &str) -> bool {
    let lower = piece.to_ascii_lowercase();
    LOCAL_ENDINGS.iter().any(|ending| lower.strip_suffix(ending).is_some_and(|name| !name.is_empty() && !name.ends_with('.')))
}
