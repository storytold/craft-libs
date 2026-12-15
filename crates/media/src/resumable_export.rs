//! Crash-safe resumable export: a segmented export is committed segment by segment, and an
//! interrupted export is resumed from the last checkpoint instead of starting over.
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
//! Segments must be committed in order, with contiguous presentation-time ranges: no gaps and no
//! repeats. The caller owns encoding; this module only owns durability of the bytes already made.
//! One session directory is written by one process at a time.

use std::fmt;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

/// Checkpoint file name inside the session directory.
pub const CHECKPOINT_FILE_NAME: &str = "checkpoint.json";
/// Directory holding the committed segment files, inside the session directory.
pub const SEGMENTS_DIR_NAME: &str = "segments";
/// The checkpoint schema version this build writes and reads.
pub const CHECKPOINT_VERSION: u32 = 1;

/// Largest checkpoint a resume will read. Journals past this are refused, not parsed.
const MAX_CHECKPOINT_BYTES: u64 = 16 << 20;
/// Most segments one export may commit.
const MAX_SEGMENTS: usize = 1_000_000;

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
}

impl ExportCheckpoint {
    /// A checkpoint with no segments.
    pub fn empty() -> Self {
        Self { version: CHECKPOINT_VERSION, segments: Vec::new() }
    }

    /// The index the next committed segment must carry, or `None` before the first segment (whose
    /// index establishes the base of the sequence).
    pub fn next_segment_index(&self) -> Option<u64> {
        self.segments.last().map(|s| s.index.saturating_add(1))
    }

    /// The presentation time the next segment must start at, or `None` before the first segment.
    pub fn next_pts(&self) -> Option<i64> {
        self.segments.last().map(|s| s.pts.end)
    }

