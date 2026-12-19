//! Resumable export: a segmented export is committed segment by segment, and an interrupted
//! export is resumed from the last checkpoint instead of starting over.
//!
//! [`ResumableExportSession`] writes each finished segment (an `moof`+`mdat` fragment of a
//! fragmented MP4, a GOP-sized chunk, or any other self-contained byte range of the final file) to
//! its own file, then records it in an atomic JSON checkpoint: [write to a temporary file, sync,
//! rename](https://pubs.opengroup.org/onlinepubs/9699919799/functions/rename.html). The checkpoint
//! is updated only after the segment file is in place, so a crash can leave at most one orphaned
//! segment file that no checkpoint names; [`resume`](ResumableExportSession::resume) discards it
//! (and any recorded segment whose bytes no longer match its length and checksum) and reports the
//! exact next segment index and presentation time to continue from.
//!
//! A checkpoint has one live owner: opening a session takes an exclusive advisory lock on a
//! file in the session's `locks` directory, so a second handle over the same checkpoint (from
//! [`resume`](ResumableExportSession::resume) or [`create`](ResumableExportSession::create)) is
//! refused until the first is dropped, paused or finalized. Locks live apart from checkpoint
//! paths, so no checkpoint can occupy another checkpoint's lock. The lock is an
//! operating-system file lock released when the process exits, so a lock file left behind by a
//! crash never blocks the next resume; it is inert state, not a claim that survives the process.
//!
//! Crash recovery is claimed where directory durability is implemented: on Unix, every segment
//! and checkpoint rename is followed by a directory sync, so an interrupted export recovers to a
//! committed prefix. On Windows the file contents are synced but directory entry updates are
//! not, so recovery after a power loss is best effort (the latest rename may be lost or rolled
//! back, costing the most recent segments); a process crash is still consistent because each
//! file's bytes are complete before the checkpoint names them.
//!
//! [`finalize`](ResumableExportSession::finalize) publishes the assembled output and then records
//! that publication in the journal before removing the session. A crash or failed removal during
//! cleanup therefore leaves a terminal journal, which the next
//! [`resume`](ResumableExportSession::resume) retires instead of mistaking the surviving segments
//! for unfinished work and shortening the journal; a finalize that cannot finish cleanup reports
//! the error instead of returning success with media left behind.
//!
//! Segments must be committed in order, with contiguous presentation-time ranges: no gaps and no
//! repeats. The caller owns encoding; this module only owns durability of the bytes already made.

use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Checkpoint file name inside the session directory.
pub const CHECKPOINT_FILE_NAME: &str = "checkpoint.json";
/// Directory holding the committed segment files for a [`CHECKPOINT_FILE_NAME`] checkpoint,
/// inside the session directory. A checkpoint at any other path gets a directory bound to its
/// file name, so sessions sharing a directory cannot clear each other's segments.
pub const SEGMENTS_DIR_NAME: &str = "segments";
/// Directory holding the advisory-lock files that mark each checkpoint's live owner, inside the
/// session directory. Locks live apart from checkpoint paths, so a checkpoint can never occupy
/// another checkpoint's lock.
pub const LOCKS_DIR_NAME: &str = "locks";
/// The checkpoint schema version this build writes and reads.
pub const CHECKPOINT_VERSION: u32 = 1;
/// Suffix of the advisory-lock file that marks a checkpoint's live owner, inside the session's
/// [`LOCKS_DIR_NAME`] directory. Public so a caller recovering a crashed session can recognise
/// it.
pub const OWNER_LOCK_SUFFIX: &str = ".lock";

/// Largest checkpoint a resume will read. Journals past this are refused, not parsed.
const MAX_CHECKPOINT_BYTES: u64 = 16 << 20;
/// Most segments one export may commit.
const MAX_SEGMENTS: usize = 1_000_000;
/// Attempts to open and lock the owner lock before giving up on a path that keeps changing.
const MAX_LOCK_ATTEMPTS: usize = 128;

/// A half-open presentation-time range `[start, end)` in the caller's timeline (for example the
/// movie timescale, or nanoseconds): the presentation times the segment's samples cover.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PtsRange {
    /// First presentation time in the segment.
    pub start: i64,
    /// Presentation time just past the segment's last sample.
    pub end: i64,
}

impl PtsRange {
    /// The range `[start, end)`.
    pub fn new(start: i64, end: i64) -> Self {
        Self { start, end }
    }
}

/// One committed segment, as recorded in the checkpoint.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SegmentRecord {
    /// Segment index, consecutive from the first committed segment.
    pub index: u64,
    /// Presentation-time range the segment covers.
    pub pts: PtsRange,
    /// Segment file length in bytes.
    pub byte_len: u64,
    /// [`segment_checksum`] of the segment file contents.
    pub checksum: u64,
}

/// FNV-1a 64-bit checksum of `bytes`. This is a torn-write detector for the resume path, not a
/// security hash: it proves the segment on disk is the segment that was committed, to the extent a
/// 64-bit non-cryptographic sum can.
pub fn segment_checksum(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Errors from the resumable export session.
#[derive(Debug)]
pub enum Error {
    /// Reading or writing the session directory failed.
    Io(io::Error),
    /// The checkpoint is malformed, or a commit did not follow the previous segment.
    Invalid(String),
    /// A recorded segment file is missing, truncated, or no longer matches its checksum.
    SegmentMismatch(String),
    /// The checkpoint was written by a newer schema.
    UnsupportedVersion(u32),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "resumable export I/O error: {e}"),
            Error::Invalid(s) => write!(f, "invalid resumable export checkpoint: {s}"),
            Error::SegmentMismatch(s) => write!(f, "resumable export segment mismatch: {s}"),
            Error::UnsupportedVersion(v) => write!(f, "unsupported export checkpoint version {v}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

/// Result alias for this module.
pub type Result<T> = std::result::Result<T, Error>;

fn invalid<T>(msg: impl Into<String>) -> Result<T> {
    Err(Error::Invalid(msg.into()))
}

/// The journal of a resumable export: every committed segment, in order.
// Schema 1:
// `{"version":1,"segments":[{"index":0,"pts_start":0,"pts_end":512,"byte_len":99,"checksum":7}]}`
// Written by hand (no JSON dependency in this crate's build) and parsed strictly below: unknown
// keys, trailing data, and out-of-range numbers are all refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportCheckpoint {
    /// Schema version of the checkpoint.
    pub version: u32,
    /// Committed segments, in commit order, with consecutive indices and contiguous ranges.
    pub segments: Vec<SegmentRecord>,
    /// Set once the export's output has been published: the journal then records a completed
    /// export, and a resume retires the session instead of shortening the journal to whatever
    /// segments survived an interrupted cleanup.
    pub finalized: bool,
}

impl ExportCheckpoint {
    /// A checkpoint with no segments.
    pub fn empty() -> Self {
        Self { version: CHECKPOINT_VERSION, segments: Vec::new(), finalized: false }
    }

    /// The index the next committed segment must carry, or `None` before the first segment (whose
    /// index establishes the base of the sequence) and after a segment at `u64::MAX` (which has no
    /// successor and must never be reused).
    pub fn next_segment_index(&self) -> Option<u64> {
        self.segments.last().and_then(|s| s.index.checked_add(1))
    }

    /// The presentation time the next segment must start at, or `None` before the first segment.
    pub fn next_pts(&self) -> Option<i64> {
        self.segments.last().map(|s| s.pts.end)
    }

    /// The journal as JSON text.
    pub fn to_json(&self) -> String {
        let mut out = String::from("{\"version\":");
        out.push_str(&self.version.to_string());
        if self.finalized {
            out.push_str(",\"finalized\":true");
        }
        out.push_str(",\"segments\":[");
        for (i, s) in self.segments.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(&format!(
                "{{\"index\":{},\"pts_start\":{},\"pts_end\":{},\"byte_len\":{},\"checksum\":{}}}",
                s.index, s.pts.start, s.pts.end, s.byte_len, s.checksum
            ));
        }
        out.push_str("]}");
        out
    }

    /// Parse a journal written by [`to_json`](Self::to_json). Strict: the input must be exactly one
    /// checkpoint object; anything else (truncation, unknown keys, duplicate keys, a gap in the
    /// segment indices or ranges) is [`Error::Invalid`].
    pub fn from_json(text: &str) -> Result<Self> {
        if text.len() as u64 > MAX_CHECKPOINT_BYTES {
            return Err(Error::Invalid("checkpoint is too large".into()));
        }
        let mut p = Parser::new(text.as_bytes());
        let ck = p.checkpoint()?;
        p.finish()?;
        ck.validate()?;
        Ok(ck)
    }

    fn validate(&self) -> Result<()> {
        if self.version != CHECKPOINT_VERSION {
            return Err(Error::UnsupportedVersion(self.version));
        }
        if self.segments.len() > MAX_SEGMENTS {
            return Err(Error::Invalid("too many segments".into()));
        }
        for w in self.segments.windows(2) {
            let (a, b) = (w[0], w[1]);
            if a.index.checked_add(1) != Some(b.index) {
                return Err(Error::Invalid("segment indices are not consecutive".into()));
            }
            if b.pts.start != a.pts.end {
                return Err(Error::Invalid("segment ranges are not contiguous".into()));
            }
        }
        for s in &self.segments {
            if s.pts.end < s.pts.start {
                return Err(Error::Invalid("segment range ends before it starts".into()));
            }
            if s.byte_len == 0 {
                return Err(Error::Invalid("segment has no bytes".into()));
            }
        }
        Ok(())
    }
}

