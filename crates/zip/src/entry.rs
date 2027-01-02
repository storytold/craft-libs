//! Validation and sanitization of ZIP archive entry paths.
//!
//! Rejects zip-slip path traversal vectors:
//! - Parent traversal components (`..`)
//! - Leading directory separators (`/` or `\`), indicating absolute paths
//! - Windows drive prefixes (`C:`, `D:`, etc.) at the start or within components
//! - Null bytes (`\0`)
//!
//! Checks slice tokens directly without allocating memory.

/// Whether `path` contains any path-traversal components or zip-slip vectors.
///
/// Rejects:
/// - Parent directory traversal (`..`) in any path segment
/// - Null bytes (`\0`)
/// - Leading separators (`/` or `\`)
/// - Windows drive letters (`C:`, etc.) at the start or in any component
///
/// This check inspects slice tokens directly without allocating heap memory.
pub fn has_traversal_component(path: &str) -> bool {
    has_traversal_component_bytes(path.as_bytes())
}

/// Byte-level check for path-traversal components without allocating heap memory.
pub fn has_traversal_component_bytes(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return false;
    }
    if bytes.contains(&0) {
        return true;
    }
    // Reject leading separators: '/' or '\'
    if bytes.starts_with(b"/") || bytes.starts_with(b"\\") {
        return true;
    }
    // Tokenize by '/' and '\' directly on byte slices
    let mut rest = bytes;
    while !rest.is_empty() {
        let pos = rest.iter().position(|&b| b == b'/' || b == b'\\').unwrap_or(rest.len());
        let token = &rest[..pos];

        // Parent traversal component
        if token == b".." {
            return true;
        }

        // Windows drive prefix: e.g. "C:" or "C:test.txt" or in any component
        if token.len() >= 2 && token[0].is_ascii_alphabetic() && token[1] == b':' {
            return true;
        }

        if pos == rest.len() {
            break;
        }
        rest = &rest[pos + 1..];
    }
    false
}

/// Sanitize and validate an entry path, rejecting any zip-slip traversal vectors.
///
/// Returns `None` if `path` is empty or contains parent traversal components (`..`),
/// null bytes, or Windows drive prefixes (`C:`).
/// Strips leading separators (`/` or `\`) to ensure the path is relative.
pub fn sanitize_path(path: &str) -> Option<&str> {
    let trimmed = path.trim_start_matches(['/', '\\']);
    if trimmed.is_empty() || has_traversal_component(trimmed) { None } else { Some(trimmed) }
}

/// The name by which `zip` indexes a central directory record: the last Info-ZIP Unicode Path field
/// (0x7075) in `extra` that is UTF-8 and holds the checksum of `header_name`, else `header_name`.
pub(crate) fn indexed_name<'a>(header_name: &'a [u8], extra: &'a [u8]) -> &'a [u8] {
    let mut name = header_name;
    let mut header_crc = None;
    let mut rest = extra;
    while let [id0, id1, len0, len1, tail @ ..] = rest {
        let Some((data, next)) = tail.split_at_checked(usize::from(u16::from_le_bytes([*len0, *len1]))) else { break };
        if u16::from_le_bytes([*id0, *id1]) == 0x7075
            && let [_version, c0, c1, c2, c3, content @ ..] = data
            && std::str::from_utf8(content).is_ok()
        {
            let expected = *header_crc.get_or_insert_with(|| {
                let mut crc = flate2::Crc::new();
                crc.update(header_name);
                crc.sum()
            });
            if u32::from_le_bytes([*c0, *c1, *c2, *c3]) == expected {
                name = content;
            }
        }
        rest = next;
    }
    name
}

/// A stored archive of empty entries, each with a header name and a Unicode Path field: the path
/// it holds and whether its checksum is that of the header name.
#[cfg(test)]
pub(crate) fn entries_with_unicode_paths(entries: &[(&str, Option<(&str, bool)>)]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, unicode) in entries {
        let mut options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored).into_full_options();
        if let Some((path, valid)) = unicode {
            let mut crc = flate2::Crc::new();
            crc.update(name.as_bytes());
            let sum = if *valid { crc.sum() } else { !crc.sum() };
            let data = [&[1u8][..], &sum.to_le_bytes(), path.as_bytes()].concat();
            options.add_extra_field(0x7075, data, false).unwrap();
        }
        writer.start_file(*name, options).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

/// Whether a central-directory record is a directory: its name ends in `/` or `\`, a Unix (3) or
/// macOS (19) host stores a Unix mode of type directory, or an MS-DOS (0), NTFS (10) or VFAT (14)
/// host sets the MS-DOS directory attribute (`0x10`). Other hosts' attribute bits are not read.
pub(crate) fn is_directory_record(name: &[u8], host: u8, external_attributes: u32) -> bool {
    matches!(name.last(), Some(b'/' | b'\\'))
        || (matches!(host, 3 | 19) && (external_attributes >> 16) & 0o170000 == 0o040000)
        || (matches!(host, 0 | 10 | 14) && external_attributes & 0x10 != 0)
}

