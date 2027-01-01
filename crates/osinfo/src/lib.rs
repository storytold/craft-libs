//! Bounded parser and directory browser for `libosinfo` (`osinfo-db`) XML installer catalogs.
//!
//! Copyright (c) 2026 BoxCraft contributors.
//! Extracted from BoxCraft, licensed under MIT OR Apache-2.0.
//!
//! Reads only the standard `os/<vendor>/*.xml` layout, performs no network I/O, and never
//! interprets device metadata or installation scripts.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use craft_http_url::Url;
use craft_xml::{Doctype, Limits, Options};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;

/// Maximum size of a single osinfo XML file (256 KiB).
pub const MAX_FILE_BYTES: usize = 256 * 1024;

/// Maximum cumulative XML bytes read while browsing an osinfo-db directory (32 MiB).
pub const MAX_TOTAL_BYTES: usize = 32 * 1024 * 1024;

/// Maximum directory entries or deduplicated media references kept while browsing.
pub const MAX_ENTRIES: usize = 12_000;

/// CPU architecture advertised by an osinfo `<media>` element.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum Architecture {
    X86,
    X86_64,
    Aarch64,
}

impl Architecture {
    const fn sort_key(self) -> &'static str {
        match self {
            Self::X86 => "x86",
            Self::X86_64 => "x86_64",
            Self::Aarch64 => "aarch64",
        }
    }
}

/// One installer media entry extracted from an osinfo-db XML document.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct MediaReference {
    pub name: String,
    pub arch: Architecture,
    pub url: String,
    pub distro: String,
    pub flavor: String,
    pub release_date: String,
}

/// Failure while parsing or browsing an osinfo-db catalog.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("missing osinfo-db `os` directory")]
    MissingOsDirectory,
    #[error("osinfo catalog exceeds the browse limit")]
    LimitExceeded,
    #[error("invalid osinfo XML: {0}")]
    Xml(String),
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// Sort media references so the newest release of each `(distro, flavor, arch)` appears first.
pub fn sort_for_browse(references: &mut [MediaReference]) {
    let mut latest: BTreeMap<(String, String, &'static str), String> = BTreeMap::new();
    for r in references.iter().filter(|r| !r.release_date.is_empty()) {
        latest
            .entry((r.distro.clone(), r.flavor.clone(), r.arch.sort_key()))
            .and_modify(|date| {
                if r.release_date > *date {
                    date.clone_from(&r.release_date);
                }
            })
            .or_insert_with(|| r.release_date.clone());
    }
    let is_latest = |r: &MediaReference| latest.get(&(r.distro.clone(), r.flavor.clone(), r.arch.sort_key())) == Some(&r.release_date);
    references.sort_by_cached_key(|a| (std::cmp::Reverse(is_latest(a)), std::cmp::Reverse(a.release_date.clone()), a.name.clone(), a.url.clone()));
}

/// Browse an extracted `osinfo-db` folder containing `os/<vendor>/*.xml`.
pub fn browse_directory(directory: &Path) -> Result<Vec<MediaReference>, Error> {
    let os = directory.join("os");
    if !os.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err(Error::MissingOsDirectory);
    }
    let mut entries = 0usize;
    let mut bytes = 0usize;
    let mut result: BTreeMap<(String, &'static str, String), MediaReference> = BTreeMap::new();
    for vendor in fs::read_dir(os)? {
        let vendor = vendor?;
        bump_entries(&mut entries)?;
        if !vendor.file_type()?.is_dir() {
            continue;
        }
        for source in fs::read_dir(vendor.path())? {
            let source = source?;
            bump_entries(&mut entries)?;
            if !source.file_type()?.is_file() || source.path().extension().is_none_or(|ext| ext != "xml") {
                continue;
            }
            let mut input = Vec::new();
            File::open(source.path())?.take((MAX_FILE_BYTES + 1) as u64).read_to_end(&mut input)?;
            bytes = bytes.saturating_add(input.len());
            if input.len() > MAX_FILE_BYTES || bytes > MAX_TOTAL_BYTES {
                return Err(Error::LimitExceeded);
            }
            for media in parse_xml(&input)? {
                let key = (media.name.clone(), media.arch.sort_key(), media.url.clone());
                if !result.contains_key(&key) {
                    if result.len() >= MAX_ENTRIES {
                        return Err(Error::LimitExceeded);
                    }
                    result.insert(key, media);
                }
            }
        }
    }
    Ok(result.into_values().collect())
}

fn bump_entries(entries: &mut usize) -> Result<(), Error> {
    *entries += 1;
    if *entries > MAX_ENTRIES { Err(Error::LimitExceeded) } else { Ok(()) }
}

/// Parse one osinfo-db XML document into supported HTTPS installer media references.
pub fn parse_xml(input: &[u8]) -> Result<Vec<MediaReference>, Error> {
    if input.len() > MAX_FILE_BYTES {
        return Err(Error::LimitExceeded);
    }
    let mut options = Options::default().strict().with_limits(Limits {
        max_input: MAX_FILE_BYTES,
        max_depth: 24,
        max_nodes: 16_000,
        max_elements: 8_000,
        max_attrs: 32,
        max_attrs_total: 8_000,
    });
    options.doctype = Doctype::Reject;
    let database = options.parse(input).map_err(|e| Error::Xml(e.to_string()))?;
    let mut result = Vec::new();
    for os in database.children("os") {
        let Some(name) = os.child_text("name").filter(|s| !s.is_empty() && s.len() <= 256) else { continue };
        let distro = os.child_text("distro").filter(|s| !s.is_empty() && s.len() <= 256).unwrap_or_else(|| name.clone());
        let version = os.child_text("version").filter(|s| s.len() <= 64).unwrap_or_default();
        let release_date = os
            .child_text("release-date")
            .filter(|s| s.len() == 10 && s.bytes().enumerate().all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() }))
            .unwrap_or_default();
        for media in os.children("media") {
            let arch = match media.attr("arch") {
                Some("x86_64" | "amd64") => Architecture::X86_64,
                Some("i386" | "i486" | "i586" | "i686") => Architecture::X86,
                Some("aarch64" | "arm64") => Architecture::Aarch64,
                _ => continue,
            };
            let Some(url) = media.child_text("url").map(|s| s.trim().to_owned()).filter(|s| s.len() <= 2048 && is_https_link(s)) else {
                continue;
            };
            if result.len() >= MAX_ENTRIES {
                return Err(Error::LimitExceeded);
            }
            let flavor = media.children("variant").find_map(|v| v.attr("id")).filter(|s| s.len() <= 128).unwrap_or_default();
            let label = os
                .children("variant")
                .find(|v| v.attr("id") == Some(flavor))
                .and_then(|v| v.child_text("name"))
                .filter(|v| !v.is_empty() && v.len() <= 120);
            let title = installer_title(&name, &distro, &version, flavor, label.as_deref());
            result.push(MediaReference {
                name: title,
                arch,
                url,
                distro: distro.to_string(),
                flavor: flavor.to_owned(),
                release_date: release_date.to_string(),
            });
        }
    }
    Ok(result)
}

