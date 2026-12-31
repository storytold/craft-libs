//! Web, e-mail and network addresses.

use std::net::Ipv6Addr;
use std::ops::Range;

use unicode_normalization::char::is_combining_mark;

use super::path::closing_quote;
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
        // The mark that makes a picture of the sign before it is no part of an address after it.
        if !in_address(c) || joins_letter(c) {
            at = next(t, at);
            continue;
        }
        let end = run(t, at, in_address);
        let known = edits.len();
        token_addresses(t, at..end, &mut edits);
        // `ann@[10.0.0.5]` goes on after the word.
        let found_end = edits.last().map_or(end, |edit| edit.range.end.max(end));
        addresses_beside_joiners(t, at..end, known, &mut edits);
        at = found_end;
    }
    edits
}

/// Hides the addresses of a word that an accent or a joiner divides, as after the picture of a key with a digit. `known`: how
/// many of `edits` come before the word.
fn addresses_beside_joiners(t: &str, word: Range<usize>, known: usize, edits: &mut Vec<Edit>) {
    let text = part(t, word.start, word.end);
    if !text.contains(joins_letter) {
        return;
    }
    let found = edits.split_off(known);
    let mut more = Vec::new();
    let mut at = word.start;
    for piece in text.split(joins_letter) {
        let place = at..at + piece.len();
        at = next(t, place.end);
        let hidden = found.get(found.partition_point(|edit| edit.range.end <= place.start));
        if hidden.is_none_or(|edit| edit.range.start >= place.end) {
            token_addresses(t, place, &mut more);
        }
    }
    more.extend(found);
    more.sort_by_key(|edit| edit.range.start);
    edits.extend(more);
}

/// Signs at the ends of a word that are no part of an address in it.
const SIGNS: [char; 6] = ['.', '-', '_', '+', '*', '%'];

/// Hides every address in a run of address characters. One can start at each colon, as in `label:10.0.0.1` and
/// `nas.local:10.0.0.2`.
fn token_addresses(t: &str, token: Range<usize>, edits: &mut Vec<Edit>) {
    let mut at = token.start;
    let mut first = true;
    while at < token.end {
        let mut end = at;
        let hidden_to = edits.last().map_or(0, |edit| edit.range.end);
        if let Some((range, with)) = address_at(t, at..token.end, first, hidden_to) {
            end = range.end;
            edits.push(Edit::new(range, with));
        }
        let piece_end = part(t, end, token.end).find(':').map_or(token.end, |i| end + i);
        first &= part(t, at, piece_end).trim_matches(SIGNS).is_empty();
        at = piece_end + 1;
    }
}

fn in_address(c: char) -> bool {
    c.is_alphanumeric() || joins_letter(c) || matches!(c, '.' | '-' | '_' | '+' | '@' | ':' | '%' | '*')
}

/// Whether a character belongs to the letter before it in a name: an accent or a vowel sign of its own, or a joiner.
fn joins_letter(c: char) -> bool {
    is_combining_mark(c) || matches!(c, '\u{200c}' | '\u{200d}')
}

/// The address at the start of `token`, whose first part ends at a colon. `first`: nothing stands before it in its word.
/// `hidden_to`: where the address before it ends.
fn address_at(t: &str, token: Range<usize>, first: bool, hidden_to: usize) -> Option<(Range<usize>, &'static str)> {
    let piece = part(t, token.start, token.end).split(':').next().unwrap_or_default();
    let end = token.start + piece.trim_end_matches(SIGNS).len();
    let start = token.start + (piece.len() - piece.trim_start_matches(['.', '-', '+', '*', '%']).len());
    let core = part(t, start, end);
    if let Some(end) = email_end(t, start..end, token.end) {
        return Some((start..end, "<email>"));
    }
    // An IPv6 address can start or end with two colons. The longer of the two is meant: `aa:bb:cc:dd:ee:ff:1:2` has eight groups,
    // and the first eight pairs of a longer row read as an address too.
    if let Some(end) = mac_end(t, start..token.end).max(v6_end(t, token.clone())) {
        return Some((start..end, "<address>"));
    }
    let version = || first && follows_version_word(before(t, start), hidden_to);
    let plain = before_joiner(core);
    if (is_v4(plain) && !version()) || local_name(plain) {
        return Some((start..start + plain.len(), "<address>"));
    }
    local_name(core).then_some((start..end, "<address>"))
}

/// The part of `core` before an accent or a joiner, which no number has.
fn before_joiner(core: &str) -> &str {
    core.split(joins_letter).next().unwrap_or_default().trim_end_matches(SIGNS)
}

