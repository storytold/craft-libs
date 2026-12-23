//! Publish a new Float32 Broadcast Wave representation into a caller-selected folder.
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

use craft_audio::{AudioBuffer, BitDepth, BwfInfo, ChannelLayout, EncodeFormat, EncodeOptions, FileEncoder};
use tempfile::{PathPersistError, TempPath};
use uuid::Uuid;

use crate::{BwfUmid, Catalog, Error, Identity, Result, at, files};

pub(crate) const STAGING_PREFIX: &str = ".craft-bwf-pending-";
/// Stable per-folder advisory lock. Never remove it: replacing its inode would split publishers.
const PUBLISH_LOCK: &str = ".craft-bwf-pending-publish.lock";

/// Acquire every physical destination folder in a stable order before inspecting or publishing.
/// The open files keep the advisory locks until the transaction, including rollback, finishes.
fn lock_folders<'a>(folders: impl IntoIterator<Item = &'a Path>) -> Result<Vec<File>> {
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    // Canonical paths collapse symbolic links. On Unix, bind-mounted aliases can still name the
    // same directory: key by device and inode so the same lock is never acquired twice and every
    // process takes distinct directories in the same order, regardless of the path used.
    let mut paths = std::collections::BTreeMap::new();
    for folder in folders {
        let canonical = at(folder, folder.canonicalize())?;
        #[cfg(unix)]
        let key = {
            let metadata = at(&canonical, std::fs::metadata(&canonical))?;
            (metadata.dev(), metadata.ino())
        };
        #[cfg(not(unix))]
        let key = canonical.clone();
        paths.entry(key).or_insert(canonical);
    }
    let mut locks = Vec::with_capacity(paths.len());
    for folder in paths.into_values() {
        let path = folder.join(PUBLISH_LOCK);
        let file = at(&path, File::options().read(true).write(true).create(true).truncate(false).open(&path))?;
        at(&path, file.lock())?;
        locks.push(file);
    }
    Ok(locks)
}

/// Give the finished file `temp` the name `path` without replacing another file. The caller holds the folder's lock. On
/// failure the error hands `temp` back.
fn persist_new(temp: TempPath, path: &Path) -> std::result::Result<(), PathPersistError> {
    persist_new_with(temp, path, |temp, path| temp.persist_noclobber(path))
}

/// [`persist_new`], with `noclobber` as the file system's own step that names a file only while the name is free. Where
/// there is none (macOS on ExFAT has neither a rename that refuses to replace nor hard links), an empty file created
/// exclusively takes the name first, and the finished file is renamed over that. The lock alone would not do: a program
/// that is no publisher does not take it, and a file such a program put at the name is found by the exclusive create.
fn persist_new_with(
    temp: TempPath,
    path: &Path,
    noclobber: impl FnOnce(TempPath, &Path) -> std::result::Result<(), PathPersistError>,
) -> std::result::Result<(), PathPersistError> {
    let temp = match noclobber(temp, path) {
        Err(err) if unsupported(&err.error) => err.path,
        done => return done,
    };
    match File::options().write(true).create_new(true).open(path) {
        Ok(_) => {}
        // A publisher cut off before its rename (a drive unplugged) left its empty file. The lock keeps live ones out.
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists && is_empty_file(path) => {}
        Err(error) => return Err(PathPersistError { error, path: temp }),
    }
    temp.persist(path).inspect_err(|_| {
        if is_empty_file(path) {
            let _ = std::fs::remove_file(path);
        }
    })
}

/// Whether the file system does not have the operation, as opposed to refusing it for this file.
fn unsupported(e: &io::Error) -> bool {
    /// Apple's `ENOTSUP`, which not every supported Rust version maps to `Unsupported`.
    const ENOTSUP: i32 = 45;
    e.kind() == io::ErrorKind::Unsupported || cfg!(target_vendor = "apple") && e.raw_os_error() == Some(ENOTSUP)
}

fn is_empty_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() == 0)
}

/// A representation's identity, chosen before writing so an interrupted job can retry.
#[derive(Clone, Debug)]
pub struct ManagedWave {
    material: Uuid,
    stem: String,
}