/// Minimal strict reader for the checkpoint schema above.
struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    fn skip_ws(&mut self) {
        while self.bytes.get(self.pos).is_some_and(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n')) {
            self.pos += 1;
        }
    }

    fn peek(&mut self) -> Result<u8> {
        self.skip_ws();
        self.bytes.get(self.pos).copied().ok_or_else(|| Error::Invalid("unexpected end of checkpoint".into()))
    }

    fn eat(&mut self, want: u8) -> Result<()> {
        if self.peek()? == want {
            self.pos += 1;
            Ok(())
        } else {
            Err(Error::Invalid(format!("expected `{}` at byte {}", want as char, self.pos)))
        }
    }

    fn eat_str(&mut self, want: &str) -> Result<()> {
        self.skip_ws();
        let rest = self.bytes.get(self.pos..).ok_or_else(|| Error::Invalid("unexpected end".into()))?;
        if rest.starts_with(want.as_bytes()) {
            self.pos += want.len();
            Ok(())
        } else {
            Err(Error::Invalid(format!("expected {want:?} at byte {}", self.pos)))
        }
    }

    fn integer(&mut self) -> Result<i128> {
        i128::parse_digits(self.digits()?)
    }

    fn digits(&mut self) -> Result<&'a [u8]> {
        self.skip_ws();
        let start = self.pos;
        if self.bytes.get(self.pos) == Some(&b'-') {
            self.pos += 1;
        }
        let first_digit = self.pos;
        while self.bytes.get(self.pos).is_some_and(|b| b.is_ascii_digit()) {
            self.pos += 1;
        }
        if self.pos == first_digit {
            return Err(Error::Invalid(format!("expected a number at byte {}", start)));
        }
        Ok(self.bytes.get(start..self.pos).unwrap_or(&[]))
    }

    fn u64_field(&mut self) -> Result<u64> {
        let v = self.integer()?;
        u64::try_from(v).map_err(|_| Error::Invalid("number out of range".into()))
    }

    fn i64_field(&mut self) -> Result<i64> {
        let v = self.integer()?;
        i64::try_from(v).map_err(|_| Error::Invalid("number out of range".into()))
    }

    fn u32_field(&mut self) -> Result<u32> {
        let v = self.integer()?;
        u32::try_from(v).map_err(|_| Error::Invalid("number out of range".into()))
    }

    fn checkpoint(&mut self) -> Result<ExportCheckpoint> {
        let mut version: Option<u32> = None;
        let mut segments: Option<Vec<SegmentRecord>> = None;
        let mut finalized: Option<bool> = None;
        self.eat(b'{')?;
        if self.peek()? == b'}' {
            self.pos += 1;
            return Err(Error::Invalid("empty checkpoint object".into()));
        }
        loop {
            if self.eat_str("\"version\"").is_ok() {
                if version.is_some() {
                    return Err(Error::Invalid("duplicate version".into()));
                }
                self.eat(b':')?;
                version = Some(self.u32_field()?);
            } else if self.eat_str("\"finalized\"").is_ok() {
                if finalized.is_some() {
                    return Err(Error::Invalid("duplicate finalized".into()));
                }
                self.eat(b':')?;
                if self.eat_str("true").is_ok() {
                    finalized = Some(true);
                } else if self.eat_str("false").is_ok() {
                    finalized = Some(false);
                } else {
                    return Err(Error::Invalid("finalized is not a boolean".into()));
                }
            } else if self.eat_str("\"segments\"").is_ok() {
                if segments.is_some() {
                    return Err(Error::Invalid("duplicate segments".into()));
                }
                self.eat(b':')?;
                segments = Some(self.segment_list()?);
            } else {
                return Err(Error::Invalid(format!("unknown checkpoint key at byte {}", self.pos)));
            }
            match self.peek()? {
                b',' => self.pos += 1,
                b'}' => {
                    self.pos += 1;
                    break;
                }
                _ => return Err(Error::Invalid("expected `,` or `}` in checkpoint".into())),
            }
        }
        match (version, segments) {
            (Some(version), Some(segments)) => Ok(ExportCheckpoint { version, segments, finalized: finalized.unwrap_or(false) }),
            _ => Err(Error::Invalid("checkpoint is missing version or segments".into())),
        }
    }

    fn segment_list(&mut self) -> Result<Vec<SegmentRecord>> {
        let mut out = Vec::new();
        self.eat(b'[')?;
        if self.peek()? == b']' {
            self.pos += 1;
            return Ok(out);
        }
        loop {
            if out.len() >= MAX_SEGMENTS {
                return Err(Error::Invalid("too many segments".into()));
            }
            out.push(self.segment()?);
            match self.peek()? {
                b',' => self.pos += 1,
                b']' => {
                    self.pos += 1;
                    break;
                }
                _ => return Err(Error::Invalid("expected `,` or `]` in segments".into())),
            }
        }
        Ok(out)
    }

    fn segment(&mut self) -> Result<SegmentRecord> {
        let (mut index, mut pts_start, mut pts_end, mut byte_len, mut checksum) = (None, None, None, None, None);
        self.eat(b'{')?;
        loop {
            if self.eat_str("\"index\"").is_ok() {
                if index.is_some() {
                    return Err(Error::Invalid("duplicate segment index".into()));
                }
                self.eat(b':')?;
                index = Some(self.u64_field()?);
            } else if self.eat_str("\"pts_start\"").is_ok() {
                if pts_start.is_some() {
                    return Err(Error::Invalid("duplicate segment pts_start".into()));
                }
                self.eat(b':')?;
                pts_start = Some(self.i64_field()?);
            } else if self.eat_str("\"pts_end\"").is_ok() {
                if pts_end.is_some() {
                    return Err(Error::Invalid("duplicate segment pts_end".into()));
                }
                self.eat(b':')?;
                pts_end = Some(self.i64_field()?);
            } else if self.eat_str("\"byte_len\"").is_ok() {
                if byte_len.is_some() {
                    return Err(Error::Invalid("duplicate segment byte_len".into()));
                }
                self.eat(b':')?;
                byte_len = Some(self.u64_field()?);
            } else if self.eat_str("\"checksum\"").is_ok() {
                if checksum.is_some() {
                    return Err(Error::Invalid("duplicate segment checksum".into()));
                }
                self.eat(b':')?;
                checksum = Some(self.u64_field()?);
            } else {
                return Err(Error::Invalid(format!("unknown segment key at byte {}", self.pos)));
            }
            match self.peek()? {
                b',' => self.pos += 1,
                b'}' => {
                    self.pos += 1;
                    break;
                }
                _ => return Err(Error::Invalid("expected `,` or `}` in segment".into())),
            }
        }
        match (index, pts_start, pts_end, byte_len, checksum) {
            (Some(index), Some(s), Some(e), Some(byte_len), Some(checksum)) => {
                Ok(SegmentRecord { index, pts: PtsRange { start: s, end: e }, byte_len, checksum })
            }
            _ => Err(Error::Invalid("segment is missing a field".into())),
        }
    }

    fn finish(&mut self) -> Result<()> {
        self.skip_ws();
        if self.pos == self.bytes.len() { Ok(()) } else { Err(Error::Invalid("trailing data after checkpoint".into())) }
    }
}

trait ParseDigits {
    fn parse_digits(digits: &[u8]) -> Result<i128>;
}

impl ParseDigits for i128 {
    fn parse_digits(digits: &[u8]) -> Result<i128> {
        let text = std::str::from_utf8(digits).map_err(|_| Error::Invalid("number is not text".into()))?;
        text.parse::<i128>().map_err(|_| Error::Invalid("number out of range".into()))
    }
}

fn segment_file_name(index: u64) -> String {
    format!("seg-{index:020}.bin")
}

/// A failed atomic write, keeping whether the rename had already published the new bytes: after
/// publication the on-disk state is the new one even when the directory sync that follows fails,
/// so callers must not go on writing from the old in-memory state.
struct AtomicWriteError {
    error: Error,
    published: bool,
}