/// Where the e-mail address ends whose part up to the first colon is `piece`. Its host can be a number, as in `ann@10.0.0.5`,
/// `ann@[10.0.0.5]` and `ann@fe80::1c2b:3d4e`. `token_end`: where the characters of addresses end.
fn email_end(t: &str, piece: Range<usize>, token_end: usize) -> Option<usize> {
    let text = part(t, piece.start, piece.end);
    if is_email(text) {
        return Some(piece.end);
    }
    let (person, host) = text.split_once('@').filter(|(person, _)| !person.is_empty())?;
    let host_at = piece.start + person.len() + 1;
    if is_four_numbers(before_joiner(host)) {
        return Some(host_at + before_joiner(host).len());
    }
    if host.is_empty()
        && let Some(literal) = rest(t, host_at).strip_prefix('[')
    {
        let inside = before(literal, run(literal, 0, |c| c.is_ascii_alphanumeric() || matches!(c, ':' | '.')));
        if !rest(literal, inside.len()).starts_with(']') {
            return None;
        }
        let v6 = inside.get(..5).filter(|tag| tag.eq_ignore_ascii_case("IPv6:")).map_or(inside, |tag| rest(inside, tag.len()));
        return (is_four_numbers(inside) || v6.parse::<Ipv6Addr>().is_ok()).then(|| host_at + inside.len() + "[]".len());
    }
    v6_end(t, host_at..token_end)
}

/// Whether the last label of a host can be a top-level domain: letters of any script, or their form in ASCII such as `xn--p1ai`
/// (<https://www.rfc-editor.org/rfc/rfc5890>).
fn is_top_level(label: &str) -> bool {
    let ascii_form = |label: &str| !label.is_empty() && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let encoded = label.get(..4).is_some_and(|start| start.eq_ignore_ascii_case("xn--")) && ascii_form(rest(label, 4).trim_end_matches(joins_letter));
    let letters = label.starts_with(char::is_alphabetic) && label.chars().all(|c| c.is_alphabetic() || joins_letter(c));
    encoded || (letters && label.chars().count() >= 2)
}

fn is_email(piece: &str) -> bool {
    let Some((person, domain)) = piece.split_once('@') else { return false };
    let Some((site, top)) = domain.rsplit_once('.') else { return false };
    // `icon@2x.png` is a file.
    let scale = site.strip_suffix(['x', 'X']).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit() || b == b'.'));
    !person.is_empty() && !site.is_empty() && !scale && is_top_level(top)
}

/// Whether this is an IPv4 address of another computer. A version with four numbers reads the same.
fn is_v4(piece: &str) -> bool {
    is_four_numbers(piece) && !matches!(piece, "127.0.0.1" | "0.0.0.0")
}

fn is_four_numbers(piece: &str) -> bool {
    let parts: Vec<&str> = piece.split('.').collect();
    let number = |p: &&str| (1..=3).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u8>().is_ok();
    parts.len() == 4 && parts.iter().all(number)
}

/// Words and marks after which a number is an address, even with a version word before them.
const NO_VERSION_AFTER: &[&str] = &["address", "at", "for", "from", "host", "ip", "on", "server", "to", "via", "<address>", "<email>", "<host>"];

/// Whether the words just before a number say that it is a version. Words before `hidden_to` that belong to an address say
/// nothing, because they are gone from the masked text: `build.local 10.0.0.5` has two addresses.
fn follows_version_word(before: &str, hidden_to: usize) -> bool {
    let is = |word: &str, list: &[&str]| list.iter().any(|known| word.eq_ignore_ascii_case(known));
    let named = |w: &str| is(w, &["version", "driver", "build", "release", "v", "ver", "runtime", "sdk"]);
    let (head, last) = previous_word(before);
    if head.len() < hidden_to {
        return false;
    }
    let (start, earlier) = previous_word(head);
    // `driver version 1.2.3.4` and `driver Example 1.2.3.4`, but not `driver at 10.0.0.5`.
    named(last) || !is(last, NO_VERSION_AFTER) && start.len() >= hidden_to && named(earlier)
}

