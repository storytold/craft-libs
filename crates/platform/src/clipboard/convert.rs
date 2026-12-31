//! Conversions of clipboard payloads: RGBA8 images and `text/uri-list`.

use std::path::PathBuf;

use super::types::ClipboardImage;
#[cfg(all(feature = "clipboard-system", unix, not(target_os = "macos"), not(target_arch = "wasm32")))]
use super::types::ClipboardLimits;

/// The bitmap in an [`RGBA8`](super::types::RGBA8) flavor's bytes; `None` without the two-word header.
pub(crate) fn rgba8_image(data: &[u8]) -> Option<ClipboardImage> {
    let (width, height, rgba) = rgba8_parts(data)?;
    Some(ClipboardImage { width, height, rgba: rgba.to_vec() })
}

fn rgba8_parts(data: &[u8]) -> Option<(u32, u32, &[u8])> {
    let (header, rgba) = data.split_first_chunk::<8>()?;
    let width = u32::from_le_bytes(header[..4].try_into().ok()?);
    let height = u32::from_le_bytes(header[4..].try_into().ok()?);
    Some((width, height, rgba))
}

/// Whether the header describes the entire payload.
#[cfg(feature = "drag-out")]
pub(crate) fn rgba8_is_whole(data: &[u8]) -> bool {
    rgba8_parts(data).is_some_and(|(width, height, rgba)| whole_pixels(width, height, rgba.len()))
}

pub(super) fn whole_pixels(width: u32, height: u32, len: usize) -> bool {
    let pixels = u64::from(width) * u64::from(height);
    pixels.checked_mul(4).is_some_and(|bytes| bytes != 0 && len as u64 == bytes)
}

/// The most bytes read of one list of copied files for a caller that takes `files` of them: for
/// each file, a `file://localhost` URI of a 4 KiB path with every byte escaped as `%XX`, and its
/// CRLF; then 16 bytes for GNOME Files' first line. A caller that takes fewer files than the
/// default limit still reads the list that limit needs, so a longer list is told by its count.
#[cfg(all(feature = "clipboard-system", unix, not(target_os = "macos"), not(target_arch = "wasm32")))]
pub(super) const fn file_list_bytes(files: usize) -> u64 {
    let files = if files > ClipboardLimits::DEFAULT.files { files } else { ClipboardLimits::DEFAULT.files };
    (files as u64).saturating_mul("file://localhost".len() as u64 + 3 * 4096 + 2).saturating_add(16)
}

/// The local files a `text/uri-list` names, in order ([`file_uri_path`]). Each line holds one URI
/// and a line that starts with `#` is a comment (RFC 2483, section 5); lines end in CRLF or LF.
/// Lines that are not UTF-8 and URIs that don't name a local file are skipped. At most `max` + 1
/// local paths are kept, and parsing stops when that count is reached. The caller reads more
/// than `max` as too large.
pub(super) fn parse_uri_list(list: &[u8], max: usize) -> Vec<PathBuf> {
    list.split(|&b| b == b'\n')
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
        .filter(|line| !line.is_empty() && !line.starts_with(b"#"))
        .filter_map(|uri| file_uri_path(std::str::from_utf8(uri).ok()?))
        .take(max.saturating_add(1))
        .collect()
}

/// The local files GNOME Files' `x-special/gnome-copied-files` names: a first line of `copy` or
/// `cut`, then one URI a line, read as [`parse_uri_list`] reads them. No files when the first line
/// is neither.
pub(super) fn parse_gnome_copied_files(list: &[u8], max: usize) -> Vec<PathBuf> {
    let (action, uris) = match list.iter().position(|&b| b == b'\n') {
        Some(end) => (list.get(..end).unwrap_or_default(), list.get(end + 1..).unwrap_or_default()),
        None => (list, &[][..]),
    };
    match action.strip_suffix(b"\r").unwrap_or(action) {
        b"copy" | b"cut" => parse_uri_list(uris, max),
        _ => vec![],
    }
}

/// The files of a `text/uri-list`, or of GNOME Files' list when the URI list names no local file,
/// each read with `max` as [`parse_uri_list`] reads it.
pub(super) fn copied_files(uri_list: Option<&[u8]>, gnome: Option<&[u8]>, max: usize) -> Vec<PathBuf> {
    let files = uri_list.map(|list| parse_uri_list(list, max)).unwrap_or_default();
    if !files.is_empty() {
        return files;
    }
    gnome.map(|list| parse_gnome_copied_files(list, max)).unwrap_or_default()
}

/// The absolute path a `file:` URI names on this machine ([`uri_path`]).
fn file_uri_path(uri: &str) -> Option<PathBuf> {
    uri_path(uri, cfg!(windows))
}