/// Whether `file` is empty and has no compressed data, not even the two bytes of an empty DEFLATE stream.
///
/// Some writers mark an empty file or folder as deflated and store nothing for it. There is nothing to
/// unpack, and a decoder would report a stream that is cut off. An empty entry that is encrypted or uses a
/// method other than stored and DEFLATE is not such an entry.
pub(crate) fn zip_file_has_no_data<R: std::io::Read + ?Sized>(file: &zip::read::ZipFile<'_, R>) -> bool {
    !file.encrypted()
        && matches!(file.compression(), zip::CompressionMethod::Stored | zip::CompressionMethod::Deflated)
        && (file.size(), file.compressed_size(), file.crc32()) == (0, 0, 0)
}

/// [`is_directory_record`] for an entry of a parsed archive.
pub(crate) fn zip_file_is_dir<R: std::io::Read + ?Sized>(file: &zip::read::ZipFile<'_, R>) -> bool {
    let host = match file.system() {
        zip::System::Dos => 0,
        zip::System::Unix => 3,
        zip::System::WindowsNTFS => 10,
        zip::System::VFAT => 14,
        zip::System::OsDarwin => 19,
        _ => u8::MAX,
    };
    is_directory_record(file.name_raw(), host, file.external_attributes())
}

/// An archive of one empty stored entry named `name`, with its central record's host byte and
/// external attributes replaced.
#[cfg(test)]
pub(crate) fn single_entry_with_attributes(name: &str, host: u8, external_attributes: u32) -> Vec<u8> {
    let mut writer = crate::Writer::new();
    writer.add(name, b"", crate::Compression::Stored).unwrap();
    let mut bytes = writer.finish().unwrap();
    let central = bytes.windows(4).position(|window| window == b"PK\x01\x02").unwrap();
    bytes[central + 5] = host;
    bytes[central + 38..central + 42].copy_from_slice(&external_attributes.to_le_bytes());
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_parent_traversal() {
        let paths: Vec<&str> = include_str!("../tests/fixtures/paths/parent-traversal.txt").lines().collect();
        assert_eq!(paths.len(), 10);
        for path in paths {
            assert!(has_traversal_component(path), "{path}");
        }
    }

    #[test]
    fn detects_absolute_and_leading_separators() {
        assert!(has_traversal_component("/etc/passwd"));
        assert!(has_traversal_component(r"\windows\system32"));
        assert!(has_traversal_component("//server/share"));
        assert!(has_traversal_component(r"\\server\share"));
        assert!(has_traversal_component("/"));
        assert!(has_traversal_component("\\"));
    }

    #[test]
    fn sanitizes_leading_separators() {
        assert_eq!(sanitize_path("/etc/passwd"), Some("etc/passwd"));
        assert_eq!(sanitize_path(r"\windows\system32"), Some(r"windows\system32"));
        assert_eq!(sanitize_path("//server/share"), Some("server/share"));
        assert_eq!(sanitize_path(r"\\server\share"), Some(r"server\share"));
        assert_eq!(sanitize_path("/"), None);
        assert_eq!(sanitize_path("\\"), None);
    }

    #[test]
    fn detects_windows_drive_letters() {
        assert!(has_traversal_component("C:/test.txt"));
        assert!(has_traversal_component(r"C:\test.txt"));
        assert!(has_traversal_component("c:/test.txt"));
        assert!(has_traversal_component(r"c:\windows\system32"));
        assert!(has_traversal_component("D:test.txt"));
        assert!(has_traversal_component("foo/C:/bar"));
        assert!(has_traversal_component(r"foo\D:\bar"));
    }

    #[test]
    fn detects_null_bytes() {
        assert!(has_traversal_component("foo\0bar"));
        assert!(has_traversal_component("\0"));
        assert!(has_traversal_component_bytes(b"foo/bar\x00baz"));
    }

    #[test]
    fn accepts_safe_relative_paths() {
        assert!(!has_traversal_component("mimetype"));
        assert!(!has_traversal_component("dir/file.txt"));
        assert!(!has_traversal_component(r"dir\file.txt"));
        assert!(!has_traversal_component("dir/"));
        assert!(!has_traversal_component("a/b/c/d.bin"));
        assert!(!has_traversal_component("."));
        assert!(!has_traversal_component("./file.txt"));
        assert!(!has_traversal_component("foo..bar"));
        assert!(!has_traversal_component("..foo"));
        assert!(!has_traversal_component("foo.."));
        assert!(!has_traversal_component(""));
    }

    #[test]
    fn sanitize_path_validation() {
        assert_eq!(sanitize_path("../../etc/passwd"), None);
        assert_eq!(sanitize_path(r"..\..\windows\system32"), None);
        assert_eq!(sanitize_path("C:/test.txt"), None);
        assert_eq!(sanitize_path("/etc/shadow"), Some("etc/shadow"));
        assert_eq!(sanitize_path(""), None);
        assert_eq!(sanitize_path("safe/path.txt"), Some("safe/path.txt"));
        assert_eq!(sanitize_path("mimetype"), Some("mimetype"));
    }
}