#[derive(Debug)]
pub struct PublishedWave {
    pub path: PathBuf,
    pub umid: BwfUmid,
    pub digest: [u8; 32],
    /// Identity supplied to the conversion, for the host to persist as provenance.
    pub original_umid: Option<BwfUmid>,
}

impl ManagedWave {
    pub fn new(stem: &str) -> Self {
        let stem = safe_stem(stem);
        Self { material: Uuid::new_v4(), stem: stem[..stem.floor_char_boundary(144.min(stem.len()))].trim_end_matches([' ', '.']).to_owned() }
    }

    /// Stable identifier for a continuation of this capture (part 2 and up).
    pub fn part(&self, number: usize) -> Self {
        Self { material: Uuid::new_v5(&self.material, number.to_string().as_bytes()), stem: format!("{}-{number}", self.stem) }
    }

    pub fn umid(&self) -> BwfUmid {
        BwfUmid::from_material_uuid(*self.material.as_bytes())
    }

    pub fn stem(&self) -> &str {
        &self.stem
    }

    pub fn path(&self, folder: &Path) -> PathBuf {
        folder.join(format!("{}-{}.wav", self.stem, self.material.simple()))
    }

    /// An unindexed, recoverable PCM capture, opened exclusively by the application's recorder.
    pub fn capture_path(&self, folder: &Path) -> PathBuf {
        folder.join(format!("{STAGING_PREFIX}{}-{}.wav", self.material.simple(), self.stem))
    }

    pub fn from_capture(path: &Path) -> Option<Self> {
        let name = path.file_name()?.to_str()?.strip_prefix(STAGING_PREFIX)?.strip_suffix(".wav")?;
        let (uuid, stem) = name.split_once('-')?;
        let material = Uuid::parse_str(uuid).ok()?;
        let wave = Self { material, stem: stem.to_owned() };
        (safe_stem(stem) == stem && wave.capture_path(path.parent()?) == path).then_some(wave)
    }

    /// Header for an in-progress Float32 recording. Its length is stable as the capture grows.
    pub fn capture_header(&self, rate: u32, channels: u16, frames: u64) -> std::io::Result<Vec<u8>> {
        craft_audio::wav_float_header_with_bwf(rate, channels, frames, &BwfInfo::default().with_umid(self.umid())).map_err(std::io::Error::other)
    }

