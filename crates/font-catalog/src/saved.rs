//! The saved font list ([`crate::Catalog::set_saved_list_dir`]): what a scan read from each font file, so the first scan
//! of the next launch reads only new and changed files.
//!
//! The list only answers for a file the scan has found: a path in it is compared with the paths of the found files and is
//! never opened. A list that is damaged, cut short, too large or written by another build of the app is not used, and
//! the scan reads every file.
//!
//! The file: [`MAGIC`], [`VERSION`], [`build`], then for each font file its path and its record, each after its
//! length, and at the end the [`digest`] of everything before it. Numbers are little-endian.

use std::collections::HashMap;
use std::fs::Metadata;
use std::io;
use std::path::Path;
use std::time::SystemTime;

use crate::confined::FoundIn;
use crate::scan::{Face, FaceInfo, IndexedStamp, Keys, LocalizedName, Outlines, Source};

/// The list's name in the folder the app gives.
pub(crate) const LIST_FILE: &str = "craft-font-list.bin";
const MAGIC: &[u8; 8] = b"CRFTFNTS";
/// The version of the list's layout.
const VERSION: u32 = 1;
/// This crate's code that reads a font file, and the code of the list itself.
const SCAN_CODE: u64 = {
    let code = digest(include_bytes!("scan.rs"), DIGEST_START);
    let code = digest(include_bytes!("suitcase.rs"), code);
    digest(include_bytes!("saved.rs"), code)
};
/// The largest list read or written.
const MAX_LIST: usize = 64 << 20;
/// How long a file must have been left alone when a scan starts for its record to be saved. A file system keeps times in
/// steps of up to two seconds (FAT), so a file changed twice within a step keeps its times.
const SETTLED: i128 = 3_000_000_000;

/// The age from which an unfinished file of an atomic write belongs to no write any more.
const ABANDONED: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

const DIGEST_START: u64 = 0xCBF2_9CE4_8422_2325;

/// The 64-bit FNV-1a hash of `bytes`, going on from `hash`.
const fn digest(bytes: &[u8], mut hash: u64) -> u64 {
    let mut rest = bytes;
    while let [first, tail @ ..] = rest {
        hash = (hash ^ *first as u64).wrapping_mul(0x0000_0100_0000_01B3);
        rest = tail;
    }
    hash
}

/// How much of the program's file tells its build: the headers, where the sizes of its parts are and where linkers put a
/// build id (the note of ELF, the UUID of Mach-O, the time stamp of PE).
const PROGRAM_START: u64 = 64 << 10;

/// The build of the program: [`SCAN_CODE`] with the size, modification time and [start](PROGRAM_START) of the program's
/// file. The crates that parse the tables have versions the app picks, which this crate can't see, so another build of
/// the app reads every file again. Looked at once, when the app names the list's folder: an update can replace the file
/// of a running program later. `None` when that file can't be read: no list is used or made then.
pub(crate) fn build() -> Option<u64> {
    static BUILD: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *BUILD.get_or_init(|| build_of(&std::env::current_exe().ok()?))
}

/// [`build`] of the program in the file at `path`.
fn build_of(path: &Path) -> Option<u64> {
    use std::io::Read as _;
    let program = std::fs::File::open(path).ok()?;
    let meta = program.metadata().ok()?;
    let mut start = Vec::new();
    program.take(PROGRAM_START).read_to_end(&mut start).ok()?;
    let modified = nanos(meta.modified().ok()?);
    Some(digest(&start, digest(&modified.to_le_bytes(), digest(&meta.len().to_le_bytes(), SCAN_CODE))))
}

/// A time in nanoseconds since 1970, negative before.
fn nanos(time: SystemTime) -> i128 {
    let nanos = |d: std::time::Duration| i128::try_from(d.as_nanos()).unwrap_or(i128::MAX);
    time.duration_since(SystemTime::UNIX_EPOCH).map_or_else(|before| -nanos(before.duration()), nanos)
}

/// The change time of the file at `path` in nanoseconds since 1970.
#[cfg(windows)]
fn change_time(path: &Path) -> Option<i128> {
    /// From 1601, where Windows starts to count, to 1970, in steps of 100 ns.
    const TO_1970: i128 = 116_444_736_000_000_000;
    #[cfg(feature = "system")]
    let time = craft_font_os_windows::change_time(path);
    #[cfg(not(feature = "system"))]
    let time: Option<i64> = {
        let _ = path;
        None
    };
    time.map(|time| (i128::from(time) - TO_1970) * 100)
}

