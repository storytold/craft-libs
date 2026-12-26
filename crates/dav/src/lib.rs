#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

//! WebDAV multistatus documents (RFC 4918 §13), what a server answers a `PROPFIND` or a CalDAV or
//! CardDAV `REPORT` with.
//!
//! [`parse_multistatus`] reads the bytes into a [`craft_xml::El`] tree whose names carry fixed
//! prefixes whatever the document used: `d:` for `DAV:` ([`DAV`]), `c:` for CalDAV ([`CALDAV`]),
//! `card:` for CardDAV ([`CARDDAV`]), `cs:` for CalendarServer ([`CALENDARSERVER`]), `oc:` and
//! `nc:` for ownCloud and Nextcloud ([`OWNCLOUD`], [`NEXTCLOUD`]); a name in any other namespace
//! starts with `?:` and matches none of them. [`responses`], [`href`] and [`properties`] walk it.
//! For a long listing, [`for_each_response`] hands out one `d:response` at a time instead of
//! building the whole tree.
//!
//! Nothing here does I/O. The reader fails closed: a document type declaration, an entity that
//! is not predefined, a character XML cannot carry, malformed or unbalanced markup, a second root,
//! text outside the root, a root that is not `d:multistatus` and anything past the [`Limits`]
//! make the whole document an error; a partial tree is never returned, though
//! [`for_each_response`] may have handed out responses before the error.

use craft_xml::{Canonical, Doctype, El, Options};

/// The WebDAV namespace.
pub const DAV: &str = "DAV:";
/// RFC 4791.
pub const CALDAV: &str = "urn:ietf:params:xml:ns:caldav";
/// RFC 6352.
pub const CARDDAV: &str = "urn:ietf:params:xml:ns:carddav";
/// Apple's calendar server extensions (`getctag`).
pub const CALENDARSERVER: &str = "http://calendarserver.org/ns/";
pub const OWNCLOUD: &str = "http://owncloud.org/ns";
pub const NEXTCLOUD: &str = "http://nextcloud.org/ns";

/// Most bytes of a document.
pub const MAX_BYTES: usize = 16 * 1024 * 1024;
/// Most nodes (elements and stretches of text) in a document.
pub const MAX_NODES: usize = 100_000;
/// Deepest nesting of elements, the root at 1.
pub const MAX_DEPTH: usize = 32;
/// Most attributes on one element, and in the whole document.
pub const MAX_ATTRS: usize = 64;
pub const MAX_ATTRS_TOTAL: usize = 200_000;

/// The size and node count the reader refuses to exceed. [`parse_multistatus`] uses
/// [`Limits::DEFAULT`]; [`parse_multistatus_with_limits`] and [`for_each_response`] take the
/// caller's, for a server that answers with a longer listing. Both are checked as the document
/// is read, so a document past one fails without building the rest of the tree.
///
/// Only these two can change: a longer listing needs nothing else, and raising the others is
/// unsafe. Dropping a tree recurses once a level, so nesting deeper than [`MAX_DEPTH`] could
/// overflow the stack, which aborts the process. [`MAX_ATTRS`] also bounds the namespace
/// declarations in scope, which every name is looked up in, so a larger value makes reading
/// quadratic. [`MAX_ATTRS_TOTAL`] stays fixed as well.
///
/// What a tree costs, in bytes asked of the allocator (resident memory is about 15% more):
/// - A Nextcloud `PROPFIND` of a folder, with eight properties a file, is 22 nodes and about
///   500 bytes of XML a file (38 nodes if the server indents its reply), and about 190 bytes a
///   node. The default 100,000 nodes reads about 4,500 files into 19 MB; 1,000,000 nodes reads
///   about 45,000 files into 190 MB, from 22 MB of XML, which also needs a `max_bytes` above
///   the default 16 MiB.
/// - The costliest documents measured take about 480 bytes a node plus their own length in names
///   and text; past 200,000 nodes the attribute limit holds the rest to about 290 bytes a node.
///   That is about 65 MB within the defaults, and 355 MB with 1,000,000 nodes and 32 MiB.
///
/// `#[non_exhaustive]`: start from [`Limits::default`] and set the fields you change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Limits {
    /// Most bytes of a document, checked before anything is read. Default [`MAX_BYTES`].
    pub max_bytes: usize,
    /// Most nodes (elements and stretches of text) in a document, or, for [`for_each_response`],
    /// inside one response, not counting the `d:response` element itself, and in the rest of the
    /// root. Default [`MAX_NODES`].
    pub max_nodes: usize,
}