/// The absolute path a `file:` URI names: `file:/path`, `file:///path` or `file://localhost/path` (RFC 8089, section
/// 2; scheme and host in any letter case), its percent escapes decoded once (RFC 3986, section 2.1) and a fragment
/// (`#…`) left out. With `windows`, `file:///C:/Users/x` is the drive path `C:/Users/x`, and a URI with another host,
/// `file://server/share/f`, is the network path `//server/share/f` (RFC 8089, appendix E.3), as `file:////server/share/f`
/// is. None for another scheme, another host elsewhere, a relative path, a query (`?…`), a bad escape, an escaped NUL
/// or a path that is not UTF-8 once decoded.
fn uri_path(uri: &str, windows: bool) -> Option<PathBuf> {
    let decoded = String::from_utf8(file_uri_bytes(uri, windows)?).ok()?;
    let decoded = match decoded.strip_prefix('/') {
        Some(drive) if windows && drive.as_bytes().get(1) == Some(&b':') => drive.to_owned(),
        _ => decoded,
    };
    Some(PathBuf::from(decoded))
}

/// The absolute path bytes of a file URI, as [`uri_path`] reads it, which callers may need as UTF-8 or not; with
/// `network_hosts`, a host other than `localhost` begins the path as `//host`.
pub(super) fn file_uri_bytes(uri: &str, network_hosts: bool) -> Option<Vec<u8>> {
    let uri = uri.trim_matches(|c: char| c.is_ascii_whitespace());
    let uri = uri.split_once('#').map_or(uri, |(before, _)| before);
    if uri.contains('?') {
        return None;
    }
    let scheme = uri.get(..5).filter(|s| s.eq_ignore_ascii_case("file:"))?;
    let rest = uri.get(scheme.len()..)?;
    let path = match rest.strip_prefix("//") {
        Some(authority_and_path) => {
            let slash = authority_and_path.find('/')?;
            let host = authority_and_path.get(..slash)?;
            if host.is_empty() || host.eq_ignore_ascii_case("localhost") {
                authority_and_path.get(slash..)?
            } else if network_hosts {
                rest
            } else {
                return None;
            }
        }
        None => rest.starts_with('/').then_some(rest)?,
    };
    let mut bytes = Vec::with_capacity(path.len());
    let mut it = path.bytes();
    while let Some(b) = it.next() {
        if b == b'%' {
            let hex = |d: Option<u8>| char::from(d?).to_digit(16);
            let (hi, lo) = (hex(it.next())?, hex(it.next())?);
            bytes.push(u8::try_from(hi * 16 + lo).ok()?);
        } else {
            bytes.push(b);
        }
    }
    if bytes.contains(&0) {
        return None;
    }
    Some(bytes)
}

/// `files` as a `text/uri-list` (CRLF line ends, RFC 2483). With `windows`, separators turn to `/`, a drive path
/// becomes `file:///C:/Users/…` (the drive kept) and a network path `\\server\share\f` becomes
/// `file://server/share/f` (RFC 8089, appendix E.3.1). A network path on a server named `localhost` becomes
/// `file:////localhost/share/f` (appendix E.3.2), since `file://localhost/…` names this machine. A verbatim path
/// goes in its plain form ([`plain_windows_path`]).
#[cfg(all(any(feature = "clipboard-system", feature = "drag-out-system"), not(target_arch = "wasm32")))]
pub(crate) fn uri_list(files: &[PathBuf], windows: bool) -> String {
    let mut list = String::new();
    for file in files {
        let path = file.to_string_lossy();
        let path = if windows {
            let path = plain_windows_path(&path).unwrap_or_else(|| path.into_owned()).replace('\\', "/");
            let local_host = |network: &str| network.split('/').next().is_some_and(|host| host.eq_ignore_ascii_case("localhost"));
            std::borrow::Cow::Owned(match path.strip_prefix("//") {
                Some(network) if !local_host(network) => network.to_owned(),
                Some(_) => path,
                None => format!("/{path}"),
            })
        } else {
            path
        };
        list.push_str("file://");
        for &byte in path.as_bytes() {
            if byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte) || (windows && byte == b':') {
                list.push(char::from(byte));
            } else {
                list.push_str(&format!("%{byte:02X}"));
            }
        }
        list.push_str("\r\n");
    }
    list
}

