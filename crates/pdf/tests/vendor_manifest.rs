//! The local hashes recorded in `vendor/hayro-interpret/SOURCE.json` match the vendored files.

use sha2::{Digest, Sha256};
use std::path::Path;

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// The manifest's files whose bytes do not match the recorded hash.
fn stale_files(dir: &Path) -> Result<Vec<String>, String> {
    let manifest = std::fs::read_to_string(dir.join("SOURCE.json")).map_err(|e| e.to_string())?;
    let manifest: serde_json::Value = serde_json::from_str(&manifest).map_err(|e| e.to_string())?;
    let files = manifest["files"].as_array().ok_or("SOURCE.json has no files list")?;
    if files.is_empty() {
        return Err("SOURCE.json lists no files".to_owned());
    }
    let mut stale = Vec::new();
    for entry in files {
        let path = entry["path"].as_str().ok_or("a file entry has no path")?;
        let recorded = entry["sha256"].as_str().ok_or("a file entry has no sha256")?;
        let bytes = std::fs::read(dir.join(path)).map_err(|e| format!("{path}: {e}"))?;
        if hex(&bytes) != recorded {
            stale.push(path.to_owned());
        }
    }
    Ok(stale)
}

#[test]
fn hayro_interpret_local_hashes_match_the_files() -> Result<(), String> {
    // Read at run time, not with `env!`: a remapped nextest archive runs in a checkout other than the build one.
    let manifest_dir = std::env::var_os("CARGO_MANIFEST_DIR").ok_or("CARGO_MANIFEST_DIR is not set")?;
    let dir = Path::new(&manifest_dir).join("../../vendor/hayro-interpret");
    let stale = stale_files(&dir)?;
    assert!(stale.is_empty(), "SOURCE.json records a stale local sha256 for: {stale:?}");
    Ok(())
}

/// A folder with `manifest` and `files`, removed when the test ends.
#[cfg(not(target_arch = "wasm32"))]
fn scratch(manifest: &str, files: &[(&str, &[u8])]) -> craft_testkit::temp::TempDir {
    let dir = craft_testkit::temp::TempDir::new("vendor-manifest").unwrap();
    std::fs::write(dir.file("SOURCE.json").unwrap(), manifest).unwrap();
    for (path, bytes) in files {
        std::fs::write(dir.file(path).unwrap(), bytes).unwrap();
    }
    dir
}

/// SHA-256 of "a\n".
#[cfg(not(target_arch = "wasm32"))]
const LF: &str = "87428fc522803d31065e7bce3cf03fe475096631e5e07bbd7a0fde60c4cf25c7";

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_crlf_converted_file_is_reported_stale() {
    let manifest = format!(r#"{{"files":[{{"path":"a.rs","sha256":"{LF}"}}]}}"#);
    let ok = scratch(&manifest, &[("a.rs", b"a\n")]);
    assert_eq!(stale_files(ok.path()).unwrap(), Vec::<String>::new());
    let crlf = scratch(&manifest, &[("a.rs", b"a\r\n")]);
    assert_eq!(stale_files(crlf.path()).unwrap(), vec!["a.rs".to_owned()]);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_empty_or_unreadable_manifest_is_an_error() {
    let empty = scratch(r#"{"files":[]}"#, &[]);
    assert!(stale_files(empty.path()).is_err());
    let missing = scratch(&format!(r#"{{"files":[{{"path":"gone.rs","sha256":"{LF}"}}]}}"#), &[]);
    assert!(stale_files(missing.path()).unwrap_err().starts_with("gone.rs"));
}