    /// Verify the closed recorder file against its complete frame count, then publish it in place.
    /// On failure the original capture stays at its recoverable name.
    pub fn publish_capture(&self, folder: &Path) -> Result<PublishedWave> {
        use std::io::{Read, Seek};
        let _locks = lock_folders([folder])?;
        let capture = self.capture_path(folder);
        match std::fs::symlink_metadata(&capture) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return self.verify(folder),
            Ok(m) if m.is_file() => {}
            Ok(_) => return Err(Error::Invalid("capture is not a regular file".into())),
            Err(source) => return Err(Error::File { path: capture, source }),
        }
        let mut f = at(&capture, File::options().read(true).write(true).open(&capture))?;
        let decoder =
            craft_audio::Decoder::open(at(&capture, f.try_clone())?, None, &Default::default()).map_err(|e| Error::Invalid(e.to_string()))?;
        let info = decoder.info();
        let header = at(&capture, self.capture_header(info.sample_rate, info.channels, info.frames))?;
        let length = at(&capture, f.metadata())?.len();
        if info.frames == 0
            || info.frames.checked_mul(u64::from(info.channels) * 4).and_then(|data| data.checked_add(header.len() as u64)) != Some(length)
        {
            return Err(Error::Invalid(format!("incomplete recording at {}", capture.display())));
        }
        drop(decoder);
        at(&capture, f.rewind())?;
        let mut observed = vec![0; header.len()];
        at(&capture, f.read_exact(&mut observed))?;
        if observed != header {
            return Err(Error::Invalid(format!("unexpected recording header at {}", capture.display())));
        }
        at(&capture, f.sync_all())?;
        let digest = at(&capture, files::digest(&mut f, || false))?;
        drop(f);
        let path = self.path(folder);
        let mut temp = at(&capture, TempPath::try_from_path(&capture))?;
        temp.disable_cleanup(true);
        if let Err(err) = persist_new(temp, &path) {
            if err.error.kind() != std::io::ErrorKind::AlreadyExists || self.verify_at(&path)? != digest {
                return Err(Error::File { path, source: err.error });
            }
            at(&capture, std::fs::remove_file(&capture))?;
        }
        Ok(PublishedWave { path, umid: self.umid(), digest, original_umid: None })
    }

    /// Reopen the published file and require its complete embedded identity.
    pub fn verify(&self, folder: &Path) -> Result<PublishedWave> {
        let path = self.path(folder);
        let digest = self.verify_at(&path)?;
        Ok(PublishedWave { path, umid: self.umid(), digest, original_umid: None })
    }

    fn verify_at(&self, path: &Path) -> Result<[u8; 32]> {
        if !matches!(Catalog::identify(path)?, Some((Identity::BroadcastWave(id), _)) if id == self.umid()) {
            return Err(Error::Invalid(format!("{}: managed Wave identity mismatch", path.display())));
        }
        let mut file = at(path, File::open(path))?;
        at(path, files::digest(&mut file, || false))
    }

    /// Verify the staging file through a second handle on it: opening it again by path would be
    /// refused on Windows while the writer's own handle is open, because a media check shares
    /// the file with readers only.
    fn verify_staged(&self, temp: &tempfile::NamedTempFile) -> Result<[u8; 32]> {
        let path = temp.path();
        let mut file = at(path, temp.reopen())?;
        if !matches!(at(path, files::probe(&file))?, files::Probe::Media(Identity::BroadcastWave(id), _) if id == self.umid()) {
            return Err(Error::Invalid(format!("{}: managed Wave identity mismatch", path.display())));
        }
        at(path, files::digest(&mut file, || false))
    }

    /// Encode privately, sync, and verify by reopening before publishing without replacement.
    /// A retry with the same identity and bytes reuses the complete output.
    pub fn prepare(&self, folder: &Path, audio: &AudioBuffer, metadata: BwfInfo, layout: Option<ChannelLayout>) -> Result<PendingWave> {
        let path = self.path(folder);
        let mut temp = at(folder, tempfile::Builder::new().prefix(STAGING_PREFIX).tempfile_in(folder))?;
        let original_umid = metadata.umid.as_deref().copied();
        let mut options = EncodeOptions::new(EncodeFormat::Wav).with_bit_depth(BitDepth::Float32).with_bwf(metadata.with_umid(self.umid()));
        options.layout = layout;
        let encode_error = |e: craft_audio::AudioError| Error::Invalid(format!("{}: {e}", path.display()));
        let mut enc = FileEncoder::new(temp.as_file_mut(), &options, audio.sample_rate, audio.num_channels()).map_err(encode_error)?;
        enc.write(&audio.channels, audio.frames()).map_err(encode_error)?;
        enc.finish().map_err(encode_error)?;
        at(temp.path(), temp.as_file().sync_all())?;
        let digest = self.verify_staged(&temp)?;
        Ok(PendingWave { temp, output: PublishedWave { path, umid: self.umid(), digest, original_umid }, wave: self.clone() })
    }
}

/// A complete, verified file invisible to scans. Dropping it cancels the write.
#[derive(Debug)]
pub struct PendingWave {
    temp: tempfile::NamedTempFile,
    output: PublishedWave,
    wave: ManagedWave,
}

impl PendingWave {
    pub fn output(&self) -> &PublishedWave {
        &self.output
    }

    pub fn publish(self) -> Result<PublishedWave> {
        let folder = self.output.path.parent().ok_or_else(|| Error::Invalid("publication has no parent folder".into()))?;
        let _locks = lock_folders([folder])?;
        self.commit().map(|(output, _)| output)
    }

    fn commit(self) -> Result<(PublishedWave, bool)> {
        let created = match persist_new(self.temp.into_temp_path(), &self.output.path) {
            Ok(()) => true,
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists && self.wave.verify_at(&self.output.path)? == self.output.digest => false,
            Err(e) => return Err(Error::File { path: self.output.path, source: e.error }),
        };
        Ok((self.output, created))
    }

    /// Publish a multi-file import. If a later file fails, roll back newly created,
    /// still-identical outputs and preserve any pre-existing copies.
    pub fn publish_batch(batch: Vec<Self>) -> Result<()> {
        Self::publish_batch_inner(batch, || {})
    }