/// The time now, for [`Identity::settled_by`].
pub(crate) fn now() -> i128 {
    let now = nanos(SystemTime::now());
    #[cfg(test)]
    let now = now + AHEAD.get();
    now
}

#[cfg(test)]
thread_local! {
    /// How far this thread's [`now`] is ahead, so a test needn't wait for a file it has just written to settle.
    pub(crate) static AHEAD: std::cell::Cell<i128> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
thread_local! {
    /// Run once by this thread's next scan, before it notes whether the first of its files is there.
    pub(crate) static DURING_RECALL: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    /// Run once by this thread's next scan, after it has noted which files are there and before it opens one.
    pub(crate) static AFTER_RECALL: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    /// Run once by this thread's next scan, after it has looked at the metadata of a file whose faces it may remember
    /// and before it opens that file.
    pub(crate) static AFTER_LOOK: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    /// Run once by this thread's next write of a list, after it has removed what can't stay in the list's place and
    /// before it writes.
    pub(crate) static BEFORE_WRITE: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(crate) fn recalling() {
    if let Some(step) = DURING_RECALL.take() {
        step();
    }
}

#[cfg(test)]
pub(crate) fn recalled() {
    if let Some(step) = AFTER_RECALL.take() {
        step();
    }
}

#[cfg(test)]
pub(crate) fn looked() {
    if let Some(step) = AFTER_LOOK.take() {
        step();
    }
}

#[cfg(test)]
fn cleared() {
    if let Some(step) = BEFORE_WRITE.take() {
        step();
    }
}

/// Which file a path led to, and in which state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Identity {
    len: u64,
    modified: Option<i128>,
    /// When the file's data or metadata last changed, which programs don't put back as they do the modification time:
    /// Unix's `ctime`, and on Windows the change time of file systems that keep one.
    changed: Option<i128>,
    /// The file's own number (Unix), or when the file was made (Windows, where a file written over or soon put in the
    /// place of a deleted one keeps the old time).
    id: u64,
}

impl Identity {
    /// The identity of the file at `path`, whose metadata is `meta`.
    pub(crate) fn of(path: &Path, meta: &Metadata) -> Self {
        let told = Self::told_by(meta);
        #[cfg(windows)]
        let told = Self { changed: change_time(path), ..told };
        #[cfg(not(windows))]
        let _ = path;
        told
    }

    /// The identity as metadata alone tells it: without the change time on Windows.
    fn told_by(meta: &Metadata) -> Self {
        #[cfg(unix)]
        let (changed, id) = {
            use std::os::unix::fs::MetadataExt as _;
            (Some(i128::from(meta.ctime()) * 1_000_000_000 + i128::from(meta.ctime_nsec())), meta.ino())
        };
        #[cfg(windows)]
        let (changed, id) = (None, std::os::windows::fs::MetadataExt::creation_time(meta));
        #[cfg(not(any(unix, windows)))]
        let (changed, id) = (None, 0);
        Self { len: meta.len(), modified: meta.modified().ok().map(nanos), changed, id }
    }

    /// Whether `meta` is still that of this file in this state, as far as metadata alone tells. On Windows that leaves
    /// out the change time, which takes opening the file; [`Self::of`] compares it when the next launch takes the faces
    /// from the list.
    pub(crate) fn is_still(&self, meta: &Metadata) -> bool {
        let now = Self::told_by(meta);
        now == Self { changed: now.changed.and(self.changed), ..*self }
    }

    /// The identity of the suitcase font at `path`, whose opened resource fork has the metadata `fork`: that has the
    /// fork's size, where the metadata of the file has the size of its data, which is empty.
    pub(crate) fn of_suitcase(path: &Path, fork: &Metadata) -> Self {
        Self { len: 0, ..Self::of(path, fork) }
    }

    /// Whether a file has this size and modification time.
    pub(crate) fn is_version(&self, len: u64, modified: Option<SystemTime>) -> bool {
        self.len == len && self.modified == modified.map(nanos)
    }

    /// Whether the file was left alone for [`SETTLED`] before `scan`, the time a scan started: a later change then shows
    /// in its times.
    pub(crate) fn settled_by(&self, scan: i128) -> bool {
        self.changed.or(self.modified).is_some_and(|time| time <= scan - SETTLED)
    }
}

/// What a list says of one font file.
pub(crate) struct Record {
    pub(crate) identity: Identity,
    /// Its faces, without the parts a scan works out itself: their path, source, stamp, confined folders and whether
    /// they are hidden or unlisted.
    pub(crate) faces: Vec<Face>,
}

/// A list read from disk: where each file's record is, read when the scan has found that file.
pub(crate) struct SavedList {
    /// By path, as [`path_bytes`] gives it.
    records: HashMap<Vec<u8>, Vec<u8>>,
    pub(crate) digest: u64,
}

impl SavedList {
    /// The list `bytes` hold; `None` unless this build of the app wrote them and they are whole.
    pub(crate) fn parse(bytes: &[u8]) -> Option<Self> {
        let (whole, end) = bytes.split_last_chunk::<8>()?;
        let mut body = Reader(whole);
        if body.take(MAGIC.len())? != MAGIC || body.u32()? != VERSION || body.u64()? != build()? {
            return None;
        }
        let end = u64::from_le_bytes(*end);
        if digest(whole, DIGEST_START) != end {
            return None;
        }
        let mut records = HashMap::new();
        while !body.0.is_empty() {
            records.insert(body.bytes()?.to_vec(), body.bytes()?.to_vec());
        }
        Some(Self { records, digest: end })
    }

    /// Whether the list has a record of the file at `path` that was not taken yet.
    pub(crate) fn has(&self, path: &Path) -> bool {
        path_bytes(path).is_some_and(|path| self.records.contains_key(&*path))
    }

    /// Takes the record of the file at `path` out of the list; `None` when there is none, or none that can be read.
    pub(crate) fn take(&mut self, path: &Path) -> Option<Record> {
        let record = self.records.remove(&*path_bytes(path)?)?;
        let mut record = Reader(&record);
        let identity = record.identity()?;
        let file_bytes = record.option(Reader::u64)?;
        let faces = record.list(|r| r.face(path, file_bytes))?;
        record.0.is_empty().then_some(Record { identity, faces })
    }
}

/// `path` as the list keeps it; `None` where the platform's paths have no lasting form.
fn path_bytes(path: &Path) -> Option<std::borrow::Cow<'_, [u8]>> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt as _;
        Some(path.as_os_str().as_bytes().into())
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt as _;
        Some(path.as_os_str().encode_wide().flat_map(u16::to_le_bytes).collect::<Vec<u8>>().into())
    }
    #[cfg(not(any(unix, windows)))]
    {
        path.to_str().map(|path| path.as_bytes().into())
    }
}

