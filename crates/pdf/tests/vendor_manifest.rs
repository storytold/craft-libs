//! The local hashes recorded in `vendor/hayro-interpret/SOURCE.json` match the vendored files.

use sha2::{Digest, Sha256};
use std::path::Path;

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn hayro_interpret_local_hashes_match_the_files() -> Result<(), String> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/hayro-interpret");
    let manifest = std::fs::read_to_string(dir.join("SOURCE.json")).map_err(|e| e.to_string())?;
    let manifest: serde_json::Value = serde_json::from_str(&manifest).map_err(|e| e.to_string())?;
    let files = manifest["files"].as_array().ok_or("SOURCE.json has no files list")?;
    assert!(!files.is_empty(), "SOURCE.json lists no files");
    let mut stale = Vec::new();
    for entry in files {
        let path = entry["path"].as_str().ok_or("a file entry has no path")?;
        let recorded = entry["sha256"].as_str().ok_or("a file entry has no sha256")?;
        let bytes = std::fs::read(dir.join(path)).map_err(|e| format!("{path}: {e}"))?;
        if hex(&bytes) != recorded {
            stale.push(path.to_owned());
        }
    }
    assert!(stale.is_empty(), "SOURCE.json records a stale local sha256 for: {stale:?}");
    Ok(())
}
