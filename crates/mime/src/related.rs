//! `multipart/related` (RFC 2387) and MHTML web archives (RFC 2557): which part is the root,
//! and which part a reference in it (`cid:…`, a location) names.

use std::collections::HashMap;

use crate::part::Part;
use crate::words::decode_words;

/// The part that the `start` parameter of `root`'s `Content-Type` names by its `Content-ID`
/// (RFC 2387 §3.2), looked for among all the leaves of `root`. `None` when there is no `start`
/// or no part has that id; then the root of a `multipart/related` is its first part, or
/// whichever the caller's format says (MHTML: the first HTML part).
pub fn start_part(root: &Part) -> Option<&Part> {
    let start = root.content_type.get("start")?.trim().trim_start_matches('<').trim_end_matches('>').trim();
    root.leaves().into_iter().find(|p| p.content_id() == Some(start))
}

/// The leaves of a message by `Content-ID` and by `Content-Location`, for the references of a
/// page to its pictures. The first part of each id and of each location wins. HTTP(S) locations
/// compare scheme and host without regard to ASCII letter case and keep the rest as written.
/// Other locations keep the legacy ASCII case-insensitive comparison.
///
/// Locations as written come first, then the URIs their header fields stand for: a long one is
/// folded, and one with characters a header can't hold is written as encoded-words (RFC 2557
/// §4.4).
#[derive(Clone, Debug, Default)]
pub struct Resources<'a> {
    by_id: HashMap<&'a str, &'a Part>,
    by_location: HashMap<String, &'a Part>,
    /// The parts whose location stands for another URI than its header value, by that URI.
    by_uri: HashMap<String, &'a Part>,
}

impl<'a> Resources<'a> {
    /// The index of every leaf of `root`.
    pub fn of(root: &'a Part) -> Self {
        let mut resources = Resources::default();
        for part in root.leaves() {
            if let Some(id) = part.content_id() {
                resources.by_id.entry(id).or_insert(part);
            }
            if let Some(location) = part.content_location() {
                resources.by_location.entry(location_key(location)).or_insert(part);
                if let Some(uri) = header_uri(location) {
                    resources.by_uri.entry(location_key(&uri)).or_insert(part);
                }
            }
        }
        resources
    }

    /// The part with this `Content-ID` (without angle brackets and without `cid:`).
    pub fn by_content_id(&self, id: &str) -> Option<&'a Part> {
        self.by_id.get(id).copied()
    }

    /// The part with this `Content-Location`, as written, else as the URI it stands for.
    pub fn by_location(&self, location: &str) -> Option<&'a Part> {
        self.first_at(&[location])
    }

    /// The part at the first of `locations` that one has as written, else at the first that one's
    /// header field stands for.
    fn first_at(&self, locations: &[&str]) -> Option<&'a Part> {
        let keys: Vec<String> = locations.iter().map(|location| location_key(location)).collect();
        [&self.by_location, &self.by_uri].into_iter().find_map(|parts| keys.iter().find_map(|key| parts.get(key).copied()))
    }

    /// The part a reference in a page names. A `cid:` URL is percent-decoded before the
    /// `Content-ID` lookup. Other references use `Content-Location`, as written or resolved
    /// against `base`, the page's own location as its header has it ([`resolve_location`]).
    /// Nothing is fetched.
    pub fn find(&self, reference: &str, base: &str) -> Option<&'a Part> {
        let reference = reference.trim();
        match reference.get(..4).filter(|s| s.eq_ignore_ascii_case("cid:")).and(reference.get(4..)) {
            // RFC 2392 percent-decodes the URL, without form-style plus substitution.
            Some(id) if id.contains('%') => self.by_content_id(&crate::mailto::percent_decode(id)).or_else(|| self.by_content_id(id)),
            Some(id) => self.by_content_id(id),
            None => self
                .first_at(&[reference, &resolve_location(base, reference)])
                .or_else(|| self.by_location(&resolve_location(&header_uri(base)?, reference))),
        }
    }
}

/// The URI a `Content-Location` value stands for when it isn't the value itself (RFC 2557
/// §4.4.3): the white space a long URI is folded at is no part of it (RFC 2017 §3.1), and
/// encoded-words are decoded.
fn header_uri(location: &str) -> Option<String> {
    let unfolded: String = location.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    let uri = decode_words(&unfolded);
    (uri != location).then_some(uri)
}

