#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
//! The bottom layer of reading and writing HTML, shared by everything that reads a page, a
//! mail body or a clipboard fragment.
//!
//! - [`Lexer`] is a tolerant tokenizer: text, start tags and end tags, borrowed from the input.
//!   It reads anything: a `<` that starts no tag is text, a tag or comment that never ends runs
//!   to the end of the input. [`Options`] names the elements to drop whole (`script`), the
//!   elements whose content is text (`textarea`), and the caps ([`Limits`]).
//! - [`unescape`], [`unescape_attr`] and [`decode_entity`] decode character references;
//!   [`escape`] and [`escape_dq`] write them.
//! - [`declared_charset`] finds the character set a page names in its first bytes.
//!
//! There is no tree builder, no CSS and no rendering here: what the tags mean is the caller's.
//!
//! Input is hostile. Nothing here panics on any string, and the work is linear in the input.
//!
//! ```
//! use craft_html::{Lexer, Options, Token, unescape};
//!
//! let opts = Options { drop: &["script"], ..Options::default() };
//! let mut text = String::new();
//! let mut links = Vec::new();
//! for token in Lexer::with(r#"Tom &amp; <a href="?a=1&amp;b=2">Jerry</a><script>x<y</script>"#, opts) {
//!     match token {
//!         Token::Text(t) => text.push_str(&unescape(t)),
//!         Token::Start(tag) if tag.name == "a" => links.extend(tag.attr("href")),
//!         _ => {}
//!     }
//! }
//! assert_eq!((text.as_str(), links.as_slice()), ("Tom & Jerry", &["?a=1&b=2".to_string()][..]));
//! ```

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeExamples;

#[cfg(feature = "flow")]
pub mod doc;
mod entity;
mod lex;
#[cfg(feature = "mhtml")]
pub mod mhtml;
#[cfg(feature = "standalone")]
pub mod standalone;

pub use entity::{decode_entity, escape, escape_dq, reference, unescape, unescape_attr};
pub use lex::{Lexer, Limits, Options, Tag, Token};

/// How many bytes of a page [`declared_charset`] looks at.
pub const CHARSET_SNIFF_BYTES: usize = 2048;

/// The character set a page names in its first [`CHARSET_SNIFF_BYTES`] bytes: a
/// `<meta charset=…>`, a `content="text/html; charset=…"`, or an XML declaration's `encoding=…`.
/// Lower case, as written otherwise: the caller maps the label to a decoder. `None` when the
/// page names none. A byte order mark is the caller's to check first.
pub fn declared_charset(bytes: &[u8]) -> Option<String> {
    let head = String::from_utf8_lossy(bytes.get(..bytes.len().min(CHARSET_SNIFF_BYTES)).unwrap_or(bytes)).to_ascii_lowercase();
    let (i, n) = head.find("charset").map(|i| (i, 7)).or_else(|| head.find("encoding").map(|i| (i, 8)))?;
    let after = head.get(i + n..)?.trim_start().strip_prefix('=')?;
    let trimmed = after.trim_start().trim_start_matches(['"', '\'']);
    let end = trimmed.find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ';' | '>' | '/')).unwrap_or(trimmed.len());
    let label = trimmed.get(..end)?.trim();
    (!label.is_empty()).then(|| label.to_string())
}

/// The image URLs in a `srcset` attribute, following its candidate URL and descriptor syntax.
///
/// A candidate URL ends at ASCII whitespace, as that syntax says; any other space (such as
/// a non-breaking space) stays part of the URL.
pub fn srcset_urls(srcset: &str) -> impl Iterator<Item = &str> {
    let mut rest = srcset;
    std::iter::from_fn(move || {
        loop {
            if let Some(url) = srcset_step(&mut rest)? {
                return Some(url);
            }
        }
    })
}

