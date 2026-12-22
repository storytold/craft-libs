//! Families made in an app rather than taken from an index: installed from bytes, replaced as the
//! app builds them again, and removed, with no network.
//!
//! A family is an entry of the manifest like any other, under the app's own source
//! ([`own_source`], `own:<app>`), in the folder `own-<app>-<family>-<hash of both>`. Each file
//! is named `<face>-<hash of the face>-<first 16 digits of its sha256>.<ttf or otf>`, where the
//! face is the PostScript name, or the style name without one. So builds of one face share the
//! start of their names and none overwrites another. An update moves the new files in, writes the
//! manifest, then takes the older files out: the manifest lists the old build or the new one, and
//! the files it lists are there the whole time, except a damaged one while it is repaired.
//!
//! A crash between the steps, or a file another program keeps Windows from moving, leaves a file
//! the manifest doesn't list. The family's next install or removal takes it out: its name holds
//! the start of its own sha256, which tells it from a file someone else put in the folder. Until
//! then the font catalog prefers the build the manifest lists.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::folder::{BeforeMove, Folder, go_on};
use super::os_fonts::file_id;
use super::transaction::staged_out;
use super::{Commit, Error, FontStore, InstalledFamily, InstalledFile, Stage, io, sha256_hex};
use crate::index::MAX_FILE_BYTES;
use crate::preflight::{FontBinaryFormat, FontPreflightError, inspect_font};
use crate::source::{check_str, hashed_slug};

/// Most files of one family an app installs with [`FontStore::install_own_family`].
pub const MAX_OWN_FILES: usize = 256;
/// Most bytes of one family an app installs with [`FontStore::install_own_family`], all its files
/// together. Each file is at most [`MAX_FILE_BYTES`].
pub const MAX_OWN_FAMILY_BYTES: u64 = 512 << 20;

const OWN: &str = "own:";
const MAX_APP: usize = 32;
/// Digits of a file's sha256 in its name.
const NAME_HASH: usize = 16;
/// Digits of the hash of its face's name in a file's name.
const FACE_HASH: usize = 8;
/// Characters of the face's name in a file's name.
const MAX_STEM: usize = 64;

/// Why [`FontStore::install_own_family`] refused a family before changing anything. `file` counts
/// the given files from 0; the messages count from 1.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum OwnFontError {
    /// The app's name isn't 1 to 32 lowercase ASCII letters, digits and hyphens.
    #[error("{0:?} is not an app name the font store can use")]
    App(String),
    /// No files were given.
    #[error("the family has no font files")]
    NoFiles,
    /// More than [`MAX_OWN_FILES`] files, or [`MAX_OWN_FAMILY_BYTES`] bytes.
    #[error("the family is too large to install")]
    TooLarge,
    /// A file is damaged, a collection, or not a font.
    #[error("font {} can't be installed: {error}", file + 1)]
    Font {
        /// The file.
        file: usize,
        /// What is wrong with it.
        error: FontPreflightError,
    },
    /// A file is a WOFF or WOFF2, which the font catalog doesn't list.
    #[error("font {} is a web font; install a TTF or OTF", file + 1)]
    WebFont {
        /// The file.
        file: usize,
    },
    /// A file has no family name, or one that is too long or has control characters.
    #[error("font {} has no family name that can be used", file + 1)]
    FamilyName {
        /// The file.
        file: usize,
    },
    /// The files are of two families.
    #[error("the fonts belong to two families, {first} and {other}")]
    Families {
        /// The first file's family.
        first: String,
        /// The other family.
        other: String,
    },
    /// Two files have the same PostScript name, or the same style name where they have none.
    #[error("fonts {} and {} are the same face", first + 1, second + 1)]
    SameFace {
        /// The earlier file.
        first: usize,
        /// The later one.
        second: usize,
    },
    /// A family of this name is installed from another source.
    #[error("a family named {family} is already installed from {installed_from}")]
    NameInUse {
        /// The installed family's name.
        family: String,
        /// The ID of the source it was installed from.
        installed_from: String,
    },
    /// A file the app didn't install is where one of the fonts goes (an earlier build the user
    /// changed there, say), or a link is in the place of the family's folder.
    #[error("{} is in the way", .0.display())]
    InTheWay(PathBuf),
}

