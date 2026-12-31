# craft-media-catalog

A native library for finding identified recordings and picture references in designated folders. The host supplies the complete set of folders and keeps that configuration independently of the local SQLite index. Scans open media read-only.

```rust,no_run
use std::path::{Path, PathBuf};
use craft_media_catalog::{Availability, Catalog, Identity, Match, ScanMode};

fn find_audio(index: &Path, folders: &[PathBuf], aaf_file_package_umid: [u8; 32])
    -> craft_media_catalog::Result<Vec<PathBuf>>
{
    let mut catalog = Catalog::open(index)?;
    let report = catalog.scan(folders, ScanMode::Incremental, || false)?;
    // Surface report.rejected and report.offline_roots in the host.
    let found = catalog.lookup(Identity::MxfFilePackage(aaf_file_package_umid))?;
    let mut paths = Vec::new();
    if matches!(found.outcome, Match::Unique | Match::IdenticalCopies) {
        for copy in found.candidates {
            if copy.availability == Availability::Verified
                && copy.media.kind == craft_media_catalog::MediaKind::Audio {
                paths.push(copy.path);
            }
        }
    }
    Ok(paths)
}
```

## Scanning and rebuilding

Use a local index per host. Each scan recursively visits the designated absolute paths in one SQLite transaction. Incremental scans reuse unchanged file observations and probe new or changed files. Size, timestamps and platform file metadata are scan hints. Rebuild scans probe online files again even when those hints agree. A cancelled scan or filesystem error rolls back the transaction. The scan report lists malformed media separately so other recordings can still be indexed.

The most specific designated folder owns a nested file. Scans skip symbolic links. Removing a designation forgets its inventory. A missing designated folder retains its last-known inventory. On Unix the catalog also recognizes a previously mounted filesystem whose empty mountpoint remains visible. With a fresh index only mounted media can be rediscovered. To reconstruct the index from scratch, close it, open a new database and pass the saved folder list to a rebuild scan.

## Identity and verification

- Mono OP-Atom audio and single-track OP-Atom picture use the full 32-byte **file-package UMID**. Each candidate carries its media kind, codec, MXF track ID and available material-package UMID. An AAF file-source slot and an MXF track ID can differ.
- Supported native WAVs with a Broadcast Wave UMID use the full identifier and source pack. Untagged audio remains available for ordinary linking or import.
- The scan stores a BLAKE3 digest of each identified file. Lookup re-reads the candidate and verifies its complete bytes before reporting it online. This costs one sequential read per available candidate for that identity. On Windows the read handle permits other readers and excludes writes and replacement until verification finishes. A busy writer makes the candidate temporarily unavailable. Each result includes its path and designated root.
- Identical digests across verified locations allow the host to apply its folder preference. Different digests under one identity produce a conflict, including when one of the observations belongs to an offline drive. A replaced path or read failure requires a refresh or another verification attempt. The host decides whether the codec is playable and rechecks a file if it changes before use.

Run `cargo test -p craft-media-catalog` to exercise a move across roots, a cold rebuild with a wrong-channel decoy, duplicate and conflicting files, disconnected folders, rollback on cancellation, OP-Atom picture, and Broadcast Wave identity.

## Writing managed Broadcast Wave audio

Create a `ManagedWave` for each new representation. Its disk name contains a readable stem and a material UUID. The complete basic SMPTE UMID goes into the 64-byte Broadcast Wave `bext` field. The host can keep the original clip name and any input UMID as conversion provenance. `prepare` accepts decoded PCM, BWF metadata and an optional channel layout. It writes Float32 audio into the selected folder, syncs it, then reopens it to verify the embedded identity and calculate the full-file digest. Publish the verified file or drop it to cancel. `PendingWave::publish_batch` supports multi-file imports.

For streaming capture, open `capture_path` exclusively and use `capture_header` as samples arrive. Use `part` for a split take. Each part has a distinct material UUID derived from the first part and its number, so recovery can reconstruct the intended names from the capture plan. After closing the writer, `publish_capture` checks the header and frame count against the actual file length and publishes the file without replacing another recording. Where the file system has neither a rename that refuses to replace nor hard links (macOS on ExFAT and on some network shares), an empty file holds the name until the finished file is renamed over it (`craft_atomic::rename_new`). An empty file at the name, as an interrupted publication leaves it there, is removed first on every file system. A retry can reuse an already published file. The catalog reserves the filename prefix `.craft-bwf-pending-` for unpublished files and the persistent `.craft-bwf-pending-publish.lock` coordination file. Do not remove or replace that lock file while publishers may be active. Publication and batch rollback coordinate with other publishers using this API. Verification and scans are observations, not locked snapshots; unrelated filesystem writers do not take the lock. Scans discover completed recordings by their embedded UMIDs after a rename.
