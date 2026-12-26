//! Application-managed colour for printing: pages rendered in sRGB are converted into the
//! printer's ICC profile, with a rendering intent and optional black point compensation, before
//! the driver sees them; and the RGB and gray profiles installed on the system are listed for the
//! user to choose from.
//!
//! A [`Proof`] makes the printer show a press condition (a hard proof): the colours go into the
//! press profile first and from there onto the printer, optionally with the press's paper white and
//! black ink.
//!
//! The converted pages should go to a driver whose own colour management is off for the job
//! (`rgb` with application-managed colour, for example); otherwise the printer converts them a
//! second time.

use std::path::{Path, PathBuf};
use std::sync::Arc;

pub use craft_cms::Intent;
use craft_cms::{Builtin, ColorSpace, Profile, Transform, TransformOptions};

mod proof;
pub use proof::{PressProfile, Proof};

/// The largest profile read from disk. Printer profiles with large tables are a few megabytes.
pub const MAX_PROFILE_BYTES: u64 = 32 << 20;

/// How many files the installed-profile listing looks at, at most.
const MAX_LISTED: usize = 2000;

/// An ICC profile pages can be printed into: an RGB or gray profile that can be a destination.
#[derive(Clone, Debug, PartialEq)]
pub struct PrinterProfile {
    profile: Arc<Profile>,
    name: String,
}

impl PrinterProfile {
    /// `bytes` as a printer profile. Refused when they are not an ICC profile, when it has no
    /// path from the PCS to the device, or when its device space is neither RGB nor gray (the
    /// pictures a print carries are RGB).
    pub fn from_bytes(bytes: &[u8]) -> Result<PrinterProfile, String> {
        let profile = Profile::parse(bytes).map_err(|e| format!("not a usable ICC profile: {e}"))?;
        if !matches!(profile.color_space, ColorSpace::Rgb | ColorSpace::Gray) {
            return Err(format!("a {:?} profile can't be printed into: choose an RGB or grey printer profile", profile.color_space));
        }
        if !profile.can_be_destination() {
            return Err("the profile only describes a source: it has no table to convert colours into it".into());
        }
        let name = profile.description.trim().to_string();
        Ok(PrinterProfile { profile: Arc::new(profile), name })
    }

    /// The profile in the file at `path`, at most [`MAX_PROFILE_BYTES`] long. Anything but a
    /// regular file (links followed) is refused before it is opened, and again once opened:
    /// opening a FIFO or a device can wait forever.
    pub fn read(path: &Path) -> Result<PrinterProfile, String> {
        Self::read_checked(path, || {})
    }

    /// [`PrinterProfile::read`], running `before_open` between the path check and the open:
    /// where a test swaps the file.
    fn read_checked(path: &Path, before_open: impl FnOnce()) -> Result<PrinterProfile, String> {
        let bytes = read_icc(path, before_open)?;
        PrinterProfile::from_bytes(&bytes).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// The profile's description (its `desc` tag), possibly empty.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The ICC bytes.
    pub fn bytes(&self) -> Arc<Vec<u8>> {
        self.profile.to_bytes()
    }

    /// Whether the printer's device space is gray.
    pub fn is_gray(&self) -> bool {
        self.profile.color_space == ColorSpace::Gray
    }
}

/// The bytes of the ICC file at `path`, at most [`MAX_PROFILE_BYTES`] long, running `before_open`
/// between the path check and the open. Anything but a regular file (links followed) is refused
/// before it is opened, and again once opened: opening a FIFO or a device can wait forever. Errors
/// name the path.
fn read_icc(path: &Path, before_open: impl FnOnce()) -> Result<Vec<u8>, String> {
    let at = |e: String| format!("{}: {e}", path.display());
    let meta = std::fs::metadata(path).map_err(|e| at(e.to_string()))?;
    if !meta.is_file() {
        return Err(at("not a regular file".into()));
    }
    if meta.len() > MAX_PROFILE_BYTES {
        return Err(at(too_large()));
    }
    // Nonblocking on Unix (O_NONBLOCK), so a FIFO swapped in after the check does not block
    // the open; the handle is then checked again, so the bytes read are those of a regular file.
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(if cfg!(any(target_os = "linux", target_os = "android")) { 0o4000 } else { 0x4 });
    }
    before_open();
    let file = options.open(path).map_err(|e| at(e.to_string()))?;
    let meta = file.metadata().map_err(|e| at(e.to_string()))?;
    if !meta.is_file() {
        return Err(at("not a regular file".into()));
    }
    if meta.len() > MAX_PROFILE_BYTES {
        return Err(at(too_large()));
    }
    read_limited(file, MAX_PROFILE_BYTES).map_err(at)
}