/// Why [`FontStore::install_own_family`] failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum OwnInstallError {
    /// The family can't be installed; nothing changed.
    #[error(transparent)]
    Refused(#[from] OwnFontError),
    /// Reading or writing the store failed; the build installed before stays.
    #[error(transparent)]
    Store(#[from] Error),
    /// The store has the new build, but the family's copies in the OS user font folder couldn't be
    /// updated: the earlier copies stay, and [`FontStore::pending_files`] lists the new files.
    /// Installing the build again, or [`FontStore::make_available`], tries again.
    #[error("the family is installed, but its copies for other programs weren't updated: {0}")]
    Copies(#[source] Error),
}

/// The source ID of the families `app` makes: `own:<app>`, for [`FontStore::installed_family`],
/// [`FontStore::remove_family`] and the other calls that take a source. `app` is 1 to 32
/// lowercase ASCII letters, digits and hyphens, the same at every call.
pub fn own_source(app: &str) -> Result<String, OwnFontError> {
    let fits = (1..=MAX_APP).contains(&app.len()) && app.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if fits { Ok(format!("{OWN}{app}")) } else { Err(OwnFontError::App(app.chars().take(MAX_APP).collect())) }
}

/// Whether `source` is an app's own ([`own_source`]).
pub(super) fn is_own_source(source: &str) -> bool {
    source.starts_with(OWN)
}

/// A checked file of a family about to be installed.
struct OwnFile<'a> {
    bytes: &'a [u8],
    entry: InstalledFile,
}

/// The family name of `files` and each file with its manifest entry, or why they can't be one
/// installed family.
fn read_family<'a>(files: &[&'a [u8]]) -> Result<(String, Vec<OwnFile<'a>>), OwnFontError> {
    let total = files.iter().fold(0u64, |sum, f| sum.saturating_add(f.len() as u64));
    if files.len() > MAX_OWN_FILES || total > MAX_OWN_FAMILY_BYTES {
        return Err(OwnFontError::TooLarge);
    }
    let mut family: Option<String> = None;
    let mut faces: Vec<String> = Vec::new();
    let mut read = Vec::new();
    for (file, &bytes) in files.iter().enumerate() {
        let font = inspect_font(bytes).map_err(|error| OwnFontError::Font { file, error })?;
        if !matches!(font.preflight.format, FontBinaryFormat::TrueType | FontBinaryFormat::OpenTypeCff) {
            return Err(OwnFontError::WebFont { file });
        }
        let name = font.family.filter(|n| check_str("a family name", n).is_ok()).map(|n| n.trim().to_string());
        let name = name.filter(|n| !n.is_empty()).ok_or(OwnFontError::FamilyName { file })?;
        match &family {
            None => family = Some(name),
            Some(first) if first.to_lowercase() != name.to_lowercase() => {
                return Err(OwnFontError::Families { first: first.clone(), other: name });
            }
            Some(_) => {}
        }
        let postscript = font.postscript_name;
        let identity = postscript.as_deref().or(font.style.as_deref()).unwrap_or_default();
        let face = identity.to_lowercase();
        if let Some(first) = faces.iter().position(|f| *f == face) {
            return Err(OwnFontError::SameFace { first, second: file });
        }
        faces.push(face);
        let sha256 = sha256_hex(bytes);
        let name = file_name(identity, &sha256, font.preflight.format.extension());
        let entry = InstalledFile {
            path: name.clone(),
            name,
            size: bytes.len() as u64,
            sha256,
            commit: String::new(),
            postscript: postscript.into_iter().collect(),
        };
        read.push(OwnFile { bytes, entry });
    }
    read.sort_by(|a, b| a.entry.name.cmp(&b.entry.name));
    Ok((family.ok_or(OwnFontError::NoFiles)?, read))
}

/// The file name of a build of the face `identity`, its PostScript or style name. The face's name
/// is cut to `MAX_STEM` ASCII letters, digits, hyphens and underscores (`font` when none is left);
/// its hash, which ignores case, tells faces apart that look alike then.
fn file_name(identity: &str, sha256: &str, extension: &str) -> String {
    let stem: String = identity.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).take(MAX_STEM).collect();
    let stem = if stem.is_empty() { "font" } else { &stem };
    let face: String = sha256_hex(identity.to_lowercase().as_bytes()).chars().take(FACE_HASH).collect();
    let hash: String = sha256.chars().take(NAME_HASH).collect();
    format!("{stem}-{face}-{hash}.{extension}")
}