/// The last word of `text` and the text before it. A mark is a word of its own, so that `<address>` is not the word `address`,
/// and the word before `~` or a hidden name in quotes is not the last one.
fn previous_word(text: &str) -> (&str, &str) {
    let word = text.trim_end_matches(|c: char| c != '\n' && !c.is_alphanumeric());
    // A mask writes `~` alone and the ellipsis after a quote or a slash. `to\u{2026}` and `to \u{2026}` are the text's own, and
    // `~10.0.0.5` is a sign before a number.
    let is_sign = |at: usize| match (char_before(text, at), char_at(text, at)) {
        (previous, Some('~')) => next(text, at) < text.len() && !previous.is_some_and(char::is_alphanumeric),
        (previous, Some('\u{2026}')) => previous.is_some_and(|c| c == '/' || closing_quote(c).is_some()),
        _ => false,
    };
    let sign = rest(text, word.len()).char_indices().rev().map(|(i, _)| word.len() + i).find(|&at| is_sign(at));
    if let Some(at) = sign {
        return (before(text, at), part(text, at, next(text, at)));
    }
    let head = word.trim_end_matches(char::is_alphanumeric);
    if let Some(start) = head.strip_suffix('<')
        && let Some(end) = mark_end(text, start.len()).filter(|&end| end == word.len() + 1)
    {
        return (start, part(text, start.len(), end));
    }
    (head, rest(word, head.len()))
}

/// Words before a network address. After one of them, `fade::cafe` is an address and no name in Rust code.
const NETWORK_WORDS: &[&str] = &["addr", "address", "dns", "from", "gateway", "host", "ip", "ipv6", "peer", "server", "to", "via"];

/// More characters than an IPv6 address has, with room for the punctuation after it.
const V6_CHARS: usize = 64;

/// Where the IPv6 address ends that starts with `token`. It ends with the token, at the `%` of a zone or at a colon.
fn v6_end(t: &str, token: Range<usize>) -> Option<usize> {
    let from = part(t, token.start, token.end);
    let digits = from.bytes().take(V6_CHARS).take_while(|&b| b.is_ascii_hexdigit() || matches!(b, b':' | b'.')).count();
    let whole = char_at(from, digits).is_none_or(|c| c == '%' || joins_letter(c));
    let mut end = if whole { digits } else { before(from, digits).rfind(':')? };
    loop {
        let text = before(from, end);
        let core = if text.ends_with("::") { text } else { text.trim_end_matches([':', '.']) };
        // `core::f32::add::x` has no address before its last name.
        if !rest(from, core.len()).starts_with("::") && is_v6(core, before(t, token.start)) {
            return Some(token.start + core.len());
        }
        end = text.rfind(':')?;
    }
}

fn is_v6(core: &str, before: &str) -> bool {
    let Ok(address) = core.parse::<Ipv6Addr>() else { return false };
    if address.is_loopback() || address.is_unspecified() {
        return false;
    }
    let groups = core.split(':').filter(|g| !g.is_empty()).count();
    let long = core.split(':').any(|g| g.len() == 4 && g.bytes().any(|b| b.is_ascii_digit()));
    // `fd12::1` is an address of a private network and `ff02::1` one of a group. No name in Rust code reads like that.
    let [first, ..] = address.segments();
    let reserved = first & 0xfe00 == 0xfc00 || first & 0xff00 == 0xff00;
    // `f32::add` in a backtrace reads as an address too.
    let number_type = ["f16::", "f32::", "f64::"].iter().any(|name| core.starts_with(name));
    let named = || NETWORK_WORDS.iter().any(|word| previous_word(before).1.eq_ignore_ascii_case(word));
    long || groups > 2 || reserved || (!number_type && named())
}

/// Where the hardware address ends that starts with `token`: at least six pairs of digits between colons, or six between hyphens.
fn mac_end(t: &str, token: Range<usize>) -> Option<usize> {
    let pair = |text: &str| text.len() == 2 && text.bytes().all(|b| b.is_ascii_hexdigit());
    let mut pieces = part(t, token.start, token.end).split(':').map(|piece| (piece, before_joiner(piece))).peekable();
    if let Some((_, core)) = pieces.peek()
        && core.split('-').count() == 6
        && core.split('-').all(pair)
    {
        return Some(token.start + core.len());
    }
    let mut end = token.start;
    let mut pairs = 0;
    for (piece, core) in pieces {
        if !pair(core) {
            break;
        }
        end += usize::from(pairs > 0) + core.len();
        pairs += 1;
        if core.len() < piece.len() {
            break;
        }
    }
    (pairs >= 6).then_some(end)
}

fn local_name(piece: &str) -> bool {
    let lower = piece.to_ascii_lowercase();
    LOCAL_ENDINGS.iter().any(|ending| lower.strip_suffix(ending).is_some_and(|name| !name.is_empty() && !name.ends_with('.')))
}