    /// The journal as JSON text.
    pub fn to_json(&self) -> String {
        let mut out = String::from("{\"version\":");
        out.push_str(&self.version.to_string());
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
            if b.index != a.index.saturating_add(1) {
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
        self.eat(b'{')?;
        if self.peek()? == b'}' {
            self.pos += 1;
            return Err(Error::Invalid("empty checkpoint object".into()));
        }
        loop {
            if version.is_some() && segments.is_some() {
                // Both fields read; only the closing brace may follow.
                self.eat(b'}')?;
                break;
            }
            if self.eat_str("\"version\"").is_ok() {
                if version.is_some() {
                    return Err(Error::Invalid("duplicate version".into()));
                }
                self.eat(b':')?;
                version = Some(self.u32_field()?);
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
            (Some(version), Some(segments)) => Ok(ExportCheckpoint { version, segments }),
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
                self.eat(b':')?;
                index = Some(self.u64_field()?);
            } else if self.eat_str("\"pts_start\"").is_ok() {
                self.eat(b':')?;
                pts_start = Some(self.i64_field()?);
            } else if self.eat_str("\"pts_end\"").is_ok() {
                self.eat(b':')?;
                pts_end = Some(self.i64_field()?);
            } else if self.eat_str("\"byte_len\"").is_ok() {
                self.eat(b':')?;
                byte_len = Some(self.u64_field()?);
            } else if self.eat_str("\"checksum\"").is_ok() {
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

fn tmp_sibling(path: &Path) -> PathBuf {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    path.with_file_name(format!("{name}.tmp"))
}

/// Sync a directory so a rename inside it survives a crash (best effort off Unix).
fn sync_dir(dir: &Path) -> Result<()> {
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

/// Write `bytes` to `path` through a temporary sibling, sync, and rename over `path`.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = tmp_sibling(path);
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    rename_over(&tmp, path)?;
    if let Some(parent) = path.parent() {
        sync_dir(parent)?;
    }
    Ok(())
}

fn rename_over(tmp: &Path, path: &Path) -> Result<()> {
    match fs::rename(tmp, path) {
        Ok(()) => Ok(()),
        Err(e) => {
            // Windows cannot rename over an existing file; fall back to remove + rename there.
            if path.exists() {
                let _ = fs::remove_file(path);
                fs::rename(tmp, path)?;
                Ok(())
            } else {
                Err(e.into())
            }
        }
    }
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
}

impl ResumableExportSession {
    /// Start a fresh export in `work_dir` (created if needed), with the checkpoint at
    /// `work_dir/checkpoint.json`. Refuses to start over an existing checkpoint: resume that one
    /// instead, so a pause is never silently thrown away.
    pub fn create(work_dir: impl AsRef<Path>) -> Result<Self> {
        let work_dir = work_dir.as_ref().to_path_buf();
        Self::create_at(work_dir.clone(), work_dir.join(CHECKPOINT_FILE_NAME))
    }

    /// Like [`create`](Self::create), with an explicit checkpoint path (its parent is the session
    /// directory the segment files live in).
    pub fn create_at(work_dir: impl AsRef<Path>, checkpoint_path: impl AsRef<Path>) -> Result<Self> {
        let work_dir = work_dir.as_ref().to_path_buf();
        let checkpoint_path = checkpoint_path.as_ref().to_path_buf();
        if checkpoint_path.exists() {
            return invalid("a checkpoint already exists there; resume it instead of creating over it".to_string());
        }
        fs::create_dir_all(work_dir.join(SEGMENTS_DIR_NAME))?;
        // Orphan segment files from a crash before the first checkpoint were never committed;
        // start from an empty segments directory.
        clear_segment_files(&work_dir.join(SEGMENTS_DIR_NAME))?;
        let session = Self { work_dir, checkpoint_path, checkpoint: ExportCheckpoint::empty() };
        session.write_checkpoint(&session.checkpoint)?;
        Ok(session)
    }

    /// Resume the export whose checkpoint is at `checkpoint_path`.
    ///
    /// Every recorded segment file is checked for length and checksum. The first segment that
    /// fails (missing, truncated, or altered) and everything after it are discarded: their files
    /// are removed and the checkpoint is rewritten to the valid prefix, so the export continues at
    /// [`next_segment_index`](Self::next_segment_index) / [`next_pts`](Self::next_pts) with no
    /// duplicate or missing ranges. A checkpoint that does not parse at all is an error, never a
    /// silent reset to zero.
    pub fn resume(checkpoint_path: impl AsRef<Path>) -> Result<Self> {
        let checkpoint_path = checkpoint_path.as_ref().to_path_buf();
        let work_dir = checkpoint_path.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
        let text = read_checkpoint(&checkpoint_path)?;
        let mut checkpoint = ExportCheckpoint::from_json(&text)?;
        let segments_dir = work_dir.join(SEGMENTS_DIR_NAME);
        clear_tmp_files(&segments_dir);
        // Longest valid prefix: segment files are only trusted while they match the journal.
        let mut valid = checkpoint.segments.len();
        for (i, s) in checkpoint.segments.iter().enumerate() {
            if !segment_intact(&segments_dir.join(segment_file_name(s.index)), s) {
                valid = i;
                break;
            }
        }
        if valid < checkpoint.segments.len() {
            for s in checkpoint.segments.drain(valid..) {
                let _ = fs::remove_file(segments_dir.join(segment_file_name(s.index)));
            }
            // An orphaned file for the next index (written but never checkpointed) goes too.
            if let Some(next) = checkpoint.next_segment_index() {
                let _ = fs::remove_file(segments_dir.join(segment_file_name(next)));
            }
            let session = Self { work_dir, checkpoint_path, checkpoint };
            session.write_checkpoint(&session.checkpoint)?;
            Ok(session)
        } else {
            Ok(Self { work_dir, checkpoint_path, checkpoint })
        }
    }

    /// Commit one finished segment: its bytes land in the segments directory first, then the
    /// checkpoint naming them is atomically replaced. `index` must be
    /// [`next_segment_index`](Self::next_segment_index) and `pts.start` must be
    /// [`next_pts`](Self::next_pts); the first segment establishes both. Returns the updated
    /// checkpoint.
    pub fn commit_segment(&mut self, index: u64, pts: PtsRange, bytes: &[u8]) -> Result<ExportCheckpoint> {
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
            if index != last.index.saturating_add(1) {
                return invalid(format!("expected segment index {}, got {index}", last.index.saturating_add(1)));
            }
            if pts.start != last.pts.end {
                return invalid(format!("expected segment range to start at {}, got {}", last.pts.end, pts.start));
            }
        }
        let record = SegmentRecord { index, pts, byte_len: bytes.len() as u64, checksum: segment_checksum(bytes) };
        let segments_dir = self.work_dir.join(SEGMENTS_DIR_NAME);
        fs::create_dir_all(&segments_dir)?;
        write_atomic(&segments_dir.join(segment_file_name(index)), bytes)?;
        let mut next = self.checkpoint.clone();
        next.segments.push(record);
        // The segment is durable; now make the journal name it. If this fails the session is
        // unchanged and the segment file is an orphan the next commit (or a resume) discards.
        self.write_checkpoint(&next)?;
        self.checkpoint = next;
        Ok(self.checkpoint.clone())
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
        self.write_checkpoint(&self.checkpoint)?;
        Ok(self.checkpoint)
    }

    /// Assemble the final file at `output_path` from the committed segments, in order, and remove
    /// the session (segment files and checkpoint). Every segment is re-checked against the journal
    /// first; a mismatch is an error and the session is left intact for inspection or resume.
    /// The output is written to a temporary sibling and renamed into place.
    pub fn finalize(self, output_path: impl AsRef<Path>) -> Result<PathBuf> {
        let output_path = output_path.as_ref().to_path_buf();
        if self.checkpoint.segments.is_empty() {
            return invalid("cannot finalize an export with no committed segments".to_string());
        }
        let segments_dir = self.work_dir.join(SEGMENTS_DIR_NAME);
        for s in &self.checkpoint.segments {
            if !segment_intact(&segments_dir.join(segment_file_name(s.index)), s) {
                return Err(Error::SegmentMismatch(format!("segment {} does not match the checkpoint", s.index)));
            }
        }
        if let Some(parent) = output_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let tmp = tmp_sibling(&output_path);
        {
            let mut out = fs::File::create(&tmp)?;
            for s in &self.checkpoint.segments {
                let mut f = fs::File::open(segments_dir.join(segment_file_name(s.index)))?;
                io::copy(&mut f, &mut out)?;
            }
            out.sync_all()?;
        }
        rename_over(&tmp, &output_path)?;
        if let Some(parent) = output_path.parent() {
            sync_dir(parent)?;
        }
        self.cleanup()?;
        Ok(output_path)
    }

    fn write_checkpoint(&self, checkpoint: &ExportCheckpoint) -> Result<()> {
        if let Some(parent) = self.checkpoint_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        write_atomic(&self.checkpoint_path, checkpoint.to_json().as_bytes())
    }

    fn cleanup(self) -> Result<()> {
        let segments_dir = self.work_dir.join(SEGMENTS_DIR_NAME);
        if let Ok(entries) = fs::read_dir(&segments_dir) {
            for e in entries.flatten() {
                let _ = fs::remove_file(e.path());
            }
        }
        let _ = fs::remove_dir(&segments_dir);
        let _ = fs::remove_file(&self.checkpoint_path);
        // The session directory goes too when it is ours and now empty; a caller checkpoint
        // outside it or other files leave it in place.
        let _ = fs::remove_dir(&self.work_dir);
        Ok(())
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

fn segment_intact(path: &Path, record: &SegmentRecord) -> bool {
    match file_checksum(path) {
        Ok((len, sum)) => len == record.byte_len && sum == record.checksum,
        Err(_) => false,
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
            if e.file_name().to_string_lossy().ends_with(".tmp") {
                let _ = fs::remove_file(e.path());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::sync::{Arc, Mutex};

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
            "{\"version\":1,\"segments\":[{\"index\":0,\"pts_start\":0,\"pts_end\":1,\"byte_len\":1,\"checksum\":1},{\"index\":2,\"pts_start\":1,\"pts_end\":2,\"byte_len\":1,\"checksum\":1}]}",
            "{\"version\":1,\"segments\":[{\"index\":0,\"pts_start\":0,\"pts_end\":1,\"byte_len\":1,\"checksum\":1},{\"index\":1,\"pts_start\":9,\"pts_end\":2,\"byte_len\":1,\"checksum\":1}]}",
            "{\"version\":1,\"segments\":[{\"index\":0,\"pts_start\":0,\"pts_end\":1,\"byte_len\":0,\"checksum\":1}]}",
            "{\"version\":1,\"segments\":[{\"index\":0,\"pts_start\":0,\"pts_end\":1,\"byte_len\":1}]}",
            "{\"version\":99999999999999999999999,\"segments\":[]}",
            "{\"version\":-1,\"segments\":[]}",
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
        };
        assert_eq!(ExportCheckpoint::from_json(&ck.to_json()).unwrap(), ck);
        let shuffled = "{\"segments\":[{\"checksum\":7,\"byte_len\":9,\"pts_end\":0,\"pts_start\":-50,\"index\":3},{\"index\":4,\"pts_start\":0,\"pts_end\":25,\"byte_len\":1,\"checksum\":18446744073709551615}],\"version\":1}";
        assert_eq!(ExportCheckpoint::from_json(shuffled).unwrap(), ck);
        assert_eq!(segment_checksum(b""), 0xcbf2_9ce4_8422_2325);
        assert_ne!(segment_checksum(&opaque("a")), segment_checksum(&opaque("b")));
    }

    /// Six fragmented-MP4 fragments: commit half, "crash" (with a torn tail segment), resume,
    /// commit the rest, finalize, and demux: every frame is present exactly once.
    #[cfg(feature = "isobmff")]
    #[test]
    fn fragmented_mp4_resumes_mid_export_and_demuxes_complete() {
        use crate::isobmff::{AvcConfig, Brand, FragmentedWriter, SampleEntry, TrackConfig, WriteSample, WriterOptions};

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
        let _ = Cursor::new(Vec::<u8>::new());
    }
}