/// Whether two names from [`file_name`] are builds of one face: only the last hash differs.
pub(super) fn same_face(a: &str, b: &str) -> bool {
    a.rsplit_once('-').zip(b.rsplit_once('-')).is_some_and(|((a, _), (b, _))| a.eq_ignore_ascii_case(b))
}

/// Whether the file at `path` is one [`FontStore::install_own_family`] wrote and nothing changed
/// since: its name holds the start of its own sha256. An error when its name has a hash and it
/// can't be read.
fn is_own_file(path: &Path) -> std::io::Result<bool> {
    let hash = path
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_suffix(".ttf").or_else(|| n.strip_suffix(".otf")))
        .and_then(|n| n.rsplit_once('-'))
        .map(|(_, hash)| hash)
        .filter(|h| h.len() == NAME_HASH && h.bytes().all(|b| b.is_ascii_hexdigit()));
    let Some(hash) = hash else { return Ok(false) };
    Ok(regular_file_sha256(path)?.is_some_and(|sha| sha.starts_with(hash)))
}

/// The sha256 of the regular file at `path`; `None` for a link, or a file larger than an install
/// allows.
fn regular_file_sha256(path: &Path) -> std::io::Result<Option<String>> {
    let meta = std::fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        return Ok(None);
    }
    std::fs::read(path).map(|bytes| Some(sha256_hex(&bytes)))
}

/// Whether a link is at `path`, a Windows junction included.
pub(super) fn is_link(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

/// A file [`old_files`] found.
pub(super) struct OldFile {
    pub(super) name: OsString,
    /// Why the file couldn't be read, so that nothing tells whether it is the store's.
    pub(super) checked: std::io::Result<()>,
}

/// The files in `folder` that aren't in `keep` and are of builds before it: the ones `before`
/// lists, and the ones an update left there ([`is_own_file`]). None in a folder that isn't there.
pub(super) fn old_files(folder: &Path, keep: &[InstalledFile], before: &[InstalledFile]) -> std::io::Result<Vec<OldFile>> {
    // Where names that differ in case are one file, the listed file can show either.
    let same_file = |a: &OsString, b: &str| file_id(&folder.join(a)).is_some_and(|id| Some(id) == file_id(&folder.join(b)));
    let is = |name: &OsString, f: &InstalledFile| name == f.name.as_str() || (name.eq_ignore_ascii_case(&f.name) && same_file(name, &f.name));
    let listed = |files: &[InstalledFile], name: &OsString| files.iter().any(|f| is(name, f));
    let entries = match std::fs::read_dir(folder) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries?,
    };
    let files = entries.flatten().filter(|e| e.file_type().is_ok_and(|t| !t.is_dir())).map(|e| e.file_name());
    let old = files.filter(|n| !listed(keep, n)).filter_map(|name| {
        let own = if listed(before, &name) { Ok(true) } else { is_own_file(&folder.join(&name)) };
        match own {
            Ok(own) => own.then_some(OldFile { name, checked: Ok(()) }),
            Err(e) => Some(OldFile { name, checked: Err(e) }),
        }
    });
    Ok(old.collect())
}

impl FontStore {
    /// Installs the family an app made, or replaces the build of it the app installed before:
    /// `files` are the whole family, each a TTF or OTF, and a style they leave out goes. `app` is
    /// the app's name in [`own_source`]. The family name is the one the fonts have, so a family
    /// the user renamed is a new one, and the app removes the old one with
    /// [`FontStore::remove_family`]. A name that differs only in case is the same family.
    ///
    /// Each file passes [`preflight_font`](crate::preflight_font). Every reader of the manifest
    /// sees the old build or the new one, whole. Files of the old build go last; one that
    /// another program keeps in place stays, unlisted, until the family's next install or removal.
    /// Installing the build that is already there repairs damaged files, finishes such a cleanup
    /// and brings the copies described below up to date.
    ///
    /// Refuses with [`OwnInstallError::Refused`], changing nothing, files that can't be one
    /// installed family, and a family name (ignoring case) installed from any other source,
    /// another app's included.
    ///
    /// No network is involved. The user's update also replaces copies in the OS user font folder.
    /// If those copies can't be updated, or an agent installs the build, the store keeps the new
    /// build, the earlier copies stay, and [`FontStore::pending_files`] lists the new files. The
    /// first gives [`OwnInstallError::Copies`]. This call blocks, so call it off the UI thread.
    pub fn install_own_family(&self, app: &str, files: &[&[u8]]) -> Result<InstalledFamily, OwnInstallError> {
        self.install_own_with(app, files, &go_on)
    }

