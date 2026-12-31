//! The address that opens a new GitHub issue with its title and text filled in.

// lightcraft: crates/ui-egui/src/bug_report.rs (`issue_with`)

use crate::mask::Masks;
use crate::report::{FinishedReport, chars, shortened};
use crate::text::ReportText;

/// Characters that the whole address has at most.
///
/// Measured on github.com on 2026-12-30 without an account: an address of 4,100 characters that were mostly escaped opened the
/// sign-in page, and one of 4,199 gave an error page.
pub const LINK_LIMIT: usize = 4_000;
/// Characters that the address of GitHub's sign-in page has at most, which holds the whole address escaped once more.
///
/// In the same measurement a sign-in address of 6,857 characters worked and one of 7,010 did not.
pub const SIGN_IN_LIMIT: usize = 6_000;
/// Characters of the summary in the address.
pub const LINK_SUMMARY_CHARS: usize = 900;
/// Characters of the first line of the description in the title.
const TITLE_CHARS: usize = 80;
const SIGN_IN: &str = "https://github.com/login?return_to=";

/// A new issue with its title and text filled in. Nothing is sent before the person's browser opens [`url`](Self::url): then
/// GitHub gets the text, before the person submits it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Issue {
    /// The issue's title.
    pub title: ReportText,
    /// The issue's text, in Markdown.
    pub body: ReportText,
    /// The address with both, at most [`LINK_LIMIT`] characters.
    pub url: String,
}

impl FinishedReport {
    /// The issue for `page`, the address of a repository's new issue page such as
    /// `https://github.com/storytold/vectorcraft/issues/new`. The text has the description, the answers and the start of the
    /// summary, and never a section or a log. `file` says whether there is a report file that the person drags into the page.
    ///
    /// The summary starts with the kind and answers, then up to [`LINK_SUMMARY_CHARS`] characters of whole facts. When the
    /// address is too long, lines go from the end of the summary first, and then the description is cut.
    /// Characters of `page` that a browser escapes are escaped in the address. A host with other letters than ASCII needs its
    /// `xn--` form.
    /// Returns `None` if `page` leaves no room, lacks an `https://` scheme or an ASCII host, or contains spaces or control
    /// characters.
    pub fn issue(&self, page: &str, file: bool) -> Option<Issue> {
        if !valid_page(page) {
            return None;
        }
        let page = &escaped_page(page);
        let title = &self.issue_title;
        let fits = |body: &ReportText| fits(&address(page, title.as_str(), body.as_str()));
        let mut rows = self.link_rows();
        // More than this never fits, and each step below reads the whole description.
        let description = self.description.first_chars(LINK_LIMIT);
        let whole = chars(self.description.as_str());
        let body = |kept: usize, rows: &[&ReportText]| self.body(&description, (kept < whole).then_some(kept), rows, file);
        let mut text = body(whole, &rows);
        while !fits(&text) && rows.pop().is_some() {
            text = body(whole, &rows);
        }
        if !fits(&text) {
            // The most characters that fit: each more makes the address longer.
            let (mut some, mut many) = (0, whole.min(LINK_LIMIT));
            while some + 1 < many {
                let half = some.midpoint(many);
                if fits(&body(half, &rows)) {
                    some = half;
                } else {
                    many = half;
                }
            }
            text = body(some, &rows);
        }
        fits(&text).then(|| Issue { url: address(page, title.as_str(), text.as_str()), title: title.clone(), body: text })
    }

    /// The kind, the answers and the first lines of the summary.
    fn link_rows(&self) -> Vec<&ReportText> {
        let mut used = 0;
        let summary = self.summary.iter().take_while(|row| {
            used += chars(row.as_str()) + 1;
            used <= LINK_SUMMARY_CHARS
        });
        self.asked.iter().chain(summary).collect()
    }