fn after_name_prefix<'a>(name: &str, label: &'a str) -> Option<&'a str> {
    let mut chars = label.char_indices().filter(|(_, c)| c.is_alphanumeric());
    let mut end = 0;
    for wanted in name.chars().filter(|c| c.is_alphanumeric()) {
        let (i, got) = chars.next()?;
        if !got.eq_ignore_ascii_case(&wanted) {
            return None;
        }
        end = i + got.len_utf8();
    }
    let remaining = &label[end..];
    (end > 0 && !remaining.starts_with(char::is_alphanumeric)).then_some(remaining)
}

/// Format a human-readable installer title from osinfo OS name, distro, version, variant id, and
/// optional variant display name without repeating the OS name prefix.
pub fn installer_title(name: &str, distro: &str, version: &str, flavor: &str, label: Option<&str>) -> String {
    let mut title = match label.map(str::trim).filter(|label| !label.is_empty()) {
        None => name.to_owned(),
        Some(label) if name.contains(label) => name.to_owned(),
        Some(label) if let Some(detail) = after_name_prefix(name, label) => {
            if detail.trim().is_empty() {
                name.to_owned()
            } else {
                format!("{name} {}", detail.trim_start())
            }
        }
        Some(label)
            if after_name_prefix(distro, label).is_some()
                && !version.is_empty()
                && label.split(|c: char| !(c.is_alphanumeric() || c == '.' || c == '-')).any(|word| word == version) =>
        {
            label.to_owned()
        }
        Some(label) => format!("{name} · {label}"),
    };
    if flavor.ends_with("-netinst") && !title.to_ascii_lowercase().contains("netinst") && !title.to_ascii_lowercase().contains("network install") {
        title.push_str(" (network installer)");
    }
    title
}

fn is_https_link(url: &str) -> bool {
    if url.len() > 2048 || !url.is_ascii() || url.bytes().any(|b| b.is_ascii_control() || b.is_ascii_whitespace() || b == b'\\') {
        return false;
    }
    Url::parse(url).is_ok_and(|parsed| parsed.tls)
}

#[cfg(test)]
mod tests {
    use super::{Architecture, Error, MAX_FILE_BYTES, after_name_prefix, browse_directory, installer_title, parse_xml, sort_for_browse};
    use std::fs;