    /// [`FontStore::install_own_family`], running `before_move` before each file moves in or out.
    fn install_own_with(&self, app: &str, files: &[&[u8]], before_move: BeforeMove<'_>) -> Result<InstalledFamily, OwnInstallError> {
        let source = own_source(app)?;
        let (family, files) = read_family(files)?;
        // One level, so that macOS copies stay side by side (`OsFontLayout::Flat`).
        let dir = hashed_slug(&format!("own {app} {}", family.to_lowercase()));
        let folder = self.dir.join(&dir);
        let entry = {
            let _lock = self.lock()?;
            let mut manifest = self.read_manifest();
            let lower = family.to_lowercase();
            if let Some(other) = manifest.families.iter().find(|f| f.source != source && f.family.to_lowercase() == lower) {
                return Err(OwnFontError::NameInUse { family: other.family.clone(), installed_from: other.source.clone() }.into());
            }
            // The fonts stay in the store: none is written, replaced or deleted through a link.
            // Files move through the folder held here, also when a link takes its place later.
            let mut held = match Folder::hold(&folder) {
                Err(_) if is_link(&folder) => return Err(OwnFontError::InTheWay(folder).into()),
                held => held.map_err(io("opening the family folder"))?,
            };
            let before = manifest.families.iter().position(|f| f.is(&source, &family)).map(|pos| manifest.families.remove(pos));
            let entry = InstalledFamily {
                family: family.clone(),
                source: source.clone(),
                dir,
                files: files.iter().map(|f| f.entry.clone()).collect(),
                available_to_all: before.as_ref().and_then(|b| b.available_to_all),
                ..InstalledFamily::empty()
            };
            let wanted: Vec<&OwnFile<'_>> =
                files.iter().filter(|f| regular_file_sha256(&folder.join(&f.entry.name)).ok().flatten().as_ref() != Some(&f.entry.sha256)).collect();
            // A listed file that changed is repaired; any other file there, or a folder, isn't the
            // store's.
            let listed = |name: &str| before.as_ref().is_some_and(|b| b.files.iter().any(|f| f.name == name));
            for f in &wanted {
                let path = folder.join(&f.entry.name);
                if std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir() || !listed(&f.entry.name)) {
                    return Err(OwnFontError::InTheWay(path).into());
                }
            }
            let install = !wanted.is_empty() || before.as_ref() != Some(&entry);
            if install {
                self.sweep_staging();
                let stage = Stage::new(&self.dir)?;
                let mut staged = Vec::with_capacity(wanted.len());
                for f in wanted {
                    staged.push((f.entry.name.clone(), stage.write(&f.entry.name, f.bytes)?));
                }
                manifest.families.push(entry.clone());
                manifest.families.sort_by_key(|f| (f.family.to_lowercase(), f.source.clone()));
                let commit = Commit::apply(held, &stage.dir, &staged, before_move)?;
                if !commit.in_place() {
                    commit.undo();
                    return Err(OwnFontError::InTheWay(folder).into());
                }
                if let Err(e) = self.write_manifest(&manifest) {
                    commit.undo();
                    return Err(e.into());
                }
                held = commit.keep();
            }
            // The new build is in: an old file that can't be moved stays for the next call.
            let old = old_files(&folder, &entry.files, &before.map(|b| b.files).unwrap_or_default()).unwrap_or_default();
            if !old.is_empty()
                && let Ok(stage) = Stage::new(&self.dir)
            {
                for OldFile { name, .. } in old.iter().filter(|f| f.checked.is_ok()) {
                    let (from, to) = (folder.join(name), staged_out(&stage, name));
                    let _ = before_move(&from, &to).and_then(|()| held.move_out(&from, &to));
                }
            }
            entry
        };
        self.rescan();
        self.reshare(&source, &family).map_err(OwnInstallError::Copies)?;
        Ok(entry)
    }
}

#[cfg(test)]
mod tests;