/// The plain form of a Windows verbatim path, which `CF_HDROP` readers don't take: `\\?\C:\…` is `C:\…` and
/// `\\?\UNC\server\share\…` is `\\server\share\…` (either separator in the prefix). `None` for any other path,
/// a verbatim path with neither a drive nor a server (`\\?\Volume{…}\…`) among them.
#[cfg(all(any(feature = "clipboard-system", feature = "drag-out-system"), not(target_arch = "wasm32")))]
fn plain_windows_path(path: &str) -> Option<String> {
    let is_separator = |byte: u8| byte == b'\\' || byte == b'/';
    let (prefix, rest) = path.split_at_checked(4)?;
    let &[first, second, b'?', last] = prefix.as_bytes() else { return None };
    if ![first, second, last].into_iter().all(is_separator) {
        return None;
    }
    match *rest.as_bytes() {
        [drive, b':', separator, ..] if drive.is_ascii_alphabetic() && is_separator(separator) => Some(rest.to_owned()),
        [u, n, c, separator, server, ..] if [u, n, c].eq_ignore_ascii_case(b"UNC") && is_separator(separator) && !is_separator(server) => {
            Some(format!(r"\\{}", rest.get(4..)?))
        }
        _ => None,
    }
}

#[cfg(all(feature = "clipboard-system", not(target_arch = "wasm32"), not(all(unix, not(target_os = "macos")))))]
pub(super) fn trim_cr(path: PathBuf) -> PathBuf {
    match path.to_str() {
        Some(text) if text.ends_with('\r') => PathBuf::from(text.trim_end_matches('\r')),
        _ => path,
    }
}

#[cfg(test)]
mod tests {
    use super::super::types::ClipboardLimits;
    use super::{parse_gnome_copied_files, parse_uri_list, uri_path};

    const MAX: usize = ClipboardLimits::DEFAULT.files;