/// The list of `files` and its digest; `None` when the [`build`] is unknown. Files past [`MAX_LIST`] are left out, so
/// the next launch reads those.
pub(crate) fn encode<'a>(files: impl IntoIterator<Item = (&'a Path, &'a Identity, &'a [Face])>) -> Option<(Vec<u8>, u64)> {
    let mut files: Vec<_> = files.into_iter().collect();
    // In one order, so the same files give the same list.
    files.sort_by_key(|(path, ..)| *path);
    let mut out = Writer(Vec::new());
    out.0.extend_from_slice(MAGIC);
    out.0.extend_from_slice(&VERSION.to_le_bytes());
    out.0.extend_from_slice(&build()?.to_le_bytes());
    for (path, identity, faces) in files {
        let Some(path) = path_bytes(path) else { continue };
        let mut record = Writer(Vec::new());
        record.identity(identity);
        record.option(faces.first().and_then(|face| face.info.file_bytes), |w, bytes| w.0.extend_from_slice(&bytes.to_le_bytes()));
        record.list(faces, Writer::face);
        if out.0.len() + path.len() + record.0.len() + 16 > MAX_LIST {
            continue;
        }
        out.bytes(&path);
        out.bytes(&record.0);
    }
    let digest = digest(&out.0, DIGEST_START);
    out.0.extend_from_slice(&digest.to_le_bytes());
    Some((out.0, digest))
}

