//! WebDAV pieces: the PROPFIND request body, its multistatus answer read through `craft-dav`, and HTTP dates.

use chrono::{NaiveDate, NaiveTime};
use craft_xml::El;
use percent_encoding::percent_decode_str;

use crate::client::MAX_LISTING;
use crate::path::check_name;
use crate::{Entry, Error};

/// Most entries (`d:response`s) in one listing; a folder with more is [`Error::TooLarge`].
pub(crate) const MAX_ENTRIES: usize = 100_000;

/// What `craft-dav` reads a listing within: the 64 MiB a listing response may be, and `craft-dav`'s default node limit,
/// which [`craft_dav::for_each_response`] applies to each response (a Nextcloud entry is about 22 nodes) and to what
/// stays under the root between them.
///
/// Responses are read one at a time and only the entries are kept. Measured in a release build: a listing of 100,000
/// files (49 MB of XML) peaks at about 28 MB of heap above the response, indented or not, nearly all of it the entries.
const LIMITS: craft_dav::Limits = {
    let mut limits = craft_dav::Limits::DEFAULT;
    limits.max_bytes = MAX_LISTING as usize;
    limits
};

pub(crate) const PROPFIND_BODY: &str = r#"<?xml version="1.0"?><d:propfind xmlns:d="DAV:" xmlns:oc="http://owncloud.org/ns" xmlns:nc="http://nextcloud.org/ns"><d:prop><d:resourcetype/><d:getcontentlength/><d:getetag/><d:getlastmodified/><d:getcontenttype/><oc:fileid/><oc:size/><nc:has-preview/></d:prop></d:propfind>"#;

fn bad(what: &str) -> Error {
    Error::Malformed(what.into())
}

/// Maps a `craft-dav` refusal: past a size or count limit is [`Error::TooLarge`], anything else [`Error::Malformed`].
fn read_error(e: craft_dav::Error) -> Error {
    use craft_xml::Error as Xml;
    match e {
        craft_dav::Error::Xml(
            Xml::TooLarge(_) | Xml::TooManyNodes(_) | Xml::TooManyElements(_) | Xml::TooManyAttrs(_) | Xml::TooManyAttrsTotal(_),
        ) => Error::TooLarge,
        craft_dav::Error::NotMultistatus => bad("not a multistatus"),
        e => Error::Malformed(format!("bad XML: {e}")),
    }
}

/// Why reading a listing stopped: `craft-dav` refused the document, or the listing has too many entries.
enum Stop {
    Dav(craft_dav::Error),
    Listing(Error),
}

impl From<craft_dav::Error> for Stop {
    fn from(e: craft_dav::Error) -> Stop {
        Stop::Dav(e)
    }
}

/// Parses a 207 multistatus into `(decoded href path, entry)` for the entry at `base_path` (decoded, no trailing
/// `/` needed) and its direct children. Children whose name is not a valid path segment are dropped. Only `200`
/// propstats count. `Entry::name` is the last path segment.
pub(crate) fn parse_multistatus(xml: &[u8], base_path: &str) -> Result<Vec<(String, Entry)>, Error> {
    let base = base_path.strip_suffix('/').unwrap_or(base_path);
    let (mut seen, mut out) = (0, Vec::new());
    // On an error the entries read so far are dropped with `out`: a refused document lists nothing.
    craft_dav::for_each_response(xml, LIMITS, |response| {
        seen += 1;
        if seen > MAX_ENTRIES {
            return Err(Stop::Listing(Error::TooLarge));
        }
        out.extend(entry(&response, base));
        Ok(())
    })
    .map_err(|stop| match stop {
        Stop::Dav(e) => read_error(e),
        Stop::Listing(e) => e,
    })?;
    Ok(out)
}