static STAGING_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Create a uniquely named staging file beside `dest` exclusively, so a pre-existing file at a
/// predictable temporary name is never truncated. The caller owns the returned path and removes
/// it (only that path) when the operation fails before the rename.
fn create_staging_file(dest: &Path) -> Result<(PathBuf, fs::File)> {
    let dir = dest.parent().filter(|p| !p.as_os_str().is_empty()).map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    let base: String = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".to_string()).chars().take(48).collect();
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    for _ in 0..128 {
        let n = STAGING_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = dir.join(format!(".{base}.tmp-{}-{n}-{}-{}", std::process::id(), stamp.as_secs(), stamp.subsec_nanos()));
        match fs::OpenOptions::new().write(true).create_new(true).open(&candidate) {
            Ok(f) => return Ok((candidate, f)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err(Error::Io(io::Error::new(io::ErrorKind::AlreadyExists, "could not create a unique staging file")))
}

/// Sync a directory so a rename inside it survives a crash (best effort off Unix). A bare file
/// name has an empty parent, which means the current directory.
fn sync_dir(dir: &Path) -> Result<()> {
    let dir = if dir.as_os_str().is_empty() { Path::new(".") } else { dir };
    #[cfg(unix)]
    {
        fs::File::open(dir)?.sync_all()?;
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
    }
    Ok(())
}

/// Create `path` and any missing ancestors, syncing each newly created directory's parent entry:
/// syncing a directory does not persist the entry that names it in its parent.
fn ensure_dir_synced(path: &Path) -> Result<()> {
    if path.as_os_str().is_empty() || path.is_dir() {
        return Ok(());
    }
    let mut missing: Vec<PathBuf> = Vec::new();
    let mut cur = Some(path);
    while let Some(p) = cur {
        if p.as_os_str().is_empty() || p.exists() {
            break;
        }
        missing.push(p.to_path_buf());
        cur = p.parent();
    }
    fs::create_dir_all(path)?;
    for dir in missing.iter().rev() {
        if let Some(parent) = dir.parent() {
            sync_dir(parent)?;
        }
    }
    Ok(())
}

/// Write `bytes` to `path` through an exclusive staging file, sync, and rename over `path`. A
/// failed rename leaves the previous file at `path` untouched. A failed directory sync after the
/// rename is reported with `published`, because the new bytes are already in place.
fn write_atomic_inner(path: &Path, bytes: &[u8]) -> std::result::Result<(), AtomicWriteError> {
    let (tmp, mut f) = create_staging_file(path).map_err(|error| AtomicWriteError { error, published: false })?;
    let staged = (|| -> Result<()> {
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(())
    })();
    drop(f);
    if let Err(error) = staged {
        let _ = fs::remove_file(&tmp);
        return Err(AtomicWriteError { error, published: false });
    }
    if let Err(error) = rename_over(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(AtomicWriteError { error, published: false });
    }
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    sync_dir(parent).map_err(|error| AtomicWriteError { error, published: true })?;
    Ok(())
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    write_atomic_inner(path, bytes).map_err(|e| e.error)
}

fn rename_over(tmp: &Path, path: &Path) -> Result<()> {
    // One rename: it replaces the destination where the platform allows it, and where it does
    // not, the previous destination stays in place instead of being deleted ahead of a retry.
    fs::rename(tmp, path)?;
    Ok(())
}

/// The parent directory of a checkpoint path, `.` for a bare file name.
fn checkpoint_parent(path: &Path) -> PathBuf {
    path.parent().filter(|p| !p.as_os_str().is_empty()).map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."))
}

/// Raw platform bytes of the checkpoint's file name. Unlike `to_string_lossy`, this keeps
/// distinct non-UTF-8 names distinct, so storage derived from it is never shared by two
/// checkpoints.
fn checkpoint_name_bytes(checkpoint_path: &Path) -> &[u8] {
    checkpoint_path.file_name().unwrap_or(checkpoint_path.as_os_str()).as_encoded_bytes()
}

/// A readable prefix for a checkpoint's storage names; the checksum of
/// [`checkpoint_name_bytes`] is what actually separates distinct checkpoints.
fn sanitized_checkpoint_name(checkpoint_path: &Path) -> String {
    checkpoint_path
        .file_name()
        .unwrap_or(checkpoint_path.as_os_str())
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '-' })
        .take(32)
        .collect()
}

/// The directory holding a checkpoint's advisory lock, inside the checkpoint's parent.
fn lock_dir_for(checkpoint_path: &Path) -> PathBuf {
    checkpoint_parent(checkpoint_path).join(LOCKS_DIR_NAME)
}

/// Lock file path for a checkpoint: a name bound to the checkpoint's raw file name inside
/// [`LOCKS_DIR_NAME`]. A checkpoint must be directly in the session directory, so it can never
/// occupy a path inside the lock directory.
fn owner_lock_path(checkpoint_path: &Path) -> PathBuf {
    let mut name =
        OsString::from(format!("{}-{:016x}", sanitized_checkpoint_name(checkpoint_path), segment_checksum(checkpoint_name_bytes(checkpoint_path))));
    name.push(OWNER_LOCK_SUFFIX);
    lock_dir_for(checkpoint_path).join(name)
}

/// Take the checkpoint's exclusive advisory lock, held by the returned file for the session's
/// lifetime. The lock belongs to the open file, not the path, so the operating system releases it
/// when the process exits (or the file is closed) and a lock file left by a crash is reusable.
/// A second live handle fails here instead of running with a diverging in-memory journal.
fn acquire_owner_lock(checkpoint_path: &Path) -> Result<fs::File> {
    let path = owner_lock_path(checkpoint_path);
    let lock_dir = lock_dir_for(checkpoint_path);
    ensure_dir_synced(&lock_dir)?;
    for _ in 0..MAX_LOCK_ATTEMPTS {
        let file = match fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&path) {
            Ok(file) => file,
            // A session finishing between the directory creation above and this open can
            // remove the now-empty lock directory; recreate it and retry rather than
            // failing a lock that nothing holds.
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                ensure_dir_synced(&lock_dir)?;
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        match file.try_lock() {
            Ok(()) => {}
            Err(fs::TryLockError::WouldBlock) => {
                return Err(Error::Invalid(format!(
                    "the checkpoint at {} is owned by another live session; pause, finalize or drop it before resuming",
                    checkpoint_path.display()
                )));
            }
            Err(fs::TryLockError::Error(e)) => return Err(Error::Io(e)),
        }
        // A finalizer unlinks the lock file while still holding it; a contender that opened the
        // old file before that unlink and locks it only afterwards would otherwise own an
        // orphaned inode while a new session owns the file now at `path`.
        if lock_file_is_current(&file, &path)? {
            return Ok(file);
        }
    }
    Err(Error::Invalid(format!(
        "could not take exclusive ownership of the checkpoint at {}: its lock file keeps being replaced",
        checkpoint_path.display()
    )))
}

/// Whether `path` still names the file `file` locked.
///
/// On Unix the lock file can be unlinked and recreated while a contender holds an old handle, so
/// identity is checked exactly (device and inode). On Windows an unlinked but open file stays
/// delete-pending until every handle closes, so a replacement cannot be created at the path while
/// this handle is open and the locked file is necessarily the path's file; other platforms are
/// treated the same way.
fn lock_file_is_current(file: &fs::File, path: &Path) -> Result<bool> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let current = match fs::metadata(path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e.into()),
        };
        let owned = file.metadata()?;
        Ok(current.dev() == owned.dev() && current.ino() == owned.ino())
    }
    #[cfg(not(unix))]
    {
        let _ = (file, path);
        Ok(true)
    }
}