impl Limits {
    /// [`MAX_BYTES`] and [`MAX_NODES`].
    pub const DEFAULT: Limits = Limits { max_bytes: MAX_BYTES, max_nodes: MAX_NODES };
}

impl Default for Limits {
    fn default() -> Limits {
        Limits::DEFAULT
    }
}

const NAMESPACES: [(&str, &str); 6] = [("d", DAV), ("c", CALDAV), ("card", CARDDAV), ("cs", CALENDARSERVER), ("oc", OWNCLOUD), ("nc", NEXTCLOUD)];
const CANONICAL: Canonical<'static> = Canonical::new(&NAMESPACES);

/// Why a document was not read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// Not well-formed XML within the limits, or refused (see the crate's documentation).
    Xml(craft_xml::Error),
    /// Text that is not UTF-8, or a character XML cannot carry.
    Characters,
    /// Well-formed, but its root is not `DAV:multistatus`.
    NotMultistatus,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Xml(e) => write!(f, "invalid or oversized DAV XML: {e}"),
            Error::Characters => f.write_str("DAV XML with text that is not UTF-8 XML characters"),
            Error::NotMultistatus => f.write_str("DAV XML that is not a multistatus"),
        }
    }
}

impl std::error::Error for Error {}

/// Read one UTF-8 multistatus document (see the crate's documentation) within the default
/// [`Limits`]. The root is named `d:multistatus`; namespace declarations are not kept as
/// attributes.
pub fn parse_multistatus(bytes: &[u8]) -> Result<El, Error> {
    parse_multistatus_with_limits(bytes, Limits::DEFAULT)
}

/// [`parse_multistatus`] within the caller's [`Limits`].
pub fn parse_multistatus_with_limits(bytes: &[u8], limits: Limits) -> Result<El, Error> {
    let options = reader(bytes, limits)?;
    let root = options.parse(bytes).map_err(Error::Xml)?;
    if root.name != "d:multistatus" {
        return Err(Error::NotMultistatus);
    }
    Ok(root)
}

/// Read a multistatus one response at a time: each complete `d:response` under the root goes to
/// `each` and leaves the tree, so beyond the document's bytes a listing of any length needs about
/// one response's tree at a time instead of all of them. [`Limits::max_nodes`] then bounds what is
/// inside each response, and whatever else is under the root, instead of the whole document;
/// [`Limits::max_bytes`] still bounds the document. `max_nodes` does not bound how many responses
/// there are: 16 MiB holds 1.3 million empty ones, so keep only what you need from each, or count
/// them. Otherwise the reader is [`parse_multistatus_with_limits`]'s, and refuses the same
/// documents. An error from `each` stops the read and is returned.
///
/// Responses go to `each` as they are read, so `each` may already have had some when the document
/// turns out to be refused: malformed further on, past a limit, or with a root that is not
/// `d:multistatus`. When this returns `Err`, discard whatever `each` kept.
///
/// Beyond the document itself, reading a Nextcloud `PROPFIND` of 100,000 files (49 MB of XML)
/// this way peaks at about 7 KB on the heap, where [`parse_multistatus_with_limits`] holds a
/// 417 MB tree. Whatever else is under the root stays until the end, as it would in a tree:
/// elements other than `d:response`, and text between responses, such as a server's
/// indentation (0.8 MB at its peak for an indented listing of 100,000 files).
pub fn for_each_response<E: From<Error>>(bytes: &[u8], limits: Limits, mut each: impl FnMut(El) -> Result<(), E>) -> Result<(), E> {
    let mut options = Options { split_depth: 1, ..reader(bytes, limits)? };
    // The reader counts the root and the open `d:response` as elements; `max_nodes` counts what is inside.
    options.limits.max_elements = options.limits.max_elements.saturating_add(2);
    // The reader forgets a response's attributes once it is handed out, so the document's total is kept here.
    let too_many_attrs = || craft_xml::Error::TooManyAttrsTotal(MAX_ATTRS_TOTAL);
    let mut attrs = 0usize;
    let root = options
        .parse_streaming(bytes, &["d:response"], |response| {
            attrs = attrs.saturating_add(attributes(&response));
            if attrs > MAX_ATTRS_TOTAL {
                return Err(Stop::Xml(too_many_attrs()));
            }
            each(response).map_err(Stop::Each)
        })
        .map_err(|stop| match stop {
            Stop::Xml(e) => E::from(Error::Xml(e)),
            Stop::Each(e) => e,
        })?;
    if attrs.saturating_add(attributes(&root)) > MAX_ATTRS_TOTAL {
        return Err(Error::Xml(too_many_attrs()).into());
    }
    if root.name != "d:multistatus" {
        return Err(Error::NotMultistatus.into());
    }
    Ok(())
}