/// Whether other users have access to a file by its mode; never on Windows, where a file has no mode and [`write`] replaces it
/// with a private one.
fn is_open_to_others(meta: &Metadata) -> bool {
    #[cfg(unix)]
    // file/private-mode: allow(both callers ask about the mode alone, and on macOS `read` tries to remove the access control list)
    return std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o077 != 0;
    #[cfg(not(unix))]
    {
        let _ = meta;
        false
    }
}

/// Lets only the user read and write `file`, where a file has a mode ([`is_open_to_others`]).
fn make_private(file: &std::fs::File) -> io::Result<()> {
    #[cfg(unix)]
    return file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600));
    #[cfg(not(unix))]
    {
        let _ = file;
        Ok(())
    }
}

/// Opens the list at `path`; an error when a link or another thing than a file is there. On Unix the open itself refuses
/// a link, so one put there at any moment leads to no other file, and it waits for no writer of a named pipe.
fn open_list(path: &Path) -> io::Result<std::fs::File> {
    let not_a_file = || io::Error::new(io::ErrorKind::InvalidInput, "not a regular file");
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use rustix::fs::OFlags;
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits().cast_signed());
    }
    #[cfg(not(unix))]
    if !std::fs::symlink_metadata(path)?.is_file() {
        return Err(not_a_file());
    }
    let file = options.open(path)?;
    if file.metadata()?.is_file() { Ok(file) } else { Err(not_a_file()) }
}

/// Takes the access control list of `file`, opened at `path`, away. A file that others can still read by its mode keeps it,
/// since an entry can refuse them that. So does another file that is at `path` by now.
#[cfg(target_os = "macos")]
pub(crate) fn remove_access_list(path: &Path, file: &std::fs::File) {
    let _ = craft_owner_only::remove_access_list_if_private(path, file);
}

/// The bytes of the list in `dir`; `None` when there is none, one larger than [`MAX_LIST`], or a link in its place.
pub(crate) fn read(dir: &Path) -> Option<Vec<u8>> {
    use std::io::Read as _;
    let path = dir.join(LIST_FILE);
    let file = open_list(&path).ok()?;
    let limit = MAX_LIST as u64;
    let meta = file.metadata().ok()?;
    if meta.len() > limit {
        return None;
    }
    // A copy or a restored backup can be readable by others. The list is still good where this fails, as on a drive
    // that keeps no permissions.
    if is_open_to_others(&meta) {
        let _ = make_private(&file);
    }
    #[cfg(target_os = "macos")]
    remove_access_list(&path, &file);
    let mut bytes = Vec::new();
    // The file can grow after its size was looked at.
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() <= MAX_LIST).then_some(bytes)
}

/// Removes the unfinished lists ([`craft_atomic::temp_name`]) that apps ending during a write left in `dir`. Other
/// unfinished files there belong to what else the app keeps in its folder.
fn remove_abandoned(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let number = name.to_str().and_then(|name| name.strip_prefix('.')?.strip_prefix(LIST_FILE)?.strip_prefix('.')?.strip_suffix(".craft_tmp"));
        // Another file's name can start with the list's.
        if !number.is_some_and(|number| number.bytes().all(|b| b.is_ascii_digit() || b == b'-')) {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else { continue };
        let age = meta.modified().ok().and_then(|time| time.elapsed().ok());
        if meta.is_file() && age.is_some_and(|age| age >= ABANDONED) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Replaces the list in `dir` with `bytes` in one step, so another copy of the app reads the old one or the new one.
/// Paths can hold the user's name: only the user can read the file, and a `dir` made here, except on a Windows volume
/// that keeps no access lists.
pub(crate) fn write(dir: &Path, bytes: &[u8]) -> io::Result<()> {
    #[cfg(any(windows, target_os = "macos"))]
    craft_owner_only::create_private_dir_all_where_kept(dir)?;
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let mut folder = std::fs::DirBuilder::new();
        folder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut folder, 0o700);
        folder.create(dir)?;
    }
    // `.` for an empty `dir`, the current folder.
    let dir = std::fs::canonicalize(dir.join("."))?;
    let path = dir.join(LIST_FILE);
    remove_abandoned(&dir);
    // A replaced file keeps its permissions, and nothing is written where a link is: neither may be left at the list's
    // place. A list that can be made private stays there until the new one replaces it.
    let mut keeps_no_permissions = false;
    if let Ok(meta) = std::fs::symlink_metadata(&path)
        && (!meta.is_file() || is_open_to_others(&meta))
    {
        match open_list(&path).and_then(|list| make_private(&list).and_then(|()| list.metadata())) {
            // Some drives ignore new permissions without an error.
            Ok(meta) => keeps_no_permissions = is_open_to_others(&meta),
            Err(_) => std::fs::remove_file(&path)?,
        }
    }
    #[cfg(test)]
    cleared();
    // Refuses what was put there since: a link would lead the write to another file, and a file would give the list its
    // permissions. The name can be stored with other letter case.
    let is_as_left = |target: &Path| {
        let is_list = target.parent() == Some(&*dir) && target.file_name().is_some_and(|name| name.eq_ignore_ascii_case(LIST_FILE));
        let gives_access = !keeps_no_permissions && std::fs::symlink_metadata(target).is_ok_and(|meta| is_open_to_others(&meta));
        if is_list && !gives_access { Ok(()) } else { Err(io::Error::other("something else was put in the place of the font list")) }
    };
    // atomic/unflushed: allow(the next scan writes the list again)
    craft_atomic::WriteOptions::default().with_new_file_permissions(craft_atomic::NewFilePermissions::Private).atomic_write_checked(
        &path,
        |file| io::Write::write_all(file, bytes),
        is_as_left,
    )
}