/// Compare HTTP(S) scheme and host case-insensitively (RFC 3986 §6.2.2.1) without
/// rewriting the archive's URI spelling. Bare paths and file-like locations keep
/// their existing lookup behavior.
fn location_key(location: &str) -> String {
    let Some((scheme, rest)) = location.split_once("://") else {
        return location.to_ascii_lowercase();
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return location.to_ascii_lowercase();
    }

    // Some archives spell a path separator with a literal backslash.
    let authority = rest.split(['/', '\\', '?', '#']).next().unwrap_or(rest);
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    let host_end = if let Some(literal) = host_port.strip_prefix('[') {
        // The IPv6 address folds, while any zone identifier keeps its spelling.
        literal.find(['%', ']']).map_or(host_port.len(), |end| end + 1)
    } else {
        host_port.find(':').unwrap_or(host_port.len())
    };
    let host_start = scheme.len() + 3 + authority.len() - host_port.len();
    let mut key = location.to_owned();
    key[..scheme.len()].make_ascii_lowercase();
    key[host_start..host_start + host_end].make_ascii_lowercase();
    key
}

/// `reference` resolved against the page's location `base`, as RFC 2557 §5 asks (RFC 3986
/// §5.2.2): a reference with a scheme stays as it is, `//host/…` takes the base's scheme, `/…`
/// its scheme and host, an empty path its path and query, anything else is merged with its path
/// (§5.2.3); `.` and `..` segments go (§5.2.4) and fragments are dropped.
pub fn resolve_location(base: &str, reference: &str) -> String {
    let (b, r) = (UriParts::of(base), UriParts::of(reference));
    let t = if r.scheme.is_some() {
        UriParts { path: remove_dots(&r.path), ..r }
    } else if r.authority.is_some() {
        UriParts { scheme: b.scheme, path: remove_dots(&r.path), ..r }
    } else if r.path.is_empty() {
        UriParts { query: r.query.or(b.query), ..b }
    } else if r.path.starts_with('/') {
        UriParts { path: remove_dots(&r.path), query: r.query, ..b }
    } else {
        let merged = if b.authority.is_some() && b.path.is_empty() {
            format!("/{}", r.path)
        } else {
            format!("{}{}", b.path.rfind('/').and_then(|i| b.path.get(..=i)).unwrap_or(""), r.path)
        };
        UriParts { path: remove_dots(&merged), query: r.query, ..b }
    };
    t.to_string()
}

/// A URI's parts (RFC 3986 §3): `scheme:`, `//authority`, path and `?query`; the fragment left out.
struct UriParts<'a> {
    scheme: Option<&'a str>,
    authority: Option<&'a str>,
    path: String,
    query: Option<&'a str>,
}

impl<'a> UriParts<'a> {
    fn of(uri: &'a str) -> Self {
        let uri = uri.split('#').next().unwrap_or("");
        // A one-letter scheme is a Windows drive (`C:/…`), not a scheme.
        let scheme = uri.split_once(':').map(|(k, _)| k).filter(|k| {
            k.len() > 1 && k.starts_with(|c: char| c.is_ascii_alphabetic()) && k.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
        });
        let rest = scheme.and_then(|k| uri.get(k.len().saturating_add(1)..)).unwrap_or(uri);
        let (authority, rest) = match rest.strip_prefix("//") {
            Some(r) => {
                let end = r.find(['/', '?']).unwrap_or(r.len());
                (r.get(..end), r.get(end..).unwrap_or(""))
            }
            None => (None, rest),
        };
        let (path, query) = match rest.split_once('?') {
            Some((p, q)) => (p, Some(q)),
            None => (rest, None),
        };
        UriParts { scheme, authority, path: path.to_string(), query }
    }
}

impl std::fmt::Display for UriParts<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(s) = self.scheme {
            write!(f, "{s}:")?;
        }
        if let Some(a) = self.authority {
            write!(f, "//{a}")?;
        }
        f.write_str(&self.path)?;
        if let Some(q) = self.query {
            write!(f, "?{q}")?;
        }
        Ok(())
    }
}

