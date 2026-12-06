//! Present the editor's native source layout to rustc without touching the checkout.
use sha2::{Digest, Sha256};
#[cfg(windows)]
use std::time::UNIX_EPOCH;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
};

const EDITORS: [&str; 8] = ["deckcraft", "designcraft", "filmcraft", "gridcraft", "pdfcraft", "photocraft", "soundcraft", "wordcraft"];
#[cfg(test)]
mod checkout_tests;
type Prepared = (PathBuf, PathBuf, Vec<PathBuf>);

enum Entry {
    Bytes(Vec<u8>),
    File,
    Directory,
}

fn fields(digest: &mut Sha256, bytes: &[u8]) {
    digest.update((bytes.len() as u64).to_le_bytes());
    digest.update(bytes);
}

fn root_input(name: &str, dir: bool) -> bool {
    if dir {
        return matches!(
            name,
            "apps"
                | "crates"
                | "xtask"
                | "assets"
                | "tests"
                | "examples"
                | "docs"
                | "licenses"
                | "vendor"
                | "packaging"
                | "scripts"
                | "tools"
                | "resources"
                | "schemas"
                | "fixtures"
                | "locales"
        );
    }
    matches!(name, "Cargo.toml" | "README.md" | "NOTICE" | "ATTRIBUTION.md" | "ATTRIBUTION.toml" | "LICENSE-APACHE" | "LICENSE-MIT")
}

// Only enumerate directories that contain a replacement. An untouched subtree is one native
// directory link: paths keep resolving against the live checkout, including newly added modules.
fn layout(
    workspace: &Path,
    rel: &Path,
    changed: &BTreeMap<PathBuf, Vec<u8>>,
    parents: &BTreeSet<PathBuf>,
    entries: &mut BTreeMap<PathBuf, Entry>,
) -> io::Result<()> {
    let source = workspace.join(rel);
    let mut names = BTreeSet::new();
    if source.is_dir() {
        for entry in fs::read_dir(&source)? {
            let entry = entry?;
            let name = entry.file_name();
            if name.to_string_lossy().starts_with('.') || name == "target" || name == "node_modules" {
                continue;
            }
            let child = rel.join(&name);
            if rel.as_os_str().is_empty()
                && !parents.contains(&child)
                && !changed.contains_key(&child)
                && !root_input(&name.to_string_lossy(), entry.path().is_dir())
            {
                continue;
            }
            names.insert(child);
        }
    }
    for path in changed.keys() {
        if let Ok(rest) = path.strip_prefix(rel)
            && let Some(name) = rest.components().next()
        {
            names.insert(rel.join(name));
        }
    }
    for child in names {
        if let Some(bytes) = changed.get(&child) {
            entries.insert(child, Entry::Bytes(bytes.clone()));
        } else if parents.contains(&child) {
            layout(workspace, &child, changed, parents, entries)?;
        } else {
            let path = workspace.join(&child);
            if path.is_dir() {
                entries.insert(child, Entry::Directory);
            } else if path.is_file() {
                entries.insert(child, Entry::File);
            }
        }
    }
    Ok(())
}

#[cfg(windows)]
fn link_directory(source: &Path, dest: &Path) -> io::Result<()> {
    std::os::windows::fs::symlink_dir(source, dest).or_else(|_| junction::create(source, dest))
}
#[cfg(unix)]
fn link_directory(source: &Path, dest: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(source, dest)
}
#[cfg(windows)]
fn link_file(source: &Path, dest: &Path) -> io::Result<()> {
    // Hard links work without Developer Mode. The original is a dep-info input, so editors
    // that replace an inode on save cause a new projection even when its pathname is unchanged.
    fs::hard_link(source, dest).or_else(|_| fs::copy(source, dest).map(|_| ()))
}
#[cfg(unix)]
fn link_file(source: &Path, dest: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(source, dest)
}