struct Writer(Vec<u8>);

impl Writer {
    /// `bytes` after their length. Everything in a list comes from memory a scan holds to far less than 4 GiB.
    fn bytes(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(&u32::try_from(bytes.len()).unwrap_or(u32::MAX).to_le_bytes());
        self.0.extend_from_slice(bytes);
    }

    fn text(&mut self, text: &str) {
        self.bytes(text.as_bytes());
    }

    fn option<T>(&mut self, value: Option<T>, write: impl FnOnce(&mut Self, T)) {
        self.0.push(u8::from(value.is_some()));
        if let Some(value) = value {
            write(self, value);
        }
    }

    fn list<T>(&mut self, items: &[T], mut write: impl FnMut(&mut Self, &T)) {
        self.0.extend_from_slice(&u32::try_from(items.len()).unwrap_or(u32::MAX).to_le_bytes());
        for item in items {
            write(self, item);
        }
    }

    fn texts(&mut self, texts: &[String]) {
        self.list(texts, |w, text| w.text(text));
    }

    fn identity(&mut self, Identity { len, modified, changed, id }: &Identity) {
        self.0.extend_from_slice(&len.to_le_bytes());
        for time in [modified, changed] {
            self.option(*time, |w, time| w.0.extend_from_slice(&time.to_le_bytes()));
        }
        self.0.extend_from_slice(&id.to_le_bytes());
    }

    fn face(&mut self, face: &Face) {
        // Every field is named, so one added to a face is either saved here or left out by name.
        let Face { info, keys, unlisted: _, partly_read: _ } = face;
        let FaceInfo {
            family,
            style,
            legacy_family,
            legacy_style,
            localized_families,
            full_name,
            postscript_name,
            weight,
            width,
            italic,
            variations,
            variable,
            outlines,
            fs_type,
            code_pages,
            weight_class,
            family_class,
            panose,
            fixed_pitch,
            index,
            path: _,
            file_bytes: _,
            source: _,
            blob: _,
            indexed_stamp: _,
            hidden: _,
            found_in: _,
        } = info;
        self.text(family);
        self.text(style);
        for name in [legacy_family, legacy_style, full_name, postscript_name] {
            self.option(name.as_deref(), Self::text);
        }
        self.list(localized_families, |w, LocalizedName { language, name }| {
            w.option(language.as_deref(), Self::text);
            w.text(name);
        });
        for size in [weight, width] {
            self.0.extend_from_slice(&size.to_le_bytes());
        }
        for flag in [italic, variable, fixed_pitch] {
            self.0.push(u8::from(*flag));
        }
        self.list(variations, |w, (tag, value)| {
            w.0.extend_from_slice(tag);
            w.0.extend_from_slice(&value.to_le_bytes());
        });
        self.0.push(match outlines {
            Outlines::TrueType => 0,
            Outlines::Cff => 1,
            Outlines::Cff2 => 2,
            Outlines::Composite => 3,
            Outlines::ColorBitmap => 4,
        });
        self.0.extend_from_slice(&fs_type.to_le_bytes());
        for pages in code_pages {
            self.0.extend_from_slice(&pages.to_le_bytes());
        }
        self.option(*weight_class, |w, class| w.0.extend_from_slice(&class.to_le_bytes()));
        self.0.extend_from_slice(&family_class.to_le_bytes());
        self.0.extend_from_slice(panose);
        self.0.extend_from_slice(&index.to_le_bytes());
        let Keys { families, styles, legacy, full_names, postscript } = keys;
        for names in [families, styles, full_names, postscript] {
            self.texts(names);
        }
        self.list(legacy, |w, (family, style)| {
            w.text(family);
            w.text(style);
        });
    }
}

