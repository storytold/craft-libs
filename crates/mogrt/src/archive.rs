use std::collections::HashSet;
use std::sync::Arc;

use craft_zip::{Archive, preflight};

use crate::fonts::{Faces, candidate};
use crate::{Context, IssueCode, Kind, Limits, Project, ReadError};

pub(super) struct Parts {
    pub definition: Vec<u8>,
    pub png: Option<Arc<[u8]>>,
    pub mp4: Option<Arc<[u8]>>,
    pub fonts: Faces,
    pub footage: Vec<(String, Vec<u8>)>,
    candidates: Vec<Project>,
    wrappers: usize,
    invalid_candidate: bool,
}

impl Parts {
    pub fn project(&mut self, kind: &Kind, hint: Option<String>, ctx: &mut Context) -> Option<Project> {
        let code = if self.wrappers > 1 || self.candidates.len() > 1 || (self.invalid_candidate && !self.candidates.is_empty()) {
            IssueCode::AmbiguousProject
        } else {
            match (kind, self.candidates.pop()) {
                (Kind::AfterEffects, Some(Project::Aep { bytes, .. })) => return Some(Project::Aep { bytes, composition_hint: hint }),
                (Kind::Premiere, Some(project @ Project::Prproj { .. })) => return Some(project),
                (_, None) => IssueCode::MissingProject,
                _ => IssueCode::UnsupportedPayload,
            }
        };
        ctx.issue(code, None, "project");
        None
    }
}

fn zip_error(error: craft_zip::Error) -> ReadError {
    if error.is_limit() {
        ReadError::LimitExceeded
    } else if matches!(error, craft_zip::Error::Entry { .. }) {
        ReadError::IntegrityFailure
    } else {
        ReadError::InvalidArchive
    }
}

struct Budget {
    entries: u64,
    bytes: u64,
    font_entries: u32,
    font_bytes: u64,
}

impl Budget {
    fn new(limits: &Limits) -> Self {
        Self { entries: limits.entries.into(), bytes: limits.expanded_bytes, font_entries: limits.font_entries, font_bytes: limits.font_bytes }
    }
}

fn open<'a>(bytes: &'a [u8], budget: &mut Budget) -> Result<Archive<'a>, ReadError> {
    let limits = preflight::Limits { max_entries: budget.entries, max_central_directory_bytes: 4 << 20, max_name_bytes: 1024 };
    let dir = preflight::preflight(bytes, limits).map_err(|error| match error {
        preflight::Error::TooManyEntries { .. } | preflight::Error::CentralDirectoryTooLarge { .. } | preflight::Error::NameTooLong { .. } => {
            ReadError::LimitExceeded
        }
        _ => ReadError::InvalidArchive,
    })?;
    let mut zip = Archive::open(bytes, craft_zip::Limits { max_entries: budget.entries, max_total_bytes: budget.bytes }).map_err(zip_error)?;
    if zip.has_duplicate_names() || zip.len() as u64 != dir.entries {
        return Err(ReadError::DuplicateMember);
    }
    if zip.has_overlapping_files().map_err(zip_error)? {
        return Err(ReadError::InvalidArchive);
    }
    budget.entries = budget.entries.checked_sub(dir.entries).ok_or(ReadError::LimitExceeded)?;
    Ok(zip)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ArchiveLayer {
    Outer,
    Nested,
}

// Never materialize paths. Read even unknown entries to check CRC, encryption and size.
fn members(bytes: &[u8], layer: ArchiveLayer, budget: &mut Budget, limits: &Limits) -> Result<Vec<(String, Vec<u8>)>, ReadError> {
    let mut zip = open(bytes, budget)?;
    let mut names = HashSet::new();
    let mut out = Vec::new();
    for i in 0..zip.len() {
        let name = zip.entry_name(i).map_err(zip_error)?.ok_or(ReadError::UnsafeMember)?;
        let path = name.strip_suffix('/').unwrap_or(&name);
        if path.contains(['\\', ':'])
            || path.split('/').any(|s| s.is_empty() || s.ends_with(['.', ' ']))
            || zip.entry_is_symlink(i).map_err(zip_error)? != Some(false)
        {
            return Err(ReadError::UnsafeMember);
        }
        if !names.insert(path.to_lowercase()) {
            return Err(ReadError::DuplicateMember);
        }
        let is_font = candidate(&name);
        let cap = if is_font {
            budget.font_entries = budget.font_entries.checked_sub(1).ok_or(ReadError::LimitExceeded)?;
            limits.member_bytes.min(budget.font_bytes).min(8 << 20)
        } else if layer == ArchiveLayer::Outer && name == "definition.json" {
            limits.definition_bytes.min(limits.member_bytes)
        } else {
            limits.member_bytes
        };
        let data = zip.read_index(i, cap).map_err(zip_error)?.ok_or(ReadError::UnsafeMember)?;
        budget.bytes = budget.bytes.checked_sub(data.len() as u64).ok_or(ReadError::LimitExceeded)?;
        if is_font {
            budget.font_bytes = budget.font_bytes.checked_sub(data.len() as u64).ok_or(ReadError::LimitExceeded)?;
        }
        if zip.entry_sizes(i).map_err(zip_error)?.map(|(size, _)| size) != Some(data.len() as u64) {
            return Err(ReadError::IntegrityFailure);
        }
        if zip.entry_is_dir(i).map_err(zip_error)? == Some(true) {
            if !data.is_empty() || !name.ends_with('/') {
                return Err(ReadError::UnsafeMember);
            }
        } else {
            out.push((name, data));
        }
    }
    Ok(out)
}