    fn publish_batch_inner(batch: Vec<Self>, mut after_create: impl FnMut()) -> Result<()> {
        let folders: Result<Vec<&Path>> =
            batch.iter().map(|p| p.output.path.parent().ok_or_else(|| Error::Invalid("publication has no parent folder".into()))).collect();
        let folders = folders?;
        let _locks = lock_folders(folders)?;
        let mut created: Vec<(ManagedWave, PublishedWave)> = Vec::new();
        for pending in batch {
            let wave = pending.wave.clone();
            match pending.commit() {
                Ok((out, true)) => {
                    created.push((wave, out));
                    after_create();
                }
                Ok((_, false)) => {}
                Err(err) => {
                    let mut failures = vec![err.to_string()];
                    for (wave, out) in created {
                        match wave.verify_at(&out.path) {
                            Ok(digest) if digest == out.digest => {
                                if let Err(e) = std::fs::remove_file(&out.path) {
                                    failures.push(format!("{}: {e}", out.path.display()));
                                }
                            }
                            _ => failures.push(format!("retained changed or unavailable output {}", out.path.display())),
                        }
                    }
                    return Err(Error::Invalid(failures.join("\n")));
                }
            }
        }
        Ok(())
    }
}

fn safe_stem(name: &str) -> String {
    // Keep names portable and leave room in a filesystem component for the suffix and split number.
    let cleaned: String = name.chars().map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c }).collect();
    let stem = cleaned.trim_matches([' ', '.']);

    if stem.is_empty() { "Audio".into() } else { stem.to_owned() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Match, ScanMode};

    #[test]
    fn batch_failure_preserves_preexisting_outputs_and_removes_its_new_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let audio = AudioBuffer { sample_rate: 48_000, channels: vec![vec![0.25; 32]] };
        let prepare = |w: &ManagedWave| w.prepare(root, &audio, BwfInfo::default(), None).unwrap();
        let first = ManagedWave::new("Room");
        let second = ManagedWave::new("Room");
        let blocked = ManagedWave::new("Room");
        let original = prepare(&first).publish().unwrap();
        let batch = vec![prepare(&first), prepare(&second), prepare(&blocked)];
        std::fs::write(blocked.path(root), b"existing recording").unwrap();
        assert!(PendingWave::publish_batch(batch).is_err());
        assert_eq!(first.verify(root).unwrap().digest, original.digest);
        assert!(!second.path(root).exists());
        assert_eq!(std::fs::read(blocked.path(root)).unwrap(), b"existing recording");
        assert_eq!(root.read_dir().unwrap().count(), 3);
    }

    /// On a file system with neither a rename that refuses to replace nor hard links, a finished file still gets its name,
    /// also over the empty file of a publisher that was cut off there. A file with contents keeps the name, and the
    /// finished file keeps its own.
    #[test]
    fn a_file_system_without_exclusive_renames_still_publishes_and_replaces_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (capture, path) = (dir.path().join("capture"), dir.path().join("take.wav"));
        let publish = || {
            let mut temp = TempPath::try_from_path(&capture).unwrap();
            temp.disable_cleanup(true);
            persist_new_with(temp, &path, |path, _| Err(PathPersistError { error: io::ErrorKind::Unsupported.into(), path }))
        };
        std::fs::write(&capture, b"first").unwrap();
        publish().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"first");
        assert!(!capture.exists());

        std::fs::write(&capture, b"second").unwrap();
        assert_eq!(publish().unwrap_err().error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&path).unwrap(), b"first");
        assert_eq!(std::fs::read(&capture).unwrap(), b"second");

        std::fs::write(&path, b"").unwrap();
        publish().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"second");
    }

    #[test]
    fn verification_observes_without_creating_a_lock_file() {
        let source = tempfile::tempdir().unwrap();
        let observed = tempfile::tempdir().unwrap();
        let wave = ManagedWave::new("Room");
        let audio = AudioBuffer { sample_rate: 48_000, channels: vec![vec![0.25; 32]] };
        let published = wave.prepare(source.path(), &audio, BwfInfo::default(), None).unwrap().publish().unwrap();
        std::fs::copy(&published.path, wave.path(observed.path())).unwrap();
        assert_eq!(wave.verify(observed.path()).unwrap().digest, published.digest);
        assert!(!observed.path().join(PUBLISH_LOCK).exists(), "observation does not write to the folder");
    }

    #[test]
    fn concurrent_retry_waits_for_failed_batch_rollback() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().to_path_buf();
        let audio = AudioBuffer { sample_rate: 48_000, channels: vec![vec![0.25; 32]] };
        let first = ManagedWave::new("Room");
        let blocked = ManagedWave::new("Other");
        let prepare = |wave: &ManagedWave| wave.prepare(&folder, &audio, BwfInfo::default(), None).unwrap();
        let batch = vec![prepare(&first), prepare(&blocked)];
        let retry = prepare(&first);
        std::fs::write(blocked.path(&folder), b"existing recording").unwrap();
        let (entered, observed) = std::sync::mpsc::channel();
        let mut entered = Some(entered);
        let mut retry = Some(retry);
        let mut handle = None;
        let lock_path = folder.join(PUBLISH_LOCK);
        assert!(
            PendingWave::publish_batch_inner(batch, || {
                let retry = retry.take().unwrap();
                let entered = entered.take().unwrap();
                let lock_path = lock_path.clone();
                handle = Some(std::thread::spawn(move || {
                    let other = File::options().read(true).write(true).open(lock_path).unwrap();
                    assert!(other.try_lock().is_err(), "batch still owns the folder lock");
                    entered.send(()).unwrap();
                    retry.publish()
                }));
                observed.recv().unwrap();
            })
            .is_err()
        );
        let published = handle.unwrap().join().unwrap().unwrap();
        assert!(published.path.exists(), "retry remains published after the failed batch rolls back");
        assert_eq!(first.verify(&folder).unwrap().digest, published.digest);
        assert_eq!(std::fs::read(blocked.path(&folder)).unwrap(), b"existing recording");
    }

    #[test]
    fn interrupted_import_and_capture_remain_private_and_retry_without_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().canonicalize().unwrap();
        let roots = std::slice::from_ref(&folder);
        let wave = ManagedWave::new("Dialogue");
        let samples = AudioBuffer { sample_rate: 48_000, channels: vec![vec![0.5, -0.25]] };
        let prepare = || wave.prepare(&folder, &samples, BwfInfo::default(), None).unwrap();
        let pending = prepare();
        let mut db = Catalog::in_memory().unwrap();
        db.scan(roots, ScanMode::Rebuild, || false).unwrap();
        assert!(db.inventory().unwrap().is_empty());
        drop(pending);
        assert_eq!(folder.read_dir().unwrap().count(), 0);
        let out = prepare().publish().unwrap();
        assert_eq!(out.digest, prepare().publish().unwrap().digest);
        let new = wave.part(2);
        let capture = new.capture_path(&folder);
        let mut bytes = new.capture_header(48_000, 1, 0).unwrap();
        bytes.extend(0.5f32.to_le_bytes());
        std::fs::write(&capture, &bytes).unwrap();
        assert!(new.publish_capture(&folder).is_err());
        assert_eq!(std::fs::read(&capture).unwrap(), bytes);
        db.scan(roots, ScanMode::Rebuild, || false).unwrap();
        assert_eq!(db.lookup(Identity::BroadcastWave(new.umid())).unwrap().outcome, Match::Missing);
        bytes = new.capture_header(48_000, 1, 1).unwrap();
        bytes.extend(0.5f32.to_le_bytes());
        std::fs::write(&capture, &bytes).unwrap();
        let final_path = new.path(&folder);
        std::fs::write(&final_path, b"keep me").unwrap();
        assert!(new.publish_capture(&folder).is_err());
        assert_eq!(std::fs::read(&final_path).unwrap(), b"keep me");
        assert_eq!(std::fs::read(&capture).unwrap(), bytes);
        std::fs::rename(&final_path, folder.join("unrelated")).unwrap();
        let done = new.publish_capture(&folder).unwrap();
        assert_eq!(done.digest, new.publish_capture(&folder).unwrap().digest);
        assert_eq!(std::fs::read(done.path).unwrap(), bytes);
        assert!(!capture.exists());
    }
}