/// Builds the entry if the response's href is `base` itself or a direct child of it with a valid name.
fn entry(response: &El, base: &str) -> Option<(String, Entry)> {
    let href = craft_dav::href(response)?;
    // Absolute URLs are reduced to their path.
    let raw = match href.split_once("://") {
        Some((_, rest)) => format!("/{}", rest.split_once('/')?.1),
        None => href,
    };
    let decoded = percent_decode_str(&raw).decode_utf8().ok()?;
    let path = decoded.strip_suffix('/').unwrap_or(&decoded);
    if path != base {
        check_name(path.strip_prefix(base)?.strip_prefix('/')?).ok()?;
    }
    let mut entry = Entry {
        name: path.rsplit('/').next().unwrap_or_default().to_string(),
        is_dir: false,
        size: 0,
        etag: String::new(),
        fileid: None,
        mtime: None,
        content_type: None,
        has_preview: false,
    };
    let (mut length, mut oc_size) = (None, None);
    for prop in craft_dav::properties(response) {
        let text = prop.text();
        let t = text.trim();
        match prop.name.as_str() {
            "d:resourcetype" => entry.is_dir = prop.child("d:collection").is_some(),
            "d:getcontentlength" => length = t.parse().ok(),
            "d:getetag" => entry.etag = t.strip_prefix("W/").unwrap_or(t).trim_matches('"').to_string(),
            "d:getlastmodified" => entry.mtime = http_date(t),
            "d:getcontenttype" => entry.content_type = Some(t.to_string()).filter(|t| !t.is_empty()),
            "oc:fileid" => entry.fileid = t.parse().ok(),
            "oc:size" => oc_size = t.parse().ok(),
            "nc:has-preview" => entry.has_preview = t == "true",
            _ => {}
        }
    }
    entry.size = if entry.is_dir { oc_size } else { length }.unwrap_or(0);
    Some((path.to_string(), entry))
}

/// RFC 1123 (`Sun, 06 Nov 1994 08:49:37 GMT`) to Unix seconds; anything else, or a day its month doesn't have, is
/// `None`. The weekday isn't checked.
pub(crate) fn http_date(s: &str) -> Option<i64> {
    let mut parts = s.split_whitespace();
    let (day, d, mon, y, time, zone) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    if !day.ends_with(',') || zone != "GMT" || parts.next().is_some() {
        return None;
    }
    let month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"].iter().position(|m| *m == mon)? as u32 + 1;
    let (d, y) = (d.parse::<u32>().ok()?, y.parse::<i32>().ok().filter(|y| (1..=9999).contains(y))?);
    let mut hms = time.split(':').map(|p| p.parse::<i64>().ok().filter(|v| (0..=60).contains(v)));
    let (h, m, sec) = (hms.next()??, hms.next()??, hms.next()??);
    if hms.next().is_some() || h > 23 {
        return None;
    }
    let midnight = NaiveDate::from_ymd_opt(y, month, d)?.and_time(NaiveTime::MIN).and_utc().timestamp();
    Some(midnight + h * 3600 + m * 60 + sec)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn depth_cap() {
        let nest = |n: usize| format!(r#"<d:multistatus xmlns:d="DAV:">{}{}</d:multistatus>"#, "<d:a>".repeat(n), "</d:a>".repeat(n));
        assert!(parse_multistatus(nest(30).as_bytes(), "/").is_ok());
        assert!(matches!(parse_multistatus(nest(33).as_bytes(), "/"), Err(Error::Malformed(_))));
    }

    #[test]
    fn http_date_parses() {
        assert_eq!(http_date("Sun, 06 Nov 1994 08:49:37 GMT"), Some(784_111_777));
        assert_eq!(http_date("Sunday, 06-Nov-94 08:49:37 GMT"), None);
        assert_eq!(http_date("garbage"), None);
    }

    #[test]
    fn http_date_follows_the_calendar() {
        let day = |date: &str| http_date(&format!("Mon, {date} 00:00:00 GMT"));
        assert_eq!(day("01 Jan 1970"), Some(0));
        // Consecutive days are one day apart across month ends, leap days and a year end.
        for (a, b) in [
            ("28 Feb 2024", "29 Feb 2024"),
            ("29 Feb 2024", "01 Mar 2024"),
            ("28 Feb 2023", "01 Mar 2023"),
            ("28 Feb 2100", "01 Mar 2100"),
            ("29 Feb 2000", "01 Mar 2000"),
            ("30 Apr 2026", "01 May 2026"),
            ("31 Dec 1999", "01 Jan 2000"),
        ] {
            assert_eq!(day(b).unwrap() - day(a).unwrap(), 86_400, "{a} to {b}");
        }
        for date in ["29 Feb 2023", "29 Feb 2100", "30 Feb 2024", "31 Apr 2026", "00 Jan 2026", "32 Jan 2026"] {
            assert_eq!(day(date), None, "{date}");
        }
    }

    #[test]
    fn etag_quotes_stripped() {
        let xml = r#"<D:multistatus xmlns:D="DAV:"><D:response><D:href>/dav/a%20b</D:href><D:propstat><D:prop>
            <D:getetag>&quot;abc&quot;</D:getetag><D:getcontentlength>5</D:getcontentlength></D:prop>
            <D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response></D:multistatus>"#;
        let entries = parse_multistatus(xml.as_bytes(), "/dav").unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].0, "/dav/a b");
        assert_eq!(entries[0].1.etag, "abc");
        assert_eq!(entries[0].1.size, 5);
    }
}