/// The bytes not read yet. Each read gives `None` past the end or for a value no writer writes.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(len)?;
        self.0 = rest;
        Some(taken)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    fn u16(&mut self) -> Option<u16> {
        self.array().map(u16::from_le_bytes)
    }

    fn u32(&mut self) -> Option<u32> {
        self.array().map(u32::from_le_bytes)
    }

    fn u64(&mut self) -> Option<u64> {
        self.array().map(u64::from_le_bytes)
    }

    fn f32(&mut self) -> Option<f32> {
        self.array().map(f32::from_le_bytes).filter(|v| v.is_finite())
    }

    fn flag(&mut self) -> Option<bool> {
        match self.array()? {
            [0] => Some(false),
            [1] => Some(true),
            _ => None,
        }
    }

    fn bytes(&mut self) -> Option<&'a [u8]> {
        let len = self.u32()?;
        self.take(usize::try_from(len).ok()?)
    }

    fn text(&mut self) -> Option<String> {
        std::str::from_utf8(self.bytes()?).ok().map(str::to_owned)
    }

    fn option<T>(&mut self, read: impl FnOnce(&mut Self) -> Option<T>) -> Option<Option<T>> {
        Some(if self.flag()? { Some(read(self)?) } else { None })
    }

    /// The items of a list. Its count sets nothing aside: every item takes bytes, so a false count ends with them.
    fn list<T>(&mut self, mut read: impl FnMut(&mut Self) -> Option<T>) -> Option<Vec<T>> {
        let mut items = Vec::new();
        for _ in 0..self.u32()? {
            items.push(read(self)?);
        }
        Some(items)
    }

    fn texts(&mut self) -> Option<Vec<String>> {
        self.list(Self::text)
    }

    fn identity(&mut self) -> Option<Identity> {
        let len = self.u64()?;
        let mut time = || self.option(|r| r.array().map(i128::from_le_bytes));
        let (modified, changed) = (time()?, time()?);
        Some(Identity { len, modified, changed, id: self.u64()? })
    }

    fn face(&mut self, path: &Path, file_bytes: Option<u64>) -> Option<Face> {
        let (family, style) = (self.text()?, self.text()?);
        let mut name = || self.option(Self::text);
        let (legacy_family, legacy_style, full_name, postscript_name) = (name()?, name()?, name()?, name()?);
        let localized_families = self.list(|r| Some(LocalizedName { language: r.option(Self::text)?, name: r.text()? }))?;
        let (weight, width) = (self.f32()?, self.f32()?);
        let (italic, variable, fixed_pitch) = (self.flag()?, self.flag()?, self.flag()?);
        let variations = self.list(|r| Some((r.array()?, r.f32()?)))?;
        let outlines = match self.array()? {
            [0] => Outlines::TrueType,
            [1] => Outlines::Cff,
            [2] => Outlines::Cff2,
            [3] => Outlines::Composite,
            [4] => Outlines::ColorBitmap,
            _ => return None,
        };
        let info = FaceInfo {
            family,
            style,
            legacy_family,
            legacy_style,
            localized_families,
            full_name,
            postscript_name,
            weight,
            width,
            italic,
            variations,
            variable,
            outlines,
            fs_type: self.u16()?,
            code_pages: [self.u32()?, self.u32()?],
            weight_class: self.option(Self::u16)?,
            family_class: self.array().map(i16::from_le_bytes)?,
            panose: self.array()?,
            fixed_pitch,
            index: self.u32()?,
            path: Some(path.to_path_buf()),
            file_bytes,
            source: Source::System,
            blob: None,
            indexed_stamp: IndexedStamp::default(),
            hidden: false,
            found_in: FoundIn::default(),
        };
        let (families, styles, full_names, postscript) = (self.texts()?, self.texts()?, self.texts()?, self.texts()?);
        let legacy = self.list(|r| Some((r.text()?, r.text()?)))?;
        Some(Face { info, keys: Keys { families, styles, legacy, full_names, postscript }, unlisted: false, partly_read: None })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A list of one file whose record is `record`, as a program other than this crate could write it.
    fn forged(record: &[u8]) -> Vec<u8> {
        let (mut list, _) = encode([]).unwrap();
        list.truncate(list.len() - 8);
        let mut list = Writer(list);
        list.bytes(&path_bytes(Path::new("/a.ttf")).unwrap());
        list.bytes(record);
        let end = digest(&list.0, DIGEST_START);
        list.0.extend_from_slice(&end.to_le_bytes());
        list.0
    }

    /// A whole list can still hold a record that says something false: that file is read, and nothing is set aside for a
    /// count or a length the record doesn't have the bytes for.
    #[test]
    fn a_record_with_false_counts_and_lengths_gives_no_faces() {
        let mut start = Writer(Vec::new());
        start.identity(&Identity { len: 1, modified: Some(1), changed: None, id: 1 });
        start.option(None::<u64>, |_, _| {});
        let start = start.0;
        for end in [&u32::MAX.to_le_bytes()[..], &[1, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF], &[0, 0, 0, 0, 7], &[]] {
            let list = forged(&[&start, end].concat());
            let mut list = SavedList::parse(&list).expect("the list is whole");
            assert!(list.take(Path::new("/a.ttf")).is_none(), "{end:?}");
        }
        let list = forged(&[&start[..], &[0; 4]].concat());
        assert!(SavedList::parse(&list).unwrap().take(Path::new("/a.ttf")).is_some_and(|record| record.faces.is_empty()));
    }

    /// A whole list in another layout or from another build of the app is not used.
    #[test]
    fn a_list_from_another_version_is_not_used() {
        let list = forged(&[]);
        assert!(SavedList::parse(&list).is_some());
        // The version, then the build.
        for at in [MAGIC.len(), MAGIC.len() + 4] {
            let mut other = list.clone();
            other[at] ^= 1;
            let whole = other.len() - 8;
            let end = digest(&other[..whole], DIGEST_START);
            other[whole..].copy_from_slice(&end.to_le_bytes());
            assert!(SavedList::parse(&other).is_none(), "byte {at}");
        }
    }

    /// A program that changed in size or time is another build, and one whose file is gone is none.
    #[test]
    fn a_replaced_program_is_another_build() {
        let root = crate::tests::temp("list-build");
        let _remove = crate::tests::RemoveOnDrop(root.clone());
        let program = root.join("app");
        assert_eq!(build_of(&program), None);
        std::fs::write(&program, b"one").unwrap();
        let first = build_of(&program);
        assert!(first.is_some());
        let modified = std::fs::metadata(&program).unwrap().modified().unwrap();
        let set = |time| std::fs::File::options().write(true).open(&program).unwrap().set_modified(time).unwrap();
        set(modified + std::time::Duration::from_secs(2));
        assert_ne!(build_of(&program), first);
        // A package can give every build the same time.
        for update in [&b"three"[..], b"two"] {
            std::fs::write(&program, update).unwrap();
            set(modified);
            assert_ne!(build_of(&program), first);
        }
        // Another copy, or the program unpacked again.
        std::fs::remove_file(&program).unwrap();
        std::fs::write(&program, b"one").unwrap();
        set(modified);
        assert_eq!(build_of(&program), first);
    }

    #[test]
    fn a_file_changed_just_before_the_scan_is_not_settled() {
        let file = |modified, changed| Identity { len: 1, modified, changed, id: 1 };
        let scan = 10 * SETTLED;
        assert!(file(Some(0), None).settled_by(scan));
        assert!(!file(Some(scan - 1), None).settled_by(scan));
        // A copied file keeps its old modification time.
        assert!(!file(Some(0), Some(scan - 1)).settled_by(scan));
        assert!(!file(None, None).settled_by(scan));
    }
}