/// One pass of [`srcset_urls`] over the unread part of a `srcset`: `None` when nothing is left,
/// `Some(None)` when the pass found no URL, and `Some(Some(url))` for the next candidate URL.
/// A pass that does not return `None` shortens `rest`.
fn srcset_step<'a>(rest: &mut &'a str) -> Option<Option<&'a str>> {
    *rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');
    if rest.is_empty() {
        return None;
    }
    let end = rest.find(|c: char| c.is_ascii_whitespace()).unwrap_or(rest.len());
    let (raw_url, tail) = rest.split_at(end);
    let url = raw_url.trim_end_matches(',');
    *rest = tail;
    if url.is_empty() {
        return Some(None);
    }
    if !raw_url.ends_with(',') {
        let descriptor_end = rest.find(',').unwrap_or(rest.len());
        *rest = if descriptor_end < rest.len() { &rest[descriptor_end + 1..] } else { "" };
    }
    Some(Some(url))
}

#[cfg(test)]
mod tests {
    use super::{declared_charset, srcset_step, srcset_urls};

    #[test]
    fn the_declared_charset_is_found_in_each_form() {
        assert_eq!(declared_charset(b"<meta charset=\"UTF-8\">").as_deref(), Some("utf-8"));
        assert_eq!(declared_charset(b"<META http-equiv=Content-Type content='text/html; charset=windows-1251'>").as_deref(), Some("windows-1251"));
        assert_eq!(declared_charset(b"<?xml version=\"1.0\" encoding = 'Shift_JIS'?>").as_deref(), Some("shift_jis"));
        assert_eq!(declared_charset(b"<meta charset=koi8-r/>").as_deref(), Some("koi8-r"));
        for none in [&b"<p>no charset here</p>"[..], b"charset", b"charset=", b"charset=''", b"", b"\xff\xfe\x00"] {
            assert_eq!(declared_charset(none), None);
        }
        // Only the head is looked at.
        let mut late = vec![b' '; super::CHARSET_SNIFF_BYTES];
        late.extend_from_slice(b"<meta charset=utf-8>");
        assert_eq!(declared_charset(&late), None);
    }

    #[test]
    fn srcset_urls_parses_candidates_descriptors_and_commas() {
        let urls = |s| srcset_urls(s).collect::<Vec<_>>();
        assert_eq!(urls("a.png 1x, b.png 2x"), vec!["a.png", "b.png"]);
        assert_eq!(urls("https://example.test/a,b.png 2x"), vec!["https://example.test/a,b.png"]);
        assert_eq!(urls("a.png, b.png"), vec!["a.png", "b.png"]);
        assert_eq!(urls(" , a.png 100w , , b.png , "), vec!["a.png", "b.png"]);
        assert_eq!(urls("a.png,,b.png"), vec!["a.png,,b.png"]);
        assert!(urls("").is_empty());
        assert!(urls("  , , \t\n ").is_empty());
    }

    #[test]
    fn srcset_urls_ends_candidates_at_ascii_whitespace() {
        // Non-breaking space is not ASCII whitespace: a candidate starting with one must advance
        // without spinning, and internal non-breaking spaces stay part of the URL. Each pass of the
        // parser must shorten the unread part, so the passes end after at most one per byte.
        let urls = |srcset: &'static str| {
            let mut rest = srcset;
            let mut found = Vec::new();
            loop {
                let before = rest.len();
                let Some(step) = srcset_step(&mut rest) else { break };
                assert!(rest.len() < before, "a pass over {srcset:?} left {rest:?} unread");
                found.extend(step);
            }
            assert_eq!(found, srcset_urls(srcset).collect::<Vec<_>>());
            found
        };
        assert_eq!(urls("a.png,\u{a0}b.png"), vec!["a.png,\u{a0}b.png"]);
        assert_eq!(urls("https://ex.test/a\u{a0}b.png"), vec!["https://ex.test/a\u{a0}b.png"]);
        assert_eq!(urls("a.png 1x,\u{a0}b.png 2x"), vec!["a.png", "\u{a0}b.png"]);
    }
}