    /// `kept`: how many characters of the description stay when it is cut.
    fn body(&self, description: &ReportText, kept: Option<usize>, rows: &[&ReportText], file: bool) -> ReportText {
        let mut out = ReportText::plain("### What happened\n\n");
        if description.is_empty() {
            out.push_str("(Write here what you did, what happened, and what you expected.)");
        } else if let Some(kept) = kept {
            out.push(&description.first_chars(kept));
            // On a line of its own: a line that the person picks in the preview has to be a part of the description.
            out.push_str("\n\n(cut to fit the address)");
        } else {
            out.push(description);
        }
        if !rows.is_empty() {
            let mut summary = ReportText::default();
            for row in rows {
                summary.push(row);
                summary.push_str("\n");
            }
            let fence = fence(summary.as_str());
            out.push_str(&format!("\n\n### Summary\n\n{fence}text\n"));
            out.push(&summary);
            out.push_str(&fence);
        }
        if file {
            out.push_str("\n\nSee the attached report file.\n");
        }
        out
    }
}

fn valid_page(page: &str) -> bool {
    let Some(rest) = page.strip_prefix("https://") else { return false };
    if page.chars().any(|c| c.is_whitespace() || c.is_control() || c == '\\') {
        return false;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host_port = authority.rsplit('@').next().unwrap_or_default();
    if let Some(bracketed) = host_port.strip_prefix('[') {
        return bracketed.split_once(']').is_some_and(|(host, after)| {
            host.parse::<std::net::Ipv6Addr>().is_ok() && (after.is_empty() || after.strip_prefix(':').is_some_and(valid_port))
        });
    }
    let (host, port) = host_port.split_once(':').unwrap_or((host_port, ""));
    !host.is_empty() && host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_')) && valid_port(port)
}

fn valid_port(port: &str) -> bool {
    port.is_empty() || (port.bytes().all(|b| b.is_ascii_digit()) && port.parse::<u16>().is_ok())
}

/// The first line of the description, or the kind of problem.
pub(crate) fn title(description: &ReportText, kind: Option<&str>, masks: &Masks) -> ReportText {
    let first = description.lines().find(|line| !line.as_str().trim().is_empty());
    let title = first.unwrap_or_else(|| masks.mask_picks(masks.mask_own_words(kind.unwrap_or("Problem report")).joined(" ")));
    masks.mask_picks(shortened(title, TITLE_CHARS))
}

fn address(page: &str, title: &str, body: &str) -> String {
    let (page, fragment) = page.find('#').and_then(|at| page.split_at_checked(at)).unwrap_or((page, ""));
    let sign = if page.contains('?') { '&' } else { '?' };
    format!("{page}{sign}title={}&body={}{fragment}", encoded(title), encoded(body))
}

fn fits(url: &str) -> bool {
    url.len() <= LINK_LIMIT && SIGN_IN.len() + encoded(url).len() <= SIGN_IN_LIMIT
}

/// `text` for a value in an address: all but the unreserved characters of RFC 3986 are escaped.
fn encoded(text: &str) -> String {
    escaped(text, |b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~'))
}

/// `page` with the characters escaped that a browser escapes in a path or a query (<https://url.spec.whatwg.org/>), so that
/// the limits count what is sent.
fn escaped_page(page: &str) -> String {
    escaped(page, |b| b.is_ascii_graphic() && !matches!(b, b'"' | b'\'' | b'<' | b'>' | b'^' | b'`' | b'{' | b'|' | b'}'))
}

/// `text` with a percent sign and two digits for each byte that `keep` does not name.
fn escaped(text: &str, keep: impl Fn(u8) -> bool) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let digit = |b: u8| HEX.get(usize::from(b)).copied().map_or('0', char::from);
    let mut out = String::with_capacity(text.len() * 3);
    for b in text.bytes() {
        if keep(b) {
            out.push(char::from(b));
        } else {
            out.extend(['%', digit(b >> 4), digit(b & 15)]);
        }
    }
    out
}

/// A fence for a block of `text` in Markdown: longer than any row of backticks in it, so no line of it ends the block.
pub fn fence(text: &str) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    "`".repeat(longest.max(2) + 1)
}

#[cfg(test)]
mod tests;