    #[test]
    fn installer_titles_keep_editions_without_repeating_the_os_name() {
        assert_eq!(
            installer_title("Alpine Linux 3.24", "alpinelinux", "3.24", "standard", Some("Alpinelinux 3.24 Standard")),
            "Alpine Linux 3.24 Standard",
        );
        assert_eq!(
            installer_title("NixOS 26.05", "nixos", "26.05", "graphical", Some("NixOS 26.05 (graphical installation CD)")),
            "NixOS 26.05 (graphical installation CD)",
        );
        assert_eq!(
            installer_title("Fedora Linux 44", "fedora", "44", "server-netinst", Some("Fedora Server 44")),
            "Fedora Server 44 (network installer)",
        );
        assert_eq!(installer_title("Fedora Linux 44", "fedora", "44", "server", Some("Fedora Server 44")), "Fedora Server 44");
        assert_eq!(installer_title("OpenBSD 7.9", "openbsd", "7.9", "", None), "OpenBSD 7.9");
        assert!(after_name_prefix("Alpine Linux 3.2", "Alpinelinux 3.24 Standard").is_none());
    }

    #[test]
    fn exposes_only_supported_https_media_without_resolving_links() {
        let dir = tempfile::tempdir().unwrap();
        let vendor = dir.path().join("os/example.org");
        fs::create_dir_all(&vendor).unwrap();
        fs::write(
            vendor.join("demo.xml"),
            br#"<libosinfo><os id="http://example.org/demo">
          <name>Example OS</name>
          <media arch="aarch64"><url>https://example.org/installer.iso</url></media>
          <media arch="x86_64"><url>http://example.org/installer.iso</url></media>
          <media arch="x86_64"><url>https://user@example.org/installer.iso</url></media>
          <media arch="x86_64"><url>file:///tmp/installer.iso</url></media>
          <media arch="s390x"><url>https://example.org/unsupported.iso</url></media>
          <tree arch="x86_64"><url>https://example.org/not-media</url></tree>
        </os></libosinfo>"#,
        )
        .unwrap();
        let refs = browse_directory(dir.path()).unwrap();
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].arch, Architecture::Aarch64);
        assert_eq!(refs[0].url, "https://example.org/installer.iso");
    }

    #[test]
    fn newest_release_of_each_flavor_precedes_older_media() {
        let mut refs = parse_xml(
            br#"<libosinfo>
            <os id="https://example.org/old">
                <name>Example OS 9</name><distro>example</distro><release-date>2025-12-01</release-date>
                <media arch="aarch64"><variant id="desktop"/><url>https://example.org/desktop-9.iso</url></media>
            </os>
            <os id="https://example.org/new">
                <name>Example OS 10</name><distro>example</distro><release-date>2026-10-01</release-date>
                <variant id="desktop"><name>Desktop</name></variant>
                <media arch="aarch64"><variant id="desktop"/><url>https://example.org/desktop-10.iso</url></media>
            </os>
            <os id="https://example.org/server">
                <name>Example Server 8</name><distro>example</distro><release-date>2025-01-01</release-date>
                <media arch="aarch64"><variant id="server"/><url>https://example.org/server-8.iso</url></media>
            </os>
        </libosinfo>"#,
        )
        .unwrap();
        sort_for_browse(&mut refs);
        assert_eq!(refs[0].name, "Example OS 10 · Desktop");
        assert!(refs[1].url.ends_with("server-8.iso"));
        assert!(refs[2].url.ends_with("desktop-9.iso"));
    }

    #[test]
    fn rejects_dtd_and_over_budget_xml() {
        assert!(matches!(
            parse_xml(br#"<!DOCTYPE libosinfo [<!ENTITY a SYSTEM 'file:///tmp/secret'>]><libosinfo>&a;</libosinfo>"#),
            Err(Error::Xml(_))
        ));
        let dir = tempfile::tempdir().unwrap();
        let vendor = dir.path().join("os/example.org");
        fs::create_dir_all(&vendor).unwrap();
        fs::write(vendor.join("oversize.xml"), vec![b' '; MAX_FILE_BYTES + 1]).unwrap();
        assert!(matches!(browse_directory(dir.path()), Err(Error::LimitExceeded)));

        // Oversized <distro> falls back to bounded <name> instead of amplifying memory across media entries.
        let huge_distro = "x".repeat(4096);
        let xml = format!(
            "<libosinfo><os id=\"https://example.org/huge\"><name>Demo OS</name><distro>{huge_distro}</distro>\
             <media arch=\"x86_64\"><url>https://example.org/a.iso</url></media>\
             <media arch=\"aarch64\"><url>https://example.org/b.iso</url></media></os></libosinfo>"
        );
        let refs = parse_xml(xml.as_bytes()).unwrap();
        assert_eq!(refs.len(), 2);
        assert!(refs.iter().all(|r| r.distro == "Demo OS"));
    }
}