/// At most `limit` bytes of `source`: a file that grew after it was measured is refused, not read
/// whole.
fn read_limited(source: impl std::io::Read, limit: u64) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    let mut bytes = Vec::new();
    source.take(limit.saturating_add(1)).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > limit {
        return Err(too_large());
    }
    Ok(bytes)
}

fn too_large() -> String {
    format!("larger than an ICC profile can be here ({} MB)", MAX_PROFILE_BYTES >> 20)
}

/// Application-managed colour: the profile pages are converted into, and how.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ManagedColor {
    /// The printer's profile.
    pub profile: PrinterProfile,
    /// The rendering intent of the conversion.
    pub intent: Intent,
    /// Black point compensation: maps sRGB's black onto the printer's darkest black (the
    /// press's, with a proof).
    pub black_point: bool,
    /// The press condition to simulate on the printer, if any.
    pub proof: Option<Proof>,
}

impl ManagedColor {
    /// Conversion into `profile` with `intent`, without black point compensation.
    pub fn new(profile: PrinterProfile, intent: Intent) -> Self {
        ManagedColor { profile, intent, black_point: false, proof: None }
    }

    /// Black point compensation on or off.
    #[must_use]
    pub fn black_point_compensation(mut self, on: bool) -> Self {
        self.black_point = on;
        self
    }

    /// Simulates a press condition on the printer.
    #[must_use]
    pub fn proof(mut self, proof: Proof) -> Self {
        self.proof = Some(proof);
        self
    }

    /// Converts sRGB pixels (RGBA, alpha kept) into the printer profile in place. A gray
    /// profile's value is written to all three channels.
    pub fn convert(&self, rgba: &mut [u8]) -> Result<(), String> {
        let failed = |e: craft_cms::CmsError| format!("can't convert into the printer profile: {e}");
        let t = match &self.proof {
            None => {
                let opts = TransformOptions { intent: self.intent, bpc: self.black_point, ..TransformOptions::default() };
                craft_cms::cached(Builtin::Srgb.profile(), &self.profile.profile, opts).map_err(failed)?
            }
            // Built for each conversion: `craft_cms::cached` has no key for a proof.
            Some(p) => {
                let (srgb, press, printer) = (Builtin::Srgb.profile(), &p.press.profile, &self.profile.profile);
                let proof = Transform::proof(srgb, press, printer, self.intent, self.black_point, p.simulate_paper);
                Arc::new(proof.map_err(|e| format!("can't simulate the press profile on the printer: {e}"))?)
            }
        };
        let source = rgba.to_vec();
        if self.profile.is_gray() {
            let mut gray = vec![0u8; source.len() / 4];
            t.convert_u8(&source, 4, &mut gray, 1, false).map_err(failed)?;
            for (px, g) in rgba.as_chunks_mut::<4>().0.iter_mut().zip(gray) {
                px[..3].fill(g);
            }
            Ok(())
        } else {
            t.convert_u8(&source, 4, rgba, 4, true).map_err(failed)
        }
    }
}

/// A profile installed on this computer that pages can be printed into.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct InstalledProfile {
    /// The profile's file.
    pub path: PathBuf,
    /// Its description, else its file name.
    pub name: String,
    /// Whether its device space is gray.
    pub gray: bool,
}

impl InstalledProfile {
    /// A profile at `path` listed as `name`; `gray` is whether its device space is gray.
    pub fn new(path: impl Into<PathBuf>, name: impl Into<String>, gray: bool) -> Self {
        InstalledProfile { path: path.into(), name: name.into(), gray }
    }
}

/// The folders the system keeps colour profiles in, those that exist.
pub fn profile_folders() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if cfg!(windows) {
        let root = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
        dirs.push(root.join("System32").join("spool").join("drivers").join("color"));
    } else if cfg!(target_os = "macos") {
        dirs.push("/System/Library/ColorSync/Profiles".into());
        dirs.push("/Library/ColorSync/Profiles".into());
        if let Some(home) = std::env::var_os("HOME") {
            dirs.push(PathBuf::from(home).join("Library/ColorSync/Profiles"));
        }
    } else {
        dirs = linux_folders(std::env::var_os("HOME"), std::env::var_os("XDG_DATA_HOME"));
    }
    dirs.retain(|d| d.is_dir());
    dirs
}