/// The attributes of `el` and everything inside it. The recursion is bounded by [`MAX_DEPTH`].
fn attributes(el: &El) -> usize {
    el.elements().map(attributes).fold(el.attrs.len(), usize::saturating_add)
}

/// Why [`for_each_response`] stopped: the reader refused the document, or `each` failed.
enum Stop<E> {
    Xml(craft_xml::Error),
    Each(E),
}

impl<E> From<craft_xml::Error> for Stop<E> {
    fn from(e: craft_xml::Error) -> Stop<E> {
        Stop::Xml(e)
    }
}

/// The checks before the XML reader, and the reader's options.
fn reader(bytes: &[u8], limits: Limits) -> Result<Options<'static>, Error> {
    if bytes.len() > limits.max_bytes {
        return Err(Error::Xml(craft_xml::Error::TooLarge(limits.max_bytes)));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| Error::Characters)?;
    if !text.chars().all(craft_xml::is_xml_char) {
        return Err(Error::Characters);
    }
    let limits = craft_xml::Limits {
        max_input: limits.max_bytes,
        max_depth: MAX_DEPTH,
        max_nodes: limits.max_nodes,
        max_elements: limits.max_nodes,
        max_attrs: MAX_ATTRS,
        max_attrs_total: MAX_ATTRS_TOTAL,
    };
    Ok(Options { doctype: Doctype::Reject, ..Options::canonical(&CANONICAL).strict().with_limits(limits) })
}

/// The `d:response` elements of a multistatus.
pub fn responses(multistatus: &El) -> impl Iterator<Item = &El> {
    multistatus.children("d:response")
}

/// The `d:href` of a response, trimmed (still percent-encoded, as the server wrote it).
pub fn href(response: &El) -> Option<String> {
    response.child_text("d:href").map(|h| h.trim().to_string()).filter(|h| !h.is_empty())
}

/// Whether a `d:status` line (`HTTP/1.1 200 OK`) says 200.
pub fn is_ok_status(status: &str) -> bool {
    let mut words = status.split_whitespace();
    words.next().is_some_and(|v| v.starts_with("HTTP/")) && words.next() == Some("200")
}

/// The properties a response returned in a successful (`200`) propstat, in document order. A
/// property in a failed propstat (404, 403) is not one: a property missing here says nothing
/// about whether the resource still exists.
pub fn properties(response: &El) -> impl Iterator<Item = &El> {
    response
        .children("d:propstat")
        .filter(|p| p.child_text("d:status").is_some_and(|s| is_ok_status(&s)))
        .filter_map(|p| p.child("d:prop"))
        .flat_map(El::elements)
}

#[cfg(test)]
mod tests;