pub(super) fn prepare(workspace: &Path, file: &Path) -> Result<Prepared, String> {
    let editor = EDITORS
        .iter()
        .find(|name| workspace.join("apps").join(name).join("Cargo.toml").is_file())
        .ok_or_else(|| format!("unrecognized Craft workspace at {}", workspace.display()))?;
    let rel = file.strip_prefix(workspace).map_err(|e| e.to_string())?;
    // Cargo compiles each package separately. Relative includes still see the
    // native workspace layout; a neighboring package projects its own edits.
    let package = file
        .ancestors()
        .skip(1)
        .take_while(|p| *p != workspace)
        .find(|p| p.join("Cargo.toml").is_file())
        .ok_or_else(|| format!("no editor package contains {}", file.display()))?
        .strip_prefix(workspace)
        .map_err(|e| e.to_string())?;
    let mut changed = super::delta::apply(editor, workspace, package, rel)?;
    let wrapped = fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let native = if let Some(bytes) = changed.get(rel) {
        std::str::from_utf8(bytes).map_err(|e| format!("{}: {e}", rel.display()))?.to_owned()
    } else {
        let (head, items) = super::unwrap_root(&wrapped)?;
        format!("{head}{items}")
    };
    let body = super::projected_body(&wrapped, &native)?;
    // The included target body must be a sibling of the original root: Rust resolves its own
    // mod declarations, explicit #[path] attributes and relative include_bytes! normally.
    let body_file = rel.with_file_name(format!(".__wingman_{}", file.file_name().and_then(|p| p.to_str()).ok_or("invalid target filename")?));
    changed.insert(rel.into(), native.into_bytes());
    changed.insert(body_file.clone(), body.into_bytes());
    let parents: BTreeSet<_> = changed.keys().flat_map(|p| p.ancestors().skip(1).map(Path::to_path_buf)).collect();
    let mut entries = BTreeMap::new();
    layout(workspace, Path::new(""), &changed, &parents, &mut entries).map_err(|e| e.to_string())?;
    let mut digest = Sha256::new();
    fields(&mut digest, workspace.as_os_str().as_encoded_bytes());
    fields(&mut digest, rel.as_os_str().as_encoded_bytes());
    let mut track = Vec::new();
    for (path, entry) in &entries {
        fields(&mut digest, path.as_os_str().as_encoded_bytes());
        let src = workspace.join(path);
        match entry {
            Entry::Bytes(bytes) => {
                digest.update([0]);
                fields(&mut digest, bytes);
                if src.is_file() {
                    track.push(src);
                }
            }
            Entry::File => {
                digest.update([1]);
                #[cfg(windows)]
                {
                    let meta = fs::metadata(&src).map_err(|e| e.to_string())?;
                    digest.update(meta.len().to_le_bytes());
                    digest.update(
                        meta.modified()
                            .and_then(|v| v.duration_since(UNIX_EPOCH).map_err(io::Error::other))
                            .map_err(|e| e.to_string())?
                            .as_nanos()
                            .to_le_bytes(),
                    );
                    track.push(src);
                }
            }
            Entry::Directory => {
                digest.update([2]);
            }
        }
    }
    let fingerprint = digest.finalize();
    let id = fingerprint.iter().take(16).map(|byte| format!("{byte:02x}")).collect::<String>();
    let base = Path::new(env!("OUT_DIR")).join("source").join(editor);
    let tree = base.join(&id);
    if !tree.join(".ready").is_file() {
        fs::create_dir_all(&base).map_err(|e| format!("{}: {e}", base.display()))?;
        let lock = fs::File::options().write(true).create(true).truncate(false).open(base.join("publish.lock")).map_err(|e| e.to_string())?;
        lock.lock().map_err(|e| e.to_string())?;
        if !tree.join(".ready").is_file() {
            // A previous process could have been interrupted between creating files and publishing.
            // Build into a new, uniquely allocated staging directory and expose it with one rename.
            let mut seq = 0u64;
            let stage = loop {
                let stage = base.join(format!(".new-{}-{seq}", std::process::id()));
                match fs::create_dir(&stage) {
                    Ok(()) => break stage,
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => seq += 1,
                    Err(e) => return Err(e.to_string()),
                }
            };
            for (path, entry) in &entries {
                let dest = stage.join(path);
                fs::create_dir_all(dest.parent().ok_or("missing generated parent")?).map_err(|e| e.to_string())?;
                let src = workspace.join(path);
                let result = match entry {
                    Entry::Bytes(bytes) => fs::write(&dest, bytes),
                    Entry::File => link_file(&src, &dest),
                    Entry::Directory => link_directory(&src, &dest),
                };
                result.map_err(|e| format!("projecting {}: {e}", path.display()))?;
            }
            fs::write(stage.join(".ready"), [])
                .and_then(|()| fs::rename(&stage, &tree))
                .map_err(|e| format!("publishing {}: {e}", tree.display()))?;
        }
    }
    Ok((tree.join(body_file), tree, track))
}