/// The Linux folders: the system ones, then the user's. colord reads `icc` in the user data
/// folder (`$XDG_DATA_HOME`, else `~/.local/share`) and `~/.color/icc`; `color/icc` in the user
/// data folder is the older spelling of the first.
fn linux_folders(home: Option<std::ffi::OsString>, xdg_data_home: Option<std::ffi::OsString>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = vec!["/usr/share/color/icc".into(), "/usr/local/share/color/icc".into()];
    let data_home =
        xdg_data_home.map(PathBuf::from).filter(|p| p.is_absolute()).or_else(|| home.as_ref().map(|h| PathBuf::from(h).join(".local/share")));
    if let Some(data_home) = data_home {
        dirs.push(data_home.join("icc"));
        dirs.push(data_home.join("color/icc"));
    }
    if let Some(home) = home {
        dirs.push(PathBuf::from(home).join(".color/icc"));
    }
    dirs
}

/// The RGB and gray profiles in `folders` and their immediate subfolders that pages can be
/// printed into, sorted by name. Files that aren't such a profile are skipped.
pub fn installed_profiles_in(folders: &[PathBuf]) -> Vec<InstalledProfile> {
    installed_profiles_where(folders, &|_| true)
}

/// [`installed_profiles_in`], reading only the files `allow` passes (a caller confined to some
/// folders checks each file, links followed, before it is opened).
pub fn installed_profiles_where(folders: &[PathBuf], allow: &dyn Fn(&Path) -> bool) -> Vec<InstalledProfile> {
    let mut files: Vec<PathBuf> = Vec::new();
    for dir in folders {
        collect(dir, 1, &mut files);
    }
    let mut out: Vec<InstalledProfile> = files
        .into_iter()
        .filter(|path| allow(path))
        .filter_map(|path| {
            let p = PrinterProfile::read(&path).ok()?;
            let name = if p.name().is_empty() { path.file_name()?.to_string_lossy().into_owned() } else { p.name().to_string() };
            Some(InstalledProfile::new(path, name, p.is_gray()))
        })
        .collect();
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.path.cmp(&b.path)));
    out
}

/// The profiles the system has installed (see [`profile_folders`]).
pub fn installed_profiles() -> Vec<InstalledProfile> {
    installed_profiles_in(&profile_folders())
}

/// The `.icc` and `.icm` regular files in `dir` (links followed), descending `depth` more levels,
/// up to [`MAX_LISTED`]. A FIFO or device with such a name is skipped: reading it can block.
fn collect(dir: &Path, depth: u32, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        if files.len() >= MAX_LISTED {
            return;
        }
        let path = entry.path();
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() {
            if depth > 0 {
                collect(&path, depth - 1, files);
            }
        } else if path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("icc") || e.eq_ignore_ascii_case("icm"))
            && std::fs::metadata(&path).is_ok_and(|m| m.is_file())
        {
            files.push(path);
        }
    }
}

/// `text` under Unicode's default case folding, which has no locale: sharp s, capital sharp s and
/// SS compare equal, final and medial sigma compare equal, and dotless i stays apart from i. A
/// letter folds to what its upper-case form folds to, one character at a time. Text is not
/// normalised: a precomposed and a decomposed accent differ, and a dotted capital I folds to i
/// with a dot above, not to i.
fn fold(text: &str) -> String {
    let one = |c: char| -> String {
        if c == '\u{131}' { c.to_string() } else { c.to_lowercase().flat_map(char::to_uppercase).flat_map(char::to_lowercase).collect() }
    };
    text.chars().map(one).collect()
}

/// The installed profile `name` names: its description or its file name, ignoring case. A name
/// spelled exactly as given, a description first and then a file name, wins over one that only
/// differs by case.
pub fn find_installed<'a>(profiles: &'a [InstalledProfile], name: &str) -> Option<&'a InstalledProfile> {
    let name = name.trim();
    let folded = fold(name);
    let exactly = |text: &str| text == name;
    let alike = |text: &str| fold(text) == folded;
    let file = |p: &InstalledProfile, same: &dyn Fn(&str) -> bool| {
        [p.path.file_name(), p.path.file_stem()].into_iter().flatten().any(|part| same(&part.to_string_lossy()))
    };
    let find = |wanted: &dyn Fn(&InstalledProfile) -> bool| profiles.iter().find(|p| wanted(p));
    find(&|p| exactly(&p.name)).or_else(|| find(&|p| file(p, &exactly))).or_else(|| find(&|p| alike(&p.name))).or_else(|| find(&|p| file(p, &alike)))
}

#[cfg(test)]
pub(crate) mod tests;
