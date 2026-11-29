use std::fs::{File, Metadata};
use std::io::{self, Read, Seek};
use std::path::{Component, Path, PathBuf};

use craft_audio::{AudioError, Decoder};
use craft_media::mxf::{self, ByteSource, TrackKind};

use crate::{Identity, MediaInfo, MediaKind, Result};

pub(crate) fn safe_relative(path: &Path) -> bool {
    !path.as_os_str().is_empty() && path.components().all(|p| matches!(p, Component::Normal(_)))
}

pub(crate) fn absent_root(error: &io::Error) -> bool {
    #[cfg(windows)]
    if matches!(error.raw_os_error(), Some(15 | 21 | 53 | 67 | 1167)) {
        // Missing drive, device not ready, missing network path/name, disconnected device.
        return true;
    }
    matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotConnected)
}

// SQLite TEXT requires Unicode. Native path blobs retain arbitrary Unix bytes and Windows UTF-16.
#[cfg(unix)]
pub(crate) fn encode_path(path: &Path) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    path.as_os_str().as_bytes().to_owned()
}

#[cfg(unix)]
pub(crate) fn decode_path(bytes: Vec<u8>) -> Result<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    Ok(std::ffi::OsString::from_vec(bytes).into())
}

#[cfg(windows)]
pub(crate) fn encode_path(path: &Path) -> Vec<u8> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().flat_map(u16::to_le_bytes).collect()
}

#[cfg(windows)]
pub(crate) fn decode_path(bytes: Vec<u8>) -> Result<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let mut pairs = bytes.chunks_exact(2);
    let wide: Vec<_> = pairs.by_ref().map(|p| u16::from_le_bytes([p[0], p[1]])).collect();
    if !pairs.remainder().is_empty() {
        return Err(crate::Error::Invalid("invalid catalog path encoding".into()));
    }
    Ok(std::ffi::OsString::from_wide(&wide).into())
}

#[cfg(unix)]
pub(crate) fn mount_for(root: &Path) -> io::Result<Option<PathBuf>> {
    use std::os::unix::fs::MetadataExt;
    let device = root.metadata()?.dev();
    for dir in root.ancestors() {
        if let Some(parent) = dir.parent()
            && parent.metadata()?.dev() != device
        {
            return Ok(Some(dir.to_owned()));
        }
    }
    Ok(None)
}

#[cfg(windows)]
pub(crate) fn mount_for(_: &Path) -> io::Result<Option<PathBuf>> {
    Ok(None)
}

pub(crate) fn mount_present(mount: &Path) -> io::Result<bool> {
    match mount_for(mount) {
        Ok(current) => Ok(current.as_deref() == Some(mount)),
        Err(e) if absent_root(&e) => Ok(false),
        Err(e) => Err(e),
    }
}

// Only an incremental scan hint. A lookup always verifies the complete file.
#[cfg(unix)]
pub(crate) fn stamp(m: &Metadata) -> io::Result<String> {
    use std::os::unix::fs::MetadataExt;
    Ok(format!("{}:{}:{}:{}:{}:{}:{}", m.dev(), m.ino(), m.len(), m.mtime(), m.mtime_nsec(), m.ctime(), m.ctime_nsec()))
}

#[cfg(windows)]
pub(crate) fn stamp(m: &Metadata) -> io::Result<String> {
    use std::os::windows::fs::MetadataExt;
    Ok(format!("{}:{}:{}", m.file_size(), m.creation_time(), m.last_write_time()))
}

/// On Windows, allow other readers but exclude writes and replacement while checking media.
pub(crate) fn open_media(path: &Path) -> io::Result<File> {
    let mut options = File::options();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        options.share_mode(FILE_SHARE_READ);
    }
    options.open(path)
}

pub(crate) fn digest(file: &mut File, mut cancel: impl FnMut() -> bool) -> io::Result<[u8; 32]> {
    file.rewind()?;
    let mut buf = vec![0; 128 * 1024];
    let mut hasher = blake3::Hasher::new();
    loop {
        if cancel() {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "catalog scan cancelled"));
        }
        let n = match file.read(&mut buf) {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            result => result?,
        };
        if n == 0 {
            return Ok(*hasher.finalize().as_bytes());
        }
        hasher.update(&buf[..n]);
    }
}

pub(crate) enum Probe {
    Ignored,
    Invalid(String),
    Media(Identity, MediaInfo),
}

pub(crate) fn probe(file: &File) -> io::Result<Probe> {
    let len = file.metadata()?.len();
    let mut header = [0; 12];
    if len < header.len() as u64 {
        return Ok(Probe::Ignored);
    }
    file.read_at(0, &mut header)?;
    if matches!(&header[..4], b"RIFF" | b"RF64" | b"BW64") && &header[8..] == b"WAVE" {
        return probe_wav(file);
    }
    let mut head = vec![0; len.min(65_536 + 16) as usize];
    file.read_at(0, &mut head)?;
    if !mxf::sniff(&head) {
        return Ok(Probe::Ignored);
    }
    let mxf = match mxf::open(file) {
        Ok(mxf) => mxf,
        Err(mxf::Error::Io(e)) if e.kind() != io::ErrorKind::UnexpectedEof => return Err(e),
        Err(e) => return Ok(Probe::Invalid(e.to_string())),
    };
    let [track] = mxf.tracks.as_slice() else { return Ok(Probe::Ignored) };
    let Some(uid) = track.file_package_uid else { return Ok(Probe::Ignored) };
    let Some(track) = mxf.op_atom_track_by_package(&uid, track.kind) else { return Ok(Probe::Ignored) };
    let kind = match track.kind {
        TrackKind::Picture => MediaKind::Picture,
        TrackKind::Sound => MediaKind::Audio,
        TrackKind::Data => return Ok(Probe::Ignored),
    };
    Ok(Probe::Media(
        Identity::MxfFilePackage(uid),
        MediaInfo { kind, codec: track.codec.name().to_owned(), mxf_track_id: Some(track.track_id), material_package_umid: mxf.material_package_uid },
    ))
}

fn probe_wav(file: &File) -> io::Result<Probe> {
    let decoder = match Decoder::open(file.try_clone()?, None, &Default::default()) {
        Ok(decoder) => decoder,
        Err(AudioError::Io(e)) => return Err(e),
        Err(e) => return Ok(Probe::Invalid(e.to_string())),
    };
    let info = decoder.info();
    let Some(uid) = info.bwf.as_ref().and_then(|bwf| bwf.umid.as_deref()) else { return Ok(Probe::Ignored) };
    Ok(Probe::Media(
        Identity::BroadcastWave(*uid),
        MediaInfo { kind: MediaKind::Audio, codec: info.codec.name().to_owned(), mxf_track_id: None, material_package_umid: None },
    ))
}
