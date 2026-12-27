//! The launcher's record of what it installed itself.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::PackageKind;
use serde::{Deserialize, Serialize};

/// One app the launcher installed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// Version label of the installed copy.
    pub version: String,
    /// Package format that was installed.
    pub kind: PackageKind,
    /// The `.app`, the exe, the AppImage, or the folder of an unpacked tarball.
    pub path: PathBuf,
    /// Unix seconds.
    pub installed_at: i64,
    /// Every file installed, for tree installs (FreeBSD), so removal takes exactly those.
    #[serde(default)]
    pub files: Vec<PathBuf>,
    /// The files are in a system prefix and removing them needs root.
    #[serde(default)]
    pub needs_root: bool,
}

/// All records, keyed by app id. Stored as JSON in the launcher's data folder.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    #[allow(missing_docs)]
    pub apps: BTreeMap<String, Record>,
}

/// The largest manifest that is read. A tree install lists every file, so this leaves room for
/// hundreds of thousands of paths.
const LIMIT: u64 = 64 << 20;

impl Manifest {
    /// Reads the manifest at `path`. A missing or unreadable file, anything but a regular file and
    /// a file of more than 64 MiB give an empty manifest.
    pub fn load(path: &Path) -> Self {
        match crate::paths::read_regular(path, LIMIT) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
            Err(e) => {
                if e.kind() != std::io::ErrorKind::NotFound {
                    log::warn!("couldn't read {} ({e}); no app counts as installed by the launcher", path.display());
                }
                Self::default()
            }
        }
    }

    /// Writes the manifest to `path` atomically. One larger than [`Self::load`] reads is an error,
    /// and the file stays as it is.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        crate::paths::write_limited(path, &bytes, LIMIT)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use craft_ui::testing::trial;

    #[trial]
    fn round_trips_and_survives_garbage() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("installed.json");
        assert_eq!(Manifest::load(&path), Manifest::default());
        let mut m = Manifest::default();
        m.apps.insert(
            "photocraft".into(),
            Record { version: "0.5.0".into(), kind: PackageKind::AppImage, path: "/x/y".into(), installed_at: 1, files: vec![], needs_root: false },
        );
        m.save(&path).unwrap();
        assert_eq!(Manifest::load(&path), m);
        std::fs::write(&path, b"{not json").unwrap();
        assert_eq!(Manifest::load(&path), Manifest::default());
    }

    #[cfg(unix)]
    #[trial]
    fn a_named_pipe_in_place_of_the_manifest_reads_as_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("installed.json");
        let text = r#"{"apps":{"photocraft":{"version":"0.5.0","kind":"AppImage","path":"/x/y","installed_at":1}}}"#;
        std::fs::write(&path, text).unwrap();
        assert_eq!(Manifest::load(&path).apps.len(), 1);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(crate::paths::tests::with_pipe(&path, text, || Manifest::load(&path)), Manifest::default());
    }
}