pub(super) fn inspect(bytes: &[u8], collect_footage: bool, ctx: &mut Context) -> Result<Parts, ReadError> {
    if bytes.len() as u64 > ctx.limits.input_bytes {
        return Err(ReadError::LimitExceeded);
    }
    let mut budget = Budget::new(&ctx.limits);
    let mut parts = Parts {
        definition: Vec::new(),
        png: None,
        mp4: None,
        fonts: Faces::default(),
        footage: Vec::new(),
        candidates: Vec::new(),
        wrappers: 0,
        invalid_candidate: false,
    };
    let mut definition = None;
    for (name, data) in members(bytes, ArchiveLayer::Outer, &mut budget, &ctx.limits)? {
        match name.as_str() {
            "definition.json" => definition = Some(data),
            "thumb.png" if data.starts_with(b"\x89PNG\r\n\x1a\n") => parts.png = Some(data.into()),
            "thumb.mp4" if data.get(4..8) == Some(b"ftyp") => parts.mp4 = Some(data.into()),
            "thumb.png" | "thumb.mp4" => ctx.issue(IssueCode::UnsupportedPayload, None, "preview"),
            "project.aegraphic" | "project.prgraphic" => {
                parts.wrappers += 1;
                for (inner, payload) in members(&data, ArchiveLayer::Nested, &mut budget, &ctx.limits)? {
                    collect(&mut parts, name == "project.aegraphic", collect_footage, &inner, payload, ctx);
                }
            }
            _ if candidate(&name) => parts.fonts.collect(&name, data, "package", ctx),
            _ => ctx.issue(IssueCode::UnknownMember, None, "package"),
        }
    }
    parts.definition = definition.ok_or(ReadError::MissingDefinition)?;
    if parts.png.is_none() {
        ctx.issue(IssueCode::MissingPreview, None, "thumb.png");
    }
    if parts.mp4.is_none() {
        ctx.issue(IssueCode::MissingPreview, None, "thumb.mp4");
    }
    Ok(parts)
}

fn collect(parts: &mut Parts, ae: bool, collect_footage: bool, name: &str, bytes: Vec<u8>, ctx: &mut Context) {
    // T1/T3/T4 contain one RIFX project and a collection report. T2 contains
    // one gzip stream. Leave decoding these projects to their own readers.
    let lower = name.to_ascii_lowercase();
    if ae
        && ((lower.ends_with(".aep") && bytes.starts_with(b"RIFX") && bytes.get(8..12) == Some(b"Egg!"))
            || (lower.ends_with(".aepx") && craft_aep::is_aepx(&bytes)))
    {
        parts.candidates.push(Project::Aep { bytes: bytes.into(), composition_hint: None });
    } else if !ae && lower.ends_with(".prproj") && bytes.starts_with(b"\x1f\x8b\x08") {
        parts.candidates.push(Project::Prproj { bytes: bytes.into() });
    } else if lower.ends_with(".aep") || lower.ends_with(".aepx") || lower.ends_with(".prproj") {
        parts.invalid_candidate = true;
        ctx.issue(IssueCode::UnsupportedPayload, None, "project");
    } else if candidate(name) {
        parts.fonts.collect(name, bytes, "project", ctx);
    } else if !(ae && lower.ends_with("report.txt")) {
        if ae && collect_footage {
            parts.footage.push((name.to_owned(), bytes));
        } else {
            ctx.issue(IssueCode::UnknownMember, None, "project");
        }
    }
}

/// Return bounded, verified members of the embedded AE collection. Paths
/// are labels only. Callers must separately constrain any output paths.
pub fn ae_collection(t: &crate::Template) -> Result<Vec<(String, Vec<u8>)>, ReadError> {
    if !matches!(t.project, Some(Project::Aep { .. })) {
        return Err(ReadError::InvalidDefinition);
    }
    let limits = Limits::default();
    if t.package.len() as u64 > limits.input_bytes {
        return Err(ReadError::LimitExceeded);
    }
    let mut budget = Budget::new(&limits);
    for (name, bytes) in members(&t.package, ArchiveLayer::Outer, &mut budget, &limits)? {
        if name == "project.aegraphic" {
            return members(&bytes, ArchiveLayer::Nested, &mut budget, &limits);
        }
    }
    Err(ReadError::InvalidDefinition)
}