    fn uri_paths(list: &[u8]) -> Vec<String> {
        parse_uri_list(list, MAX).into_iter().map(|p| p.to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn a_uri_list_names_the_local_files_of_its_lines() {
        // CRLF or LF, comment lines and blank lines.
        assert_eq!(uri_paths(b"# copied\r\nfile:///home/a/one.svg\r\n\r\nfile:///home/a/two.png\n"), ["/home/a/one.svg", "/home/a/two.png"]);
        assert_eq!(uri_paths(b"file:///a.svg"), ["/a.svg"]);
        // Percent escapes are decoded once; `+` and an escaped `#` are part of the name.
        assert_eq!(uri_paths(b"file:///home/a/red%20image.png"), ["/home/a/red image.png"]);
        assert_eq!(uri_paths(b"file:///home/a/caf%C3%A9.svg\nfile:///home/a/caf\xC3\xA9.svg"), ["/home/a/café.svg", "/home/a/café.svg"]);
        assert_eq!(uri_paths(b"file:///a/%231+2.svg"), ["/a/#1+2.svg"]);
        assert_eq!(uri_paths(b"file:///a/100%2525.svg"), ["/a/100%25.svg"]);
        // No host, `localhost` in any case, and the short form name this machine; a fragment is
        // left out.
        assert_eq!(
            uri_paths(b"file://localhost/a.svg\nFILE://LocalHost/b.svg\nfile:/c.svg\nfile:///d.svg#page=2"),
            ["/a.svg", "/b.svg", "/c.svg", "/d.svg"]
        );
        // Other hosts and schemes, relative paths, queries, bad escapes, an escaped NUL, a name
        // that is not UTF-8 once decoded and a line that is not UTF-8 name no file.
        for uri in [
            &b"https://example.com/a.svg"[..],
            b"file:a.svg",
            b"file://",
            b"file://localhost",
            b"file:///a.svg?x=1",
            b"file:///a%2",
            b"file:///a%zz.svg",
            b"file:///a%00b.svg",
            b"file:///a%FF.svg",
            b"file:///a\xFF.svg",
            b"/home/a/one.svg",
            b"#file:///a.svg",
        ] {
            assert!(parse_uri_list(uri, MAX).is_empty(), "{}", String::from_utf8_lossy(uri));
        }
        assert_eq!(uri_path("file://server/a.svg", false), None, "another host off Windows");
        // The files beside a URI that names none are kept.
        assert_eq!(uri_paths(b"https://example.com/a.svg\r\nfile:///b.svg\r\n"), ["/b.svg"]);
        assert!(parse_uri_list(b"", MAX).is_empty());
    }

    #[test]
    fn a_uri_list_longer_than_the_limit_stops_one_past_it() {
        assert_eq!(MAX, 10_000);
        let list = |n: usize| (0..n).map(|i| format!("# file {i}\r\nfile:///f{i}.svg\r\n")).collect::<String>();
        // Comment lines don't count.
        assert_eq!(parse_uri_list(list(MAX).as_bytes(), MAX).len(), MAX);
        assert_eq!(parse_uri_list(list(MAX + 1).as_bytes(), MAX).len(), MAX + 1);
        assert_eq!(parse_uri_list(list(5 * MAX).as_bytes(), MAX).len(), MAX + 1);
    }

    #[test]
    fn a_uri_list_counts_only_local_paths_toward_the_limit() {
        let list = b"file:a.svg\nfile:///a.svg\nhttps://example.com/a.svg\nfile:///b.svg\nfile:///bad%zz\nfile:///c.svg\nfile:///d.svg\n";
        let paths = parse_uri_list(list, 2);
        assert_eq!(paths, ["/a.svg", "/b.svg", "/c.svg"].map(std::path::PathBuf::from));
        assert_eq!(parse_uri_list(list, 4).len(), 4);
        assert_eq!(parse_uri_list(list, 0), [std::path::PathBuf::from("/a.svg")]);
    }

    // A Windows network path goes out as `file://server/share/f` and comes back as the same path, as does the
    // four-slash form other apps write and a server named `localhost` goes out as; a drive path keeps its drive, and a
    // verbatim path comes back in its plain form.
    #[cfg(all(feature = "clipboard-system", not(target_arch = "wasm32")))]
    #[test]
    fn a_windows_network_path_round_trips_through_a_uri_list() {
        use std::path::PathBuf;
        let files =
            [r"\\server\share\a b.svg", r"C:\Users\a.svg", r"\\localhost\share\f", r"\\LocalHost\share\f", r"\\?\C:\x", r"\\?\UNC\server\share\f"]
                .map(PathBuf::from);
        let back: Vec<_> = super::uri_list(&files, true).lines().map(|uri| uri_path(uri, true)).collect();
        assert_eq!(
            back,
            ["//server/share/a b.svg", "C:/Users/a.svg", "//localhost/share/f", "//LocalHost/share/f", "C:/x", "//server/share/f"]
                .map(|path| Some(PathBuf::from(path)))
        );
        assert_eq!(uri_path("file:////server/share/f", true), Some(PathBuf::from("//server/share/f")));
    }

    #[test]
    fn a_uri_list_preserves_a_decoded_trailing_carriage_return() {
        assert_eq!(uri_paths(b"file:///a%0D\r\nfile:///b%0D\n"), ["/a\r", "/b\r"]);
    }

    #[test]
    fn gnome_files_list_names_its_files_after_copy_or_cut() {
        let paths = |list: &[u8]| parse_gnome_copied_files(list, MAX).into_iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>();
        assert_eq!(paths(b"copy\nfile:///a.svg\nfile:///b%20c.png"), ["/a.svg", "/b c.png"]);
        assert_eq!(paths(b"cut\r\nfile:///a.svg\r\n"), ["/a.svg"]);
        // Another first line, none, or no files.
        for list in [&b"move\nfile:///a.svg"[..], b"file:///a.svg\nfile:///b.svg", b"copy", b"", b"Copy\nfile:///a.svg"] {
            assert!(parse_gnome_copied_files(list, MAX).is_empty(), "{}", String::from_utf8_lossy(list));
        }
    }

    // The limit's count of the longest paths (4,095 bytes), every byte that may be escaped written
    // as `%XX` and the host named, fits in the bytes a file-list read takes, also for a limit of the
    // caller above the default.
    #[cfg(all(feature = "clipboard-system", unix, not(target_os = "macos"), not(target_arch = "wasm32")))]
    #[test]
    fn the_file_list_read_holds_the_limit_of_escaped_longest_paths() {
        let path = format!("/{}{}", format!("{}/", " ".repeat(254)).repeat(16), " ".repeat(14));
        assert_eq!(path.len(), 4095);
        // Every byte escaped: the slashes too.
        let uri = format!("file://localhost{}\r\n", path.replace(' ', "%20").replace('/', "%2F").replacen("%2F", "/", 1));
        let list = format!("copy\r\n{}", uri.repeat(MAX));
        assert!(list.len() as u64 <= super::file_list_bytes(MAX), "{} > {}", list.len(), super::file_list_bytes(MAX));
        assert_eq!(parse_gnome_copied_files(list.as_bytes(), MAX).len(), MAX);
        let above = 4 * MAX;
        let bytes = ("copy\r\n".len() + uri.len() * above) as u64;
        assert!(bytes <= super::file_list_bytes(above), "{bytes} > {}", super::file_list_bytes(above));
        assert_eq!(super::file_list_bytes(1), super::file_list_bytes(MAX), "a lower limit still reads the default's list");
        // A count of 32 bits cannot reach the limit of the product.
        #[cfg(target_pointer_width = "64")]
        assert_eq!(super::file_list_bytes(usize::MAX), u64::MAX);
    }
}