/// Lexically normalized absolute form of `path` (`.` and `..` resolved without touching disk).
fn absolute_normalized_path(path: &Path) -> PathBuf {
    let joined = if path.is_absolute() { path.to_path_buf() } else { std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")).join(path) };
    let mut out = PathBuf::new();
    for component in joined.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    if out.as_os_str().is_empty() {
        out.push(".");
    }
    out
}

/// `path` resolved through its longest existing ancestor, so aliases of a not-yet-created path
/// still compare equal to the things they would name.
fn resolved_path(path: &Path) -> PathBuf {
    let absolute = absolute_normalized_path(path);
    for ancestor in absolute.ancestors() {
        if ancestor.exists() {
            if let Ok(canonical) = fs::canonicalize(ancestor) {
                return match absolute.strip_prefix(ancestor) {
                    Ok(rest) => absolute_normalized_path(&canonical.join(rest)),
                    Err(_) => absolute.clone(),
                };
            }
            break;
        }
    }
    absolute
}

/// The segments directory name bound to a checkpoint file: the ordinary `checkpoint.json` keeps
/// [`SEGMENTS_DIR_NAME`], any other checkpoint name gets its own directory. The name is bound to
/// the checkpoint's raw file name bytes (not a lossy display form), so two distinct checkpoints
/// can never clear each other's segments.
fn segments_dir_name_for(checkpoint_path: &Path) -> String {
    let file_name = checkpoint_path.file_name();
    if file_name.is_some_and(|n| n == CHECKPOINT_FILE_NAME) {
        return SEGMENTS_DIR_NAME.to_string();
    }
    format!("segments-{}-{:016x}", sanitized_checkpoint_name(checkpoint_path), segment_checksum(checkpoint_name_bytes(checkpoint_path)))
}

fn segments_dir_for(work_dir: &Path, checkpoint_path: &Path) -> PathBuf {
    work_dir.join(segments_dir_name_for(checkpoint_path))
}

/// Refuse a checkpoint this build would write but [`ExportCheckpoint::from_json`] would refuse
/// as too large, before anything is written.
fn ensure_checkpoint_within_limit(checkpoint: &ExportCheckpoint, limit: u64) -> Result<()> {
    if checkpoint.to_json().len() as u64 > limit {
        return Err(Error::Invalid("checkpoint would exceed the largest journal a resume can reopen".into()));
    }
    Ok(())
}

fn file_checksum(path: &Path) -> Result<(u64, u64)> {
    let mut f = fs::File::open(path)?;
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut len: u64 = 0;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        for &b in &buf[..n] {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        len = len.saturating_add(n as u64);
    }
    Ok((len, hash))
}

/// An in-progress segmented export that can be paused, crashed, and resumed.
///
/// Create one with [`create`](Self::create), [`commit_segment`](Self::commit_segment) each finished
/// segment, and [`finalize`](Self::finalize) to assemble the output and clean the session up. After
/// any interruption (drop, kill, power loss), [`resume`](Self::resume) from the checkpoint path.
#[derive(Debug)]
pub struct ResumableExportSession {
    work_dir: PathBuf,
    checkpoint_path: PathBuf,
    checkpoint: ExportCheckpoint,
    /// A checkpoint rename published new bytes but its directory sync failed, so the on-disk
    /// journal and this in-memory one may disagree; the session must not write again. Dropping
    /// it and resuming reconciles from whatever the checkpoint file now holds.
    durability_uncertain: bool,
    /// The exclusive advisory lock making this session the checkpoint's only live owner. Held
    /// (never read) until the session is dropped; closing it releases the lock.
    _owner: fs::File,
}

impl ResumableExportSession {
    /// Start a fresh export in `work_dir` (created if needed), with the checkpoint at
    /// `work_dir/checkpoint.json`. Refuses to start over an existing checkpoint: resume that one
    /// instead, so a pause is never silently thrown away. Refuses while another live session owns
    /// the checkpoint.
    pub fn create(work_dir: impl AsRef<Path>) -> Result<Self> {
        let work_dir = work_dir.as_ref().to_path_buf();
        Self::create_at(work_dir.clone(), work_dir.join(CHECKPOINT_FILE_NAME))
    }

    /// Like [`create`](Self::create), with an explicit checkpoint path. The checkpoint's parent
    /// is the authoritative session directory (it is what [`resume`](Self::resume) derives), so
    /// `work_dir` must be that same directory; a different one is refused before anything is
    /// created or deleted.
    pub fn create_at(work_dir: impl AsRef<Path>, checkpoint_path: impl AsRef<Path>) -> Result<Self> {
        let work_dir = work_dir.as_ref().to_path_buf();
        let checkpoint_path = checkpoint_path.as_ref().to_path_buf();
        if resolved_path(&work_dir) != resolved_path(&checkpoint_parent(&checkpoint_path)) {
            return invalid("the checkpoint parent must be the session directory; resume derives it from the checkpoint path".to_string());
        }
        ensure_dir_synced(&checkpoint_parent(&checkpoint_path))?;
        // Take ownership before looking at the checkpoint, so two processes racing to create
        // or resume the same path cannot both proceed.
        let owner = acquire_owner_lock(&checkpoint_path)?;
        if checkpoint_path.exists() {
            return invalid("a checkpoint already exists there; resume it instead of creating over it".to_string());
        }
        let segments_dir = segments_dir_for(&work_dir, &checkpoint_path);
        ensure_dir_synced(&segments_dir)?;
        // Orphan segment files from a crash before the first checkpoint were never committed;
        // start from an empty segments directory. The directory is bound to this checkpoint
        // path, and that checkpoint does not exist yet, so these files cannot belong to a
        // paused session at another checkpoint path.
        clear_segment_files(&segments_dir)?;
        let session = Self { work_dir, checkpoint_path, checkpoint: ExportCheckpoint::empty(), durability_uncertain: false, _owner: owner };
        session.write_checkpoint(&session.checkpoint)?;
        Ok(session)
    }

    /// Resume the export whose checkpoint is at `checkpoint_path`.
    ///
    /// Takes exclusive ownership of the checkpoint first: another live session over the same
    /// checkpoint is refused, and a lock file left by a crashed one is reused (the operating
    /// system dropped its lock when the process exited).
    ///
    /// Every recorded segment file is checked for length and checksum. The first segment that
    /// fails (missing, truncated, or altered) and everything after it are discarded: their files
    /// are removed and the checkpoint is rewritten to the valid prefix, so the export continues at
    /// [`next_segment_index`](Self::next_segment_index) / [`next_pts`](Self::next_pts) with no
    /// duplicate or missing ranges. A checkpoint that does not parse at all is an error, never a
    /// silent reset to zero.
    pub fn resume(checkpoint_path: impl AsRef<Path>) -> Result<Self> {
        let checkpoint_path = checkpoint_path.as_ref().to_path_buf();
        let work_dir = checkpoint_parent(&checkpoint_path);
        let owner = acquire_owner_lock(&checkpoint_path)?;
        let text = read_checkpoint(&checkpoint_path)?;
        let mut checkpoint = ExportCheckpoint::from_json(&text)?;
        if checkpoint.finalized {
            // The output was already published before this checkpoint was written: finish
            // the interrupted retirement instead of treating the surviving segments as
            // unfinished work and shortening the journal to them. A removal that fails is
            // reported and leaves the terminal journal for the next attempt.
            let session = Self { work_dir, checkpoint_path, checkpoint, durability_uncertain: false, _owner: owner };
            session.cleanup()?;
            return Err(Error::Invalid("the export was already finalized: its output was published and the session has been retired".into()));
        }
        let segments_dir = segments_dir_for(&work_dir, &checkpoint_path);
        // Longest valid prefix: segment files are only trusted while they match the journal. A
        // read failure other than a missing file is not proof of damage: it propagates before
        // anything is pruned, so a later retry can still recover the intact segments.
        let mut valid = checkpoint.segments.len();
        for (i, s) in checkpoint.segments.iter().enumerate() {
            if !segment_intact(&segments_dir.join(segment_file_name(s.index)), s)? {
                valid = i;
                break;
            }
        }
        clear_tmp_files(&segments_dir);
        // An orphaned file for the next index (written but never checkpointed) is never part of
        // the assembled output, so it is removed even when every journaled segment is intact.
        if let Some(next) = checkpoint.next_segment_index() {
            let _ = fs::remove_file(segments_dir.join(segment_file_name(next)));
        }
        if valid < checkpoint.segments.len() {
            for s in checkpoint.segments.drain(valid..) {
                let _ = fs::remove_file(segments_dir.join(segment_file_name(s.index)));
            }
            let session = Self { work_dir, checkpoint_path, checkpoint, durability_uncertain: false, _owner: owner };
            session.write_checkpoint(&session.checkpoint)?;
            Ok(session)
        } else {
            Ok(Self { work_dir, checkpoint_path, checkpoint, durability_uncertain: false, _owner: owner })
        }
    }

    /// Commit one finished segment: its bytes land in the segments directory first, then the
    /// checkpoint naming them is atomically replaced. `index` must be
    /// [`next_segment_index`](Self::next_segment_index) and `pts.start` must be
    /// [`next_pts`](Self::next_pts); the first segment establishes both. Returns the updated
    /// checkpoint.
    pub fn commit_segment(&mut self, index: u64, pts: PtsRange, bytes: &[u8]) -> Result<ExportCheckpoint> {
        if self.durability_uncertain {
            return invalid("the checkpoint on disk may be newer than this session; drop it and resume instead of writing".to_string());
        }
        if bytes.is_empty() {
            return invalid("a segment with no bytes cannot be committed".to_string());
        }
        if pts.end < pts.start {
            return invalid("segment range ends before it starts".to_string());
        }
        if self.checkpoint.segments.len() >= MAX_SEGMENTS {
            return invalid("the segment limit for one export is reached".to_string());
        }
        if let Some(last) = self.checkpoint.segments.last() {
            let expected = match last.index.checked_add(1) {
                Some(expected) => expected,
                None => return invalid("the previous segment is u64::MAX, which has no successor index".to_string()),
            };
            if index != expected {
                return invalid(format!("expected segment index {expected}, got {index}"));
            }
            if pts.start != last.pts.end {
                return invalid(format!("expected segment range to start at {}, got {}", last.pts.end, pts.start));
            }
        }
        let record = SegmentRecord { index, pts, byte_len: bytes.len() as u64, checksum: segment_checksum(bytes) };
        let mut next = self.checkpoint.clone();
        next.segments.push(record);
        // Refuse a journal a resume could not reopen before the segment file is touched, so the
        // last resumable checkpoint stays the one on disk.
        ensure_checkpoint_within_limit(&next, MAX_CHECKPOINT_BYTES)?;
        let segments_dir = self.segments_dir();
        ensure_dir_synced(&segments_dir)?;
        write_atomic(&segments_dir.join(segment_file_name(index)), bytes)?;
        // The segment is durable; now make the journal name it. A failure before the checkpoint
        // rename leaves this session unchanged and the segment file an orphan the next commit
        // (or a resume) discards. A failure after it (the directory sync) means the disk journal
        // already names the segment while this session does not: mark the session uncertain so
        // no later write can silently undo the published record.
        match self.write_checkpoint_inner(&next) {
            Ok(()) => {
                self.checkpoint = next;
                Ok(self.checkpoint.clone())
            }
            Err(e) => {
                if e.published {
                    self.durability_uncertain = true;
                }
                Err(e.error)
            }
        }
    }

    fn segments_dir(&self) -> PathBuf {
        segments_dir_for(&self.work_dir, &self.checkpoint_path)
    }

    /// The current journal.
    pub fn checkpoint(&self) -> &ExportCheckpoint {
        &self.checkpoint
    }

    /// The checkpoint file this session writes.
    pub fn checkpoint_path(&self) -> &Path {
        &self.checkpoint_path
    }

    /// The session directory holding the checkpoint and segment files.
    pub fn work_dir(&self) -> &Path {
        &self.work_dir
    }

    /// The index the next committed segment must carry.
    pub fn next_segment_index(&self) -> Option<u64> {
        self.checkpoint.next_segment_index()
    }

    /// The presentation time the next segment must start at.
    pub fn next_pts(&self) -> Option<i64> {
        self.checkpoint.next_pts()
    }

    /// Pause the export: the current checkpoint is written out (it already is, after every commit)
    /// and returned, and the session is consumed. Dropping the session without pausing is equally
    /// resumable; pause exists so callers have an explicit, checked handoff point.
    pub fn pause(self) -> Result<ExportCheckpoint> {
        if self.durability_uncertain {
            return invalid("the checkpoint on disk may be newer than this session; resume it instead of pausing".to_string());
        }
        self.write_checkpoint(&self.checkpoint)?;
        Ok(self.checkpoint)
    }

    /// Assemble the final file at `output_path` from the committed segments, in order, and remove
    /// the session (segment files and checkpoint). Every segment is re-checked against the journal
    /// first; a mismatch is an error and the session is left intact for inspection or resume.
    /// The output is written to a temporary sibling and renamed into place. The completed
    /// publication is recorded in the journal before cleanup, so an interruption or failed
    /// removal is finished by the next [`resume`](Self::resume) instead of being mistaken for
    /// unfinished segments; a cleanup failure is reported even though the output is published.
    pub fn finalize(self, output_path: impl AsRef<Path>) -> Result<PathBuf> {
        let output_path = output_path.as_ref().to_path_buf();
        if self.durability_uncertain {
            return invalid("the checkpoint on disk may be newer than this session; resume it instead of finalizing".to_string());
        }
        if self.checkpoint.segments.is_empty() {
            return invalid("cannot finalize an export with no committed segments".to_string());
        }
        // Cleanup removes the checkpoint, the owner lock and the segments directory; an output
        // at any of those places would be published and then deleted (or would replace the lock's
        // identity), returning success for a path that does not exist or is no longer ours.
        // Output directly in the work directory (not the checkpoint) stays allowed.
        let resolved_output = resolved_path(&output_path);
        let segments_dir = self.segments_dir();
        let lock_dir = lock_dir_for(&self.checkpoint_path);
        if resolved_output == resolved_path(&self.checkpoint_path)
            || resolved_output == resolved_path(&segments_dir)
            || resolved_output.starts_with(resolved_path(&segments_dir))
            || resolved_output == resolved_path(&owner_lock_path(&self.checkpoint_path))
            || resolved_output.starts_with(resolved_path(&lock_dir))
        {
            return invalid("the output path is the checkpoint, its owner lock, or inside the session storage finalize cleans up".to_string());
        }
        for s in &self.checkpoint.segments {
            if !segment_intact(&segments_dir.join(segment_file_name(s.index)), s)? {
                return Err(Error::SegmentMismatch(format!("segment {} does not match the checkpoint", s.index)));
            }
        }
        if let Some(parent) = output_path.parent() {
            ensure_dir_synced(parent)?;
        }
        let (tmp, mut out) = create_staging_file(&output_path)?;
        let staged = (|| -> Result<()> {
            for s in &self.checkpoint.segments {
                let mut f = fs::File::open(segments_dir.join(segment_file_name(s.index)))?;
                io::copy(&mut f, &mut out)?;
            }
            out.sync_all()?;
            Ok(())
        })();
        drop(out);
        if let Err(error) = staged {
            let _ = fs::remove_file(&tmp);
            return Err(error);
        }
        if let Err(error) = rename_over(&tmp, &output_path) {
            let _ = fs::remove_file(&tmp);
            return Err(error);
        }
        sync_dir(&checkpoint_parent(&output_path))?;
        // Record the completed publication in the journal before removing anything: a crash
        // or a failed removal during cleanup then leaves a journal a resume recognises as
        // finished, instead of a journal whose segments are gone and which it would shorten
        // to empty. A failed write here leaves the segments in place; the journal is either
        // still resumable or already terminal, and both are recoverable.
        let mut finalized = self.checkpoint.clone();
        finalized.finalized = true;
        if let Err(e) = self.write_checkpoint_inner(&finalized) {
            return Err(e.error);
        }
        self.cleanup()?;
        Ok(output_path)
    }

    fn write_checkpoint(&self, checkpoint: &ExportCheckpoint) -> Result<()> {
        self.write_checkpoint_inner(checkpoint).map_err(|e| e.error)
    }

    fn write_checkpoint_inner(&self, checkpoint: &ExportCheckpoint) -> std::result::Result<(), AtomicWriteError> {
        if self.durability_uncertain {
            return Err(AtomicWriteError {
                error: Error::Invalid("the checkpoint on disk may be newer than this session; resume it instead of writing".into()),
                published: false,
            });
        }
        let bytes = checkpoint.to_json().into_bytes();
        if bytes.len() as u64 > MAX_CHECKPOINT_BYTES {
            return Err(AtomicWriteError {
                error: Error::Invalid("checkpoint would exceed the largest journal a resume can reopen".into()),
                published: false,
            });
        }
        ensure_dir_synced(&checkpoint_parent(&self.checkpoint_path)).map_err(|error| AtomicWriteError { error, published: false })?;
        write_atomic_inner(&self.checkpoint_path, &bytes)
    }

    /// Remove the session's storage after its journal recorded a completed export. Segment and
    /// journal removals are reported: a successful return must not leave media behind. Lock
    /// bookkeeping stays best effort, because the OS lock (not the file) is the ownership claim
    /// and it is released when the session drops. A failed removal leaves the terminal journal
    /// in place, so a later resume finishes the retirement.
    fn cleanup(self) -> Result<()> {
        let segments_dir = self.segments_dir();
        let mut first_error: Option<io::Error> = None;
        match fs::read_dir(&segments_dir) {
            Ok(entries) => {
                for e in entries.flatten() {
                    if let Err(e) = fs::remove_file(e.path()) {
                        first_error.get_or_insert(e);
                    }
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => {
                first_error.get_or_insert(e);
            }
        }
        if first_error.is_none() {
            match fs::remove_dir(&segments_dir) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => {
                    first_error.get_or_insert(e);
                }
            }
        }
        if first_error.is_none() {
            match fs::remove_file(&self.checkpoint_path) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => {
                    first_error.get_or_insert(e);
                }
            }
        }
        // The session is over, so its lock file can go too. The OS lock is held until `self`
        // drops; a crash instead leaves the file behind, and the next session locks it again.
        // A contender that locked the unlinked file detects the replacement on acquisition.
        // Best effort: on Windows the file stays delete-pending while this handle is open.
        let lock_path = owner_lock_path(&self.checkpoint_path);
        let _ = fs::remove_file(&lock_path);
        if let Some(lock_dir) = lock_path.parent() {
            let _ = fs::remove_dir(lock_dir);
        }
        // The session directory goes too when it is ours and now empty; a caller checkpoint
        // outside it or other files leave it in place.
        let _ = fs::remove_dir(&self.work_dir);
        match first_error {
            Some(e) => Err(e.into()),
            None => Ok(()),
        }
    }
}

fn read_checkpoint(path: &Path) -> Result<String> {
    let len = fs::metadata(path)?.len();
    if len > MAX_CHECKPOINT_BYTES {
        return Err(Error::Invalid("checkpoint is too large".into()));
    }
    let bytes = fs::read(path)?;
    String::from_utf8(bytes).map_err(|_| Error::Invalid("checkpoint is not UTF-8 text".into()))
}

/// Whether the segment at `path` still matches `record`. A missing file is `Ok(false)` (the
/// segment is gone and the tail can be recommitted); any other read failure propagates, because
/// an unreadable segment is not a damaged one and must not be pruned on suspicion.
fn segment_intact(path: &Path, record: &SegmentRecord) -> Result<bool> {
    match file_checksum(path) {
        Ok((len, sum)) => Ok(len == record.byte_len && sum == record.checksum),
        Err(Error::Io(e)) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

fn clear_segment_files(dir: &Path) -> Result<()> {
    if let Ok(entries) = fs::read_dir(dir) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with("seg-") {
                let _ = fs::remove_file(e.path());
            }
        }
    }
    Ok(())
}

fn clear_tmp_files(dir: &Path) {
    if let Ok(entries) = fs::read_dir(dir) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.ends_with(".tmp") || name.contains(".tmp-") {
                let _ = fs::remove_file(e.path());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opaque(tag: &str) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(b"segment");
        v.extend_from_slice(tag.as_bytes());
        v
    }

    #[test]
    fn commit_and_finalize_concatenates_in_order_and_cleans_up() {
        let dir = craft_media_testkit::private_dir("resumable-basic");
        let work = dir.join("session");
        let mut s = ResumableExportSession::create(&work).unwrap();
        let parts: Vec<Vec<u8>> = (0..3u8).map(|i| vec![i + 1; 40 + usize::from(i)]).collect();
        for (i, p) in parts.iter().enumerate() {
            let ck = s.commit_segment(i as u64, PtsRange::new(i as i64 * 100, i as i64 * 100 + 100), p).unwrap();
            assert_eq!(ck.segments.len(), i + 1);
            assert_eq!(ck.next_segment_index(), Some(i as u64 + 1));
            assert_eq!(ck.next_pts(), Some(i as i64 * 100 + 100));
        }
        // The journal on disk is the one in memory.
        let text = fs::read_to_string(s.checkpoint_path()).unwrap();
        assert_eq!(ExportCheckpoint::from_json(&text).unwrap(), *s.checkpoint());
        let out = s.finalize(dir.join("out.bin")).unwrap();
        let want: Vec<u8> = parts.concat();
        assert_eq!(fs::read(&out).unwrap(), want);
        assert!(!work.join(CHECKPOINT_FILE_NAME).exists(), "journal cleaned up");
        assert!(!work.join(SEGMENTS_DIR_NAME).exists(), "segments cleaned up");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn commit_rejects_gaps_duplicates_and_bad_ranges() {
        let dir = craft_media_testkit::private_dir("resumable-order");
        let work = dir.join("session");
        let mut s = ResumableExportSession::create(&work).unwrap();
        assert!(s.commit_segment(0, PtsRange::new(0, 100), &[]).is_err(), "empty segment");
        assert!(s.commit_segment(0, PtsRange::new(100, 0), b"x").is_err(), "backwards range");
        s.commit_segment(7, PtsRange::new(50, 150), b"first establishes the base").unwrap();
        assert!(s.commit_segment(7, PtsRange::new(150, 250), b"duplicate index").is_err());
        assert!(s.commit_segment(9, PtsRange::new(150, 250), b"skipped index").is_err());
        assert!(s.commit_segment(8, PtsRange::new(151, 250), b"pts gap").is_err());
        assert!(s.commit_segment(8, PtsRange::new(100, 250), b"pts overlap").is_err());
        let ck = s.commit_segment(8, PtsRange::new(150, 250), b"second").unwrap();
        assert_eq!(ck.segments.len(), 2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resume_after_crash_continues_at_the_exact_next_range() {
        let dir = craft_media_testkit::private_dir("resumable-crash");
        let work = dir.join("session");
        let ck_path = work.join(CHECKPOINT_FILE_NAME);
        {
            let mut s = ResumableExportSession::create(&work).unwrap();
            s.commit_segment(0, PtsRange::new(0, 100), b"aaaa").unwrap();
            s.commit_segment(1, PtsRange::new(100, 200), b"bbbbbb").unwrap();
            // A crash here: the next segment file was being written and is torn, and a temp file
            // from the checkpoint write was left behind. Neither was ever journalled.
            let seg2 = work.join(SEGMENTS_DIR_NAME).join(segment_file_name(2));
            fs::write(&seg2, b"to").unwrap();
            let tmp = work.join(SEGMENTS_DIR_NAME).join("seg-00000000000000000003.bin.tmp");
            fs::write(&tmp, b"partial").unwrap();
            // `s` drops here, as a killed process would leave things.
        }
        let mut s = ResumableExportSession::resume(&ck_path).unwrap();
        assert_eq!(s.next_segment_index(), Some(2));
        assert_eq!(s.next_pts(), Some(200));
        assert!(!work.join(SEGMENTS_DIR_NAME).join("seg-00000000000000000003.bin.tmp").exists());
        assert!(!work.join(SEGMENTS_DIR_NAME).join(segment_file_name(2)).exists(), "the unjournaled orphan is removed");
        s.commit_segment(2, PtsRange::new(200, 300), b"cc").unwrap();
        let out = s.finalize(dir.join("out.bin")).unwrap();
        assert_eq!(fs::read(&out).unwrap(), b"aaaabbbbbbcc");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resume_discards_the_first_corrupt_segment_and_everything_after_it() {
        let dir = craft_media_testkit::private_dir("resumable-corrupt");
        let work = dir.join("session");
        let ck_path = work.join(CHECKPOINT_FILE_NAME);
        let mut s = ResumableExportSession::create(&work).unwrap();
        s.commit_segment(0, PtsRange::new(0, 10), b"keep-me").unwrap();
        s.commit_segment(1, PtsRange::new(10, 20), b"damage-me").unwrap();
        s.commit_segment(2, PtsRange::new(20, 30), b"after-damage").unwrap();
        let seg1 = work.join(SEGMENTS_DIR_NAME).join(segment_file_name(1));
        let mut bytes = fs::read(&seg1).unwrap();
        bytes[0] ^= 0xFF;
        fs::write(&seg1, bytes).unwrap();
        drop(s);
        let mut s = ResumableExportSession::resume(&ck_path).unwrap();
        assert_eq!(s.checkpoint().segments.len(), 1, "only the intact head survives");
        assert_eq!(s.next_segment_index(), Some(1));
        assert_eq!(s.next_pts(), Some(10));
        s.commit_segment(1, PtsRange::new(10, 20), b"replacement").unwrap();
        let out = s.finalize(dir.join("out.bin")).unwrap();
        assert_eq!(fs::read(&out).unwrap(), b"keep-mereplacement");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resume_discards_truncated_and_missing_segment_tails() {
        for damage in ["truncate", "missing"] {
            let dir = craft_media_testkit::private_dir("resumable-tail");
            let work = dir.join("session");
            let ck_path = work.join(CHECKPOINT_FILE_NAME);
            let mut s = ResumableExportSession::create(&work).unwrap();
            s.commit_segment(0, PtsRange::new(0, 5), b"first").unwrap();
            s.commit_segment(1, PtsRange::new(5, 10), b"second-segment").unwrap();
            let seg1 = work.join(SEGMENTS_DIR_NAME).join(segment_file_name(1));
            if damage == "truncate" {
                fs::write(&seg1, b"sec").unwrap();
            } else {
                fs::remove_file(&seg1).unwrap();
            }
            drop(s);
            let s = ResumableExportSession::resume(&ck_path).unwrap();
            assert_eq!(s.checkpoint().segments.len(), 1, "{damage}");
            assert_eq!(s.next_pts(), Some(5), "{damage}");
            let _ = fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_finalized_journal_is_retired_not_shortened() {
        let dir = craft_media_testkit::private_dir("resumable-finalized");
        let work = dir.join("session");
        let ck_path = work.join(CHECKPOINT_FILE_NAME);
        {
            let mut s = ResumableExportSession::create(&work).unwrap();
            s.commit_segment(0, PtsRange::new(0, 10), b"first").unwrap();
            s.commit_segment(1, PtsRange::new(10, 20), b"second").unwrap();
        }
        // A crash after the output was published and the journal recorded it, before cleanup.
        let mut ck = ExportCheckpoint::from_json(&fs::read_to_string(&ck_path).unwrap()).unwrap();
        ck.finalized = true;
        fs::write(&ck_path, ck.to_json()).unwrap();
        let err = ResumableExportSession::resume(&ck_path).unwrap_err();
        assert!(matches!(err, Error::Invalid(ref m) if m.contains("already finalized")), "{err:?}");
        assert!(!ck_path.exists(), "the completed journal is retired, not shortened");
        assert!(!work.join(SEGMENTS_DIR_NAME).exists(), "its segments are retired with it");
    }

    #[test]
    fn finalize_records_publication_before_cleanup_so_a_failure_stays_recoverable() {
        let dir = craft_media_testkit::private_dir("resumable-finalize-cleanup");
        let work = dir.join("session");
        let ck_path = work.join(CHECKPOINT_FILE_NAME);
        let mut s = ResumableExportSession::create(&work).unwrap();
        s.commit_segment(0, PtsRange::new(0, 5), b"bytes").unwrap();
        // A directory in the segments directory cannot be removed as a file, so cleanup fails
        // after the output has been published.
        let blocker = work.join(SEGMENTS_DIR_NAME).join("blocker");
        fs::create_dir(&blocker).unwrap();
        let out = dir.join("out.bin");
        assert!(s.finalize(&out).is_err(), "a failed cleanup is reported, not hidden by success");
        assert_eq!(fs::read(&out).unwrap(), b"bytes", "the output was published");
        let ck = ExportCheckpoint::from_json(&fs::read_to_string(&ck_path).unwrap()).unwrap();
        assert!(ck.finalized, "the journal records the completed publication");
        fs::remove_dir(&blocker).unwrap();
        let err = ResumableExportSession::resume(&ck_path).unwrap_err();
        assert!(matches!(err, Error::Invalid(ref m) if m.contains("already finalized")), "{err:?}");
        assert!(!ck_path.exists(), "resume finished the retirement");
        assert!(!work.join(SEGMENTS_DIR_NAME).exists(), "without shortening anything");
    }

    #[test]
    fn a_second_live_handle_is_refused_and_a_dropped_one_resumes() {
        let dir = craft_media_testkit::private_dir("resumable-owner");
        let work = dir.join("session");
        let ck_path = work.join(CHECKPOINT_FILE_NAME);
        let mut first = ResumableExportSession::create(&work).unwrap();
        first.commit_segment(0, PtsRange::new(0, 10), b"first").unwrap();
        // While the first handle is live, a second one over the same checkpoint is refused:
        // otherwise the two in-memory journals could diverge and the older one overwrite the
        // newer one.
        let err = ResumableExportSession::resume(&ck_path).unwrap_err();
        assert!(matches!(err, Error::Invalid(ref m) if m.contains("owned by another live session")), "{err:?}");
        // Simulated crash: drop without pause. The lock file stays but holds no OS lock, so
        // the next resume reuses it and continues from the committed journal.
        drop(first);
        let mut resumed = ResumableExportSession::resume(&ck_path).unwrap();
        assert_eq!(resumed.next_pts(), Some(10));
        resumed.commit_segment(1, PtsRange::new(10, 20), b"second").unwrap();
        let out = resumed.finalize(dir.join("out.bin")).unwrap();
        assert_eq!(fs::read(&out).unwrap(), b"firstsecond");
        assert!(!work.exists(), "finalize removes the session directory and its lock file");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn pause_is_a_resumable_handoff() {
        let dir = craft_media_testkit::private_dir("resumable-pause");
        let work = dir.join("session");
        let ck_path = work.join(CHECKPOINT_FILE_NAME);
        let mut s = ResumableExportSession::create(&work).unwrap();
        s.commit_segment(0, PtsRange::new(0, 42), b"paused-here").unwrap();
        let ck = s.pause().unwrap();
        assert_eq!(ck.segments.len(), 1);
        let s = ResumableExportSession::resume(&ck_path).unwrap();
        assert_eq!(s.next_pts(), Some(42));
        let out = s.finalize(dir.join("out.bin")).unwrap();
        assert_eq!(fs::read(&out).unwrap(), b"paused-here");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn create_refuses_to_clobber_an_existing_checkpoint() {
        let dir = craft_media_testkit::private_dir("resumable-create");
        let work = dir.join("session");
        let s = ResumableExportSession::create(&work).unwrap();
        drop(s);
        assert!(matches!(ResumableExportSession::create(&work), Err(Error::Invalid(_))));
        // And finalizing with nothing committed is an error, not an empty output file.
        let dir2 = craft_media_testkit::private_dir("resumable-empty");
        let s = ResumableExportSession::create(dir2.join("session")).unwrap();
        assert!(matches!(s.finalize(dir2.join("out.bin")), Err(Error::Invalid(_))));
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&dir2);
    }

    #[test]
    fn finalize_refuses_a_segment_that_no_longer_matches() {
        let dir = craft_media_testkit::private_dir("resumable-finalize");
        let work = dir.join("session");
        let mut s = ResumableExportSession::create(&work).unwrap();
        s.commit_segment(0, PtsRange::new(0, 1), b"good").unwrap();
        let seg0 = work.join(SEGMENTS_DIR_NAME).join(segment_file_name(0));
        fs::write(&seg0, b"evil").unwrap();
        let out = dir.join("out.bin");
        assert!(matches!(s.finalize(&out), Err(Error::SegmentMismatch(_))));
        assert!(!out.exists(), "no output is assembled from damaged segments");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn hostile_checkpoints_are_errors_not_panics_or_resets() {
        let cases: &[&str] = &[
            "",
            "not json",
            "{\"version\":1,\"segments\":[",
            "{\"version\":1,\"segments\":[]} trailing",
            "{\"version\":1}",
            "{\"segments\":[]}",
            "{\"version\":1,\"version\":1,\"segments\":[]}",
            "{\"version\":1,\"segments\":[],\"extra\":true}",
            "{\"version\":1,\"finalized\":1,\"segments\":[]}",
            "{\"version\":1,\"finalized\":true,\"finalized\":true,\"segments\":[]}",
            "{\"version\":1,\"finalized\":tru,\"segments\":[]}",
            "{\"version\":1,\"segments\":[{\"index\":0,\"pts_start\":0,\"pts_end\":1,\"byte_len\":1,\"checksum\":1},{\"index\":2,\"pts_start\":1,\"pts_end\":2,\"byte_len\":1,\"checksum\":1}]}",
            "{\"version\":1,\"segments\":[{\"index\":0,\"pts_start\":0,\"pts_end\":1,\"byte_len\":1,\"checksum\":1},{\"index\":1,\"pts_start\":9,\"pts_end\":2,\"byte_len\":1,\"checksum\":1}]}",
            "{\"version\":1,\"segments\":[{\"index\":0,\"pts_start\":0,\"pts_end\":1,\"byte_len\":0,\"checksum\":1}]}",
            "{\"version\":1,\"segments\":[{\"index\":0,\"pts_start\":0,\"pts_end\":1,\"byte_len\":1}]}",
            "{\"version\":99999999999999999999999,\"segments\":[]}",
            "{\"version\":-1,\"segments\":[]}",
            "{\"version\":1,\"segments\":[],}",
            "{\"version\":1,\"segments\":[{\"index\":0,\"index\":1,\"pts_start\":0,\"pts_end\":1,\"byte_len\":1,\"checksum\":1}]}",
            "{\"version\":1,\"segments\":[{\"index\":18446744073709551615,\"pts_start\":0,\"pts_end\":1,\"byte_len\":1,\"checksum\":1},{\"index\":18446744073709551615,\"pts_start\":1,\"pts_end\":2,\"byte_len\":1,\"checksum\":1}]}",
        ];
        for text in cases {
            assert!(ExportCheckpoint::from_json(text).is_err(), "accepted hostile checkpoint: {text:?}");
        }
        assert!(matches!(ExportCheckpoint::from_json("{\"version\":2,\"segments\":[]}"), Err(Error::UnsupportedVersion(2))));
        // A hostile file on disk fails the resume the same way, and is left alone.
        let dir = craft_media_testkit::private_dir("resumable-hostile");
        let work = dir.join("session");
        fs::create_dir_all(&work).unwrap();
        let ck = work.join(CHECKPOINT_FILE_NAME);
        fs::write(&ck, "{\"version\":1,\"segm").unwrap();
        assert!(matches!(ResumableExportSession::resume(&ck), Err(Error::Invalid(_))));
        assert!(ck.exists(), "a malformed checkpoint is never silently discarded");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn checkpoint_json_round_trips_and_is_order_tolerant() {
        let ck = ExportCheckpoint {
            version: 1,
            segments: vec![
                SegmentRecord { index: 3, pts: PtsRange::new(-50, 0), byte_len: 9, checksum: 7 },
                SegmentRecord { index: 4, pts: PtsRange::new(0, 25), byte_len: 1, checksum: u64::MAX },
            ],
            finalized: false,
        };
        assert_eq!(ExportCheckpoint::from_json(&ck.to_json()).unwrap(), ck);
        let mut done = ck.clone();
        done.finalized = true;
        assert_eq!(ExportCheckpoint::from_json(&done.to_json()).unwrap(), done, "the terminal flag round-trips");
        let shuffled = "{\"segments\":[{\"checksum\":7,\"byte_len\":9,\"pts_end\":0,\"pts_start\":-50,\"index\":3},{\"index\":4,\"pts_start\":0,\"pts_end\":25,\"byte_len\":1,\"checksum\":18446744073709551615}],\"version\":1}";
        assert_eq!(ExportCheckpoint::from_json(shuffled).unwrap(), ck);
        assert_eq!(segment_checksum(b""), 0xcbf2_9ce4_8422_2325);
        assert_ne!(segment_checksum(&opaque("a")), segment_checksum(&opaque("b")));
    }

    #[test]
    fn max_segment_index_has_no_successor_and_is_never_reused() {
        let valid = "{\"version\":1,\"segments\":[{\"index\":18446744073709551614,\"pts_start\":0,\"pts_end\":1,\"byte_len\":1,\"checksum\":1},{\"index\":18446744073709551615,\"pts_start\":1,\"pts_end\":2,\"byte_len\":1,\"checksum\":1}]}";
        let ck = ExportCheckpoint::from_json(valid).unwrap();
        assert_eq!(ck.next_segment_index(), None, "u64::MAX has no successor");

        let dir = craft_media_testkit::private_dir("resumable-max-index");
        let work = dir.join("session");
        let mut s = ResumableExportSession::create(&work).unwrap();
        s.commit_segment(u64::MAX - 1, PtsRange::new(0, 1), b"a").unwrap();
        s.commit_segment(u64::MAX, PtsRange::new(1, 2), b"b").unwrap();
        assert!(s.commit_segment(u64::MAX, PtsRange::new(2, 3), b"c").is_err(), "no commit after u64::MAX");
        let seg_max = work.join(SEGMENTS_DIR_NAME).join(segment_file_name(u64::MAX));
        assert_eq!(fs::read(&seg_max).unwrap(), b"b", "the u64::MAX segment file was not overwritten");
        let out = s.finalize(dir.join("out.bin")).unwrap();
        assert_eq!(fs::read(&out).unwrap(), b"ab");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn create_at_refuses_a_work_dir_that_is_not_the_checkpoint_parent() {
        let dir = craft_media_testkit::private_dir("resumable-mismatch");
        let work = dir.join("a");
        let checkpoint = dir.join("b").join("checkpoint.json");
        assert!(matches!(ResumableExportSession::create_at(&work, &checkpoint), Err(Error::Invalid(_))));
        assert!(!work.exists() && !dir.join("b").exists(), "nothing was created or deleted");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_session_never_clears_segments_owned_by_a_paused_custom_checkpoint() {
        let dir = craft_media_testkit::private_dir("resumable-custom-owner");
        let work = dir.join("session");
        let custom = work.join("custom.json");
        {
            let mut s = ResumableExportSession::create_at(&work, &custom).unwrap();
            s.commit_segment(0, PtsRange::new(0, 10), b"owned").unwrap();
            s.pause().unwrap();
        }
        // The ordinary checkpoint path is free, but creating there must not touch the paused
        // custom checkpoint's segments.
        let other = ResumableExportSession::create(&work).unwrap();
        drop(other);
        let s = ResumableExportSession::resume(&custom).unwrap();
        assert_eq!(s.next_segment_index(), Some(1));
        assert_eq!(s.next_pts(), Some(10));
        let out = s.finalize(dir.join("out.bin")).unwrap();
        assert_eq!(fs::read(&out).unwrap(), b"owned");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn finalize_refuses_output_paths_that_cleanup_would_remove_and_stays_resumable() {
        let dir = craft_media_testkit::private_dir("resumable-overlap");
        let work = dir.join("session");
        let ck_path = work.join(CHECKPOINT_FILE_NAME);
        let mut s = ResumableExportSession::create(&work).unwrap();
        s.commit_segment(0, PtsRange::new(0, 5), b"inner").unwrap();
        assert!(matches!(s.finalize(&ck_path), Err(Error::Invalid(_))), "the checkpoint path itself");
        let s = ResumableExportSession::resume(&ck_path).unwrap();
        let in_segments = work.join(SEGMENTS_DIR_NAME).join("out.bin");
        assert!(matches!(s.finalize(&in_segments), Err(Error::Invalid(_))), "inside the segments directory");
        let s = ResumableExportSession::resume(&ck_path).unwrap();
        assert_eq!(s.next_pts(), Some(5), "rejections left the session resumable");
        let out = s.finalize(work.join("out.bin")).unwrap();
        assert_eq!(fs::read(&out).unwrap(), b"inner", "output directly in the work directory is allowed");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn finalize_refuses_the_owner_lock_path_as_output_and_stays_resumable() {
        let dir = craft_media_testkit::private_dir("resumable-lock-output");
        let work = dir.join("session");
        let ck_path = work.join(CHECKPOINT_FILE_NAME);
        let mut s = ResumableExportSession::create(&work).unwrap();
        s.commit_segment(0, PtsRange::new(0, 5), b"bytes").unwrap();
        assert!(matches!(s.finalize(owner_lock_path(&ck_path)), Err(Error::Invalid(_))), "the owner lock path itself");
        let s = ResumableExportSession::resume(&ck_path).unwrap();
        assert_eq!(s.next_pts(), Some(5), "the rejection left the session resumable");
        let out = s.finalize(dir.join("out.bin")).unwrap();
        assert_eq!(fs::read(&out).unwrap(), b"bytes");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_session_does_not_take_a_custom_checkpoint_at_the_ordinary_lock_name() {
        let dir = craft_media_testkit::private_dir("resumable-lock-name");
        let work = dir.join("session");
        // Under a sibling `<checkpoint>.lock` scheme this path is exactly the ordinary
        // checkpoint's lock file.
        let custom = work.join("checkpoint.json.lock");
        {
            let mut a = ResumableExportSession::create_at(&work, &custom).unwrap();
            a.commit_segment(0, PtsRange::new(0, 10), b"custom").unwrap();
            a.pause().unwrap();
        }
        let mut b = ResumableExportSession::create(&work).unwrap();
        b.commit_segment(0, PtsRange::new(0, 1), b"other").unwrap();
        b.finalize(dir.join("other.bin")).unwrap();
        let a = ResumableExportSession::resume(&custom).unwrap();
        assert_eq!(a.next_segment_index(), Some(1));
        assert_eq!(a.next_pts(), Some(10), "finalizing another export preserved the paused checkpoint");
        let out = a.finalize(dir.join("custom.bin")).unwrap();
        assert_eq!(fs::read(&out).unwrap(), b"custom");
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn distinct_non_utf8_checkpoint_names_do_not_share_storage() {
        let (a, b) = non_utf8_checkpoint_names();
        assert_eq!(a.to_string_lossy(), b.to_string_lossy(), "the names differ only in bytes the display form loses");
        let work = Path::new("work");
        assert_ne!(
            segments_dir_name_for(&work.join(&a)),
            segments_dir_name_for(&work.join(&b)),
            "segment storage is bound to the raw name, not its lossy display"
        );
        assert_ne!(owner_lock_path(&work.join(&a)), owner_lock_path(&work.join(&b)), "lock identities are distinct too");
    }

    #[cfg(unix)]
    fn non_utf8_checkpoint_names() -> (OsString, OsString) {
        use std::os::unix::ffi::OsStringExt;
        (OsString::from_vec(b"clip-\xFF.json".to_vec()), OsString::from_vec(b"clip-\xFE.json".to_vec()))
    }

    #[cfg(windows)]
    fn non_utf8_checkpoint_names() -> (OsString, OsString) {
        use std::os::windows::ffi::OsStringExt;
        // Unpaired surrogates: distinct UTF-16 units, one replacement character when displayed.
        let name = |unit: u16| OsString::from_wide(&[0x63, 0x6C, 0x69, 0x70, 0x2D, unit, 0x2E, 0x6A, 0x73, 0x6F, 0x6E]);
        (name(0xD800), name(0xDC00))
    }

    #[cfg(unix)]
    #[test]
    fn a_lock_on_a_replaced_owner_file_is_not_accepted() {
        let dir = craft_media_testkit::private_dir("resumable-lock-identity");
        let work = dir.join("session");
        let ck_path = work.join(CHECKPOINT_FILE_NAME);
        let first = ResumableExportSession::create(&work).unwrap();
        let lock_path = owner_lock_path(&ck_path);
        // A contender opens the lock file; a finalizer then unlinks it while still holding it,
        // and a new session creates a fresh file at the same path.
        let stale = fs::OpenOptions::new().read(true).write(true).open(&lock_path).unwrap();
        fs::remove_file(&lock_path).unwrap();
        let replacement = fs::OpenOptions::new().read(true).write(true).create_new(true).open(&lock_path).unwrap();
        replacement.try_lock().unwrap();
        drop(first);
        stale.try_lock().unwrap();
        assert!(!lock_file_is_current(&stale, &lock_path).unwrap(), "the stale handle does not own the file now at the path");
        assert!(lock_file_is_current(&replacement, &lock_path).unwrap());
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_lock_does_not_own_a_path_that_names_another_file() {
        let dir = craft_media_testkit::private_dir("resumable-lock-other");
        let a_path = dir.join("a.lock");
        let b_path = dir.join("b.lock");
        let a = fs::OpenOptions::new().read(true).write(true).create_new(true).open(&a_path).unwrap();
        let b = fs::OpenOptions::new().read(true).write(true).create_new(true).open(&b_path).unwrap();
        a.try_lock().unwrap();
        b.try_lock().unwrap();
        assert!(lock_file_is_current(&a, &a_path).unwrap());
        assert!(!lock_file_is_current(&a, &b_path).unwrap(), "a lock on one file does not own another path");
        assert!(!lock_file_is_current(&a, &dir.join("missing.lock")).unwrap(), "a vanished path is not owned");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resume_propagates_a_segment_read_failure_without_pruning() {
        let dir = craft_media_testkit::private_dir("resumable-unreadable");
        let work = dir.join("session");
        let ck_path = work.join(CHECKPOINT_FILE_NAME);
        let mut s = ResumableExportSession::create(&work).unwrap();
        s.commit_segment(0, PtsRange::new(0, 5), b"first").unwrap();
        s.commit_segment(1, PtsRange::new(5, 10), b"second").unwrap();
        let seg1 = work.join(SEGMENTS_DIR_NAME).join(segment_file_name(1));
        fs::remove_file(&seg1).unwrap();
        fs::create_dir(&seg1).unwrap();
        // The live handle owns the checkpoint; resume is attempted as a crashed export's would.
        drop(s);
        assert!(matches!(ResumableExportSession::resume(&ck_path), Err(Error::Io(_))), "a read failure is not corruption");
        let text = fs::read_to_string(&ck_path).unwrap();
        assert_eq!(ExportCheckpoint::from_json(&text).unwrap().segments.len(), 2, "nothing was pruned");
        fs::remove_dir(&seg1).unwrap();
        fs::write(&seg1, b"second").unwrap();
        let s = ResumableExportSession::resume(&ck_path).unwrap();
        assert_eq!(s.checkpoint().segments.len(), 2, "the intact segments recover on retry");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn staging_files_are_created_exclusively_and_never_truncate_existing_files() {
        let dir = craft_media_testkit::private_dir("resumable-staging");
        let work = dir.join("session");
        let mut s = ResumableExportSession::create(&work).unwrap();
        let checkpoint_tmp = work.join("checkpoint.json.tmp");
        fs::write(&checkpoint_tmp, b"keep-me").unwrap();
        s.commit_segment(0, PtsRange::new(0, 5), b"data!").unwrap();
        assert_eq!(fs::read(&checkpoint_tmp).unwrap(), b"keep-me", "checkpoint staging did not truncate the existing file");
        let out_tmp = dir.join("out.bin.tmp");
        fs::write(&out_tmp, b"keep-me-too").unwrap();
        let out = s.finalize(dir.join("out.bin")).unwrap();
        assert_eq!(fs::read(&out).unwrap(), b"data!");
        assert_eq!(fs::read(&out_tmp).unwrap(), b"keep-me-too", "output staging did not truncate the existing file");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn checkpoint_size_guard_refuses_journals_a_resume_cannot_reopen() {
        let ck = ExportCheckpoint {
            version: 1,
            segments: vec![SegmentRecord { index: 0, pts: PtsRange::new(0, 1), byte_len: 1, checksum: 1 }],
            finalized: false,
        };
        assert!(ensure_checkpoint_within_limit(&ck, 10).is_err());
        assert!(ensure_checkpoint_within_limit(&ck, 1_000_000).is_ok());
    }

    /// Six fragmented-MP4 fragments: commit half, "crash" (with a torn tail segment), resume,
    /// commit the rest, finalize, and demux: every frame is present exactly once.
    #[cfg(feature = "isobmff")]
    #[test]
    fn fragmented_mp4_resumes_mid_export_and_demuxes_complete() {
        use crate::isobmff::{AvcConfig, Brand, FragmentedWriter, SampleEntry, TrackConfig, WriteSample, WriterOptions};
        use std::sync::{Arc, Mutex};

        #[derive(Clone, Default)]
        struct Shared(Arc<Mutex<Vec<u8>>>);
        impl std::io::Write for Shared {
            fn write(&mut self, data: &[u8]) -> io::Result<usize> {
                self.0.lock().map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "lock"))?.extend_from_slice(data);
                Ok(data.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        let dir = craft_media_testkit::private_dir("resumable-fmp4");
        let work = dir.join("session");
        let ck_path = work.join(CHECKPOINT_FILE_NAME);
        let shared = Shared::default();
        let entry = SampleEntry::avc(AvcConfig::new(vec![vec![0x67, 0x42, 0, 0x1E]], vec![vec![0x68, 0xCE]], 4), 64, 48);
        let mut w = FragmentedWriter::new(shared.clone(), WriterOptions::new(Brand::Mp4));
        let v = w.add_track(TrackConfig::new(entry, 12_800)).unwrap();
        let mut segments: Vec<Vec<u8>> = Vec::new();
        let payloads: Vec<Vec<u8>> = (0..6u32).map(|i| vec![(i + 1) as u8; 24]).collect();
        for (i, p) in payloads.iter().enumerate() {
            let before = shared.0.lock().unwrap().len();
            w.write_sample(v, WriteSample { data: p, duration: 512, composition_offset: 0, is_sync: i % 3 == 0 }).unwrap();
            w.flush_fragment().unwrap();
            let now = shared.0.lock().unwrap();
            segments.push(now[before..].to_vec());
            assert!(!segments.last().unwrap().is_empty(), "fragment {i} produced bytes");
        }
        drop(w);
        let whole = shared.0.lock().unwrap().clone();
        assert_eq!(whole, segments.concat(), "fragments tile the whole output");

        // Commit the first half, then crash with a torn third segment on disk.
        let mut s = ResumableExportSession::create(&work).unwrap();
        for (i, seg) in segments.iter().take(3).enumerate() {
            s.commit_segment(i as u64, PtsRange::new(i as i64 * 512, i as i64 * 512 + 512), seg).unwrap();
        }
        let torn = work.join(SEGMENTS_DIR_NAME).join(segment_file_name(3));
        fs::write(&torn, &segments[3][..10]).unwrap();
        drop(s);

        // Resume and finish.
        let mut s = ResumableExportSession::resume(&ck_path).unwrap();
        assert_eq!(s.next_segment_index(), Some(3));
        assert_eq!(s.next_pts(), Some(1536));
        for (i, seg) in segments.iter().enumerate().skip(3) {
            s.commit_segment(i as u64, PtsRange::new(i as i64 * 512, i as i64 * 512 + 512), seg).unwrap();
        }
        let out = s.finalize(dir.join("movie.mp4")).unwrap();
        let bytes = fs::read(&out).unwrap();
        assert_eq!(bytes, whole, "final file is the uninterrupted export, byte for byte");

        // Demux it: all six frames, in order, no duplicates, no gaps.
        let f = crate::isobmff::open(bytes.as_slice()).unwrap();
        assert_eq!(f.tracks.len(), 1);
        let track = &f.tracks[0];
        assert_eq!(track.samples.len(), payloads.len());
        let mut prev_pts = i64::MIN;
        for (i, sample) in track.samples.iter().enumerate() {
            assert_eq!(f.read_sample(bytes.as_slice(), 0, i).unwrap(), payloads[i], "frame {i}");
            assert_eq!(sample.pts, i as i64 * 512, "frame {i} pts");
            assert!(sample.pts > prev_pts, "pts strictly increases at frame {i}");
            prev_pts = sample.pts;
            assert_eq!(sample.duration, 512);
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