/// `path` without its `.` and `..` segments (RFC 3986 §5.2.4); `..` stops at the root.
fn remove_dots(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut segments = path.split('/').peekable();
    while let Some(seg) = segments.next() {
        match seg {
            "." => {}
            ".." => {
                if out.len() > 1 || out.first().is_some_and(|f| !f.is_empty()) {
                    out.pop();
                }
            }
            s => out.push(s),
        }
        if segments.peek().is_none() && matches!(seg, "." | "..") {
            out.push("");
        }
    }
    out.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Limits, parse};

    const PNG_1X1: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

    fn page_and_logo(page: &str) -> crate::Message {
        let m = format!(
            "MIME-Version: 1.0\r\nContent-Type: multipart/related; boundary=b\r\n\r\n\
             --b\r\nContent-Location: {page}\r\nContent-Type: text/html\r\n\r\n<p>x</p>\r\n\
             --b\r\nContent-Location: https://example.test/images/logo.png\r\nContent-Transfer-Encoding: base64\r\nContent-Type: image/png\r\n\r\n{PNG_1X1}\r\n--b--\r\n"
        );
        parse(m.as_bytes(), &Limits::default())
    }

    #[test]
    fn references_relative_to_the_page_resolve_as_uris() {
        // The page in `reports/`, its picture in `images/` (RFC 2557 §5).
        let m = page_and_logo("https://example.test/reports/page.html");
        let resources = Resources::of(&m.root);
        let base = "https://example.test/reports/page.html";
        for src in [
            "../images/logo.png",
            "/images/logo.png",
            "./../images/./logo.png",
            "//example.test/images/logo.png",
            "https://example.test/images/logo.png",
            " HTTPS://EXAMPLE.TEST/images/logo.png ",
            // Nothing past the root: `..` there stays at the root.
            "../../../images/logo.png",
        ] {
            let part = resources.find(src, base);
            assert_eq!(part.map(|p| p.media_type()), Some("image/png"), "{src}");
            assert!(part.is_some_and(|p| p.data().starts_with(b"\x89PNG")));
        }
        assert!(resources.find("HTTPS://EXAMPLE.TEST/images/LOGO.png", base).is_none());
        assert!(resources.find("images/logo.png", base).is_none());
        assert!(resources.find("cid:logo", base).is_none());
        assert!(resources.by_location("https://example.test/reports/page.html").is_some());
    }

    fn resource_archive(parts: &[(&str, &str)]) -> crate::Message {
        let mut message = String::from("Content-Type: multipart/related; boundary=b\r\n\r\n");
        for (id, location) in parts {
            message.push_str(&format!("--b\r\nContent-ID: <{id}>\r\nContent-Location: {location}\r\n\r\n{id}\r\n"));
        }
        message.push_str("--b--\r\n");
        parse(message.as_bytes(), &Limits::DEFAULT)
    }

    #[test]
    fn http_path_case_selects_distinct_parts_with_either_attachment_order() {
        let upper = ("upper", "HTTPS://Example.test/assets/Item.png");
        let lower = ("lower", "https://EXAMPLE.TEST/assets/item.png");
        // A competing attachment under the MIME root must only win when it is the base.
        let sibling = ("sibling", "https://example.test/reports/Item.png");
        let root = "https://example.test/reports/index.html";
        let html_base = resolve_location(root, "../assets/");
        for parts in [[upper, lower, sibling], [lower, upper, sibling]] {
            let message = resource_archive(&parts);
            let resources = Resources::of(&message.root);
            for (reference, expected) in [
                ("Item.png", "upper"),
                ("item.png", "lower"),
                ("https://EXAMPLE.TEST/assets/Item.png", "upper"),
                ("HTTPS://example.test/assets/item.png", "lower"),
            ] {
                assert_eq!(resources.find(reference, &html_base).and_then(Part::content_id), Some(expected), "{reference}");
            }
            assert_eq!(resources.find("Item.png", root).and_then(Part::content_id), Some("sibling"));
        }
    }

    #[test]
    fn http_location_lookup_preserves_uri_spelling_beyond_scheme_and_host() {
        let message = resource_archive(&[
            ("ip", "HTTP://User@[2001:DB8::A]:80/P%2Fa?q=Mixed#Anchor"),
            ("duplicate", "http://User@[2001:db8::a]:80/P%2Fa?q=Mixed#Anchor"),
            ("backslash", r"https://Example.test\Item.png"),
        ]);
        let resources = Resources::of(&message.root);
        assert_eq!(resources.by_location("http://User@[2001:db8::a]:80/P%2Fa?q=Mixed#Anchor").and_then(Part::content_id), Some("ip"));
        assert_eq!(resources.by_location(r"HTTPS://EXAMPLE.TEST\Item.png").and_then(Part::content_id), Some("backslash"));
        for different in [
            "http://user@[2001:db8::a]:80/P%2Fa?q=Mixed#Anchor",
            "http://User@[2001:db8::a]/P%2Fa?q=Mixed#Anchor",
            "http://User@[2001:db8::a]:80/P%2fa?q=Mixed#Anchor",
            "http://User@[2001:db8::a]:80/P%2Fa?q=mixed#Anchor",
            "http://User@[2001:db8::a]:80/P%2Fa?q=Mixed#anchor",
            r"https://example.test\item.png",
        ] {
            assert!(resources.by_location(different).is_none(), "{different}");
        }
    }

    #[test]
    fn bare_and_file_locations_keep_their_legacy_lookup_and_raw_precedence() {
        let message = resource_archive(&[
            ("raw", "Item.png"),
            ("resolved", "https://example.test/assets/item.png"),
            ("file", "file:///C:/Archive/Picture.png"),
            ("drive", r"C:\Archive\Picture.png"),
        ]);
        let resources = Resources::of(&message.root);
        let base = "https://example.test/assets/";
        for (reference, expected) in
            [("item.png", "raw"), ("file:///c:/archive/picture.png", "file"), (r"c:\archive\picture.png", "drive"), ("cid:resolved", "resolved")]
        {
            assert_eq!(resources.find(reference, base).and_then(Part::content_id), Some(expected), "{reference}");
        }
    }

    #[test]
    fn a_folded_location_names_its_part() {
        let message = resource_archive(&[
            ("photo", "https://example.test/archive/2026/12/a-long-folder-name/\r\n and-another-one/photo.png"),
            ("tab", "https://example.test/\r\n\tlogo.png"),
        ]);
        let resources = Resources::of(&message.root);
        let photo = "https://example.test/archive/2026/12/a-long-folder-name/and-another-one/photo.png";
        assert_eq!(resources.by_location(photo).and_then(Part::content_id), Some("photo"));
        assert_eq!(resources.find("/logo.png", photo).and_then(Part::content_id), Some("tab"));
        // The page's own location, folded, as `Part::content_location` gives it.
        let page = "https://example.test/archive/2026/12/a-long-folder-name/ and-another-one/page.html";
        assert_eq!(resources.find("photo.png", page).and_then(Part::content_id), Some("photo"));
    }

    #[test]
    fn an_encoded_location_names_its_part() {
        // RFC 2557 §4.4.1: a URI with a space or a letter outside ASCII goes as encoded-words.
        let message = resource_archive(&[
            ("space", "=?US-ASCII?Q?file:///C:/My_Pictures/dot.png?="),
            ("umlaut", "=?UTF-8?Q?https://example.test/B=C3=BCcher/?=\r\n =?UTF-8?Q?Titel.png?="),
        ]);
        let resources = Resources::of(&message.root);
        assert_eq!(resources.find("file:///C:/My Pictures/dot.png", "").and_then(Part::content_id), Some("space"));
        assert_eq!(resources.find("https://example.test/Bücher/Titel.png", "").and_then(Part::content_id), Some("umlaut"));
        let page = "=?UTF-8?Q?https://example.test/B=C3=BCcher/index.html?=";
        assert_eq!(resources.find("Titel.png", page).and_then(Part::content_id), Some("umlaut"));
    }

    #[test]
    fn a_location_as_written_wins_over_a_decoded_one() {
        // Some archives leave the spaces of a file name in the header.
        let message = resource_archive(&[("spaced", "file:///C:/My Pictures/a b.png"), ("plain", "file:///C:/MyPictures/ab.png")]);
        let resources = Resources::of(&message.root);
        assert_eq!(resources.find("a b.png", "file:///C:/My Pictures/page.htm").and_then(Part::content_id), Some("spaced"));
        assert_eq!(resources.find("file:///C:/MyPictures/ab.png", "").and_then(Part::content_id), Some("plain"));
        // Also when only the reference resolved against the page is written so.
        let message = resource_archive(&[("spaced", "lo go.png"), ("plain", "https://example.test/logo.png")]);
        let resources = Resources::of(&message.root);
        assert_eq!(resources.find("logo.png", "https://example.test/page.html").and_then(Part::content_id), Some("plain"));
        assert_eq!(resources.find("logo.png", "https://example.test/other/page.html").and_then(Part::content_id), Some("spaced"));
    }

    #[test]
    fn locations_resolve_as_rfc_3986_says() {
        assert_eq!(resolve_location("https://h/a/b/c.html", "../d/./e.png#f"), "https://h/a/d/e.png");
        assert_eq!(resolve_location("file:///C:/x/page.htm", "page_files/dot.png"), "file:///C:/x/page_files/dot.png");
        assert_eq!(resolve_location("", "dot.png"), "dot.png");
        // A host with no path, and a base whose query holds slashes (§5.2.3: the path merges,
        // not the query; an authority with an empty path gets its `/`).
        assert_eq!(resolve_location("https://example.test", "logo.png"), "https://example.test/logo.png");
        assert_eq!(resolve_location("https://example.test/page.html?redirect=/other/", "logo.png"), "https://example.test/logo.png");
        assert_eq!(resolve_location("https://h/a/p.html?q", "?r"), "https://h/a/p.html?r");
        assert_eq!(resolve_location("https://h/a/p.html?q", "x.png?v=1"), "https://h/a/x.png?v=1");
        assert_eq!(resolve_location("https://h/a/p.html", "mailto:x@y"), "mailto:x@y");
        assert_eq!(resolve_location("https://h/a/p.html", ".."), "https://h/");
        assert_eq!(resolve_location("https://h/a/p.html", ""), "https://h/a/p.html");
    }

    #[test]
    fn the_start_part_is_the_root_and_cid_names_pictures() {
        let m = format!(
            "MIME-Version: 1.0\nContent-Type: multipart/related; type=\"text/html\"; start=\"<page>\"; boundary=b\n\n\
             --b\nContent-Type: text/html\n\n<p>Not this one</p>\n\
             --b\nContent-ID: <page>\nContent-Type: text/html\n\n<p>This one</p><img src=\"cid:dot\">\n\
             --b\nContent-ID: <dot>\nContent-Transfer-Encoding: base64\nContent-Type: image/png\n\n{PNG_1X1}\n\
             --b\nContent-ID: <dot>\nContent-Type: text/plain\n\nA second part of the same id.\n--b--\n"
        );
        let m = parse(m.as_bytes(), &Limits::default());
        assert_eq!(start_part(&m.root).map(Part::text).as_deref(), Some("<p>This one</p><img src=\"cid:dot\">"));
        let resources = Resources::of(&m.root);
        assert_eq!(resources.find("CID:dot", "").map(|p| p.media_type()), Some("image/png"));
        assert_eq!(resources.by_content_id("page").map(|p| p.media_type()), Some("text/html"));
        assert!(resources.by_content_id("<dot>").is_none() && resources.find("cid:", "").is_none());
        // No `start`, or one that names nothing.
        assert!(start_part(&page_and_logo("https://example.test/p.html").root).is_none());
        let m = parse(b"Content-Type: multipart/related; start=\"<gone>\"; boundary=b\n\n--b\nContent-ID: <here>\n\nx\n--b--\n", &Limits::default());
        assert!(start_part(&m.root).is_none());
    }

    #[test]
    fn cid_references_decode_url_escapes_once() {
        let message = parse(
            b"Content-Type: multipart/related; boundary=b\n\n\
              --b\nContent-ID: <part+id@example.test>\n\nplus\n\
              --b\nContent-ID: <part%2Bid@example.test>\n\npercent\n\
              --b\nContent-ID: <legacy%41@example.test>\n\nlegacy\n--b--\n",
            &Limits::default(),
        );
        let resources = Resources::of(&message.root);
        for (reference, expected) in [
            ("cid:part+id@example.test", "part+id@example.test"),
            ("CID:part%2bid%40example.test", "part+id@example.test"),
            ("cid:part%2Bid@example.test", "part+id@example.test"),
            ("cid:part%252Bid@example.test", "part%2Bid@example.test"),
            ("cid:legacy%41@example.test", "legacy%41@example.test"),
        ] {
            assert_eq!(resources.find(reference, "").and_then(Part::content_id), Some(expected), "{reference}");
        }
    }

    proptest::proptest! {
        #[test]
        fn any_reference_resolves(base in "[a-c:/?#.]{0,24}", reference in "[a-c:/?#.]{0,24}") {
            let resolved = resolve_location(&base, &reference);
            proptest::prop_assert!(resolved.len() <= base.len() + reference.len() + 1);
        }
    }
}
