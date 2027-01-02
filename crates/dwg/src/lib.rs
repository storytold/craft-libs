//! DWG support through a DXF bridge.
//!
//! DWG files are read with the `acadrust` crate (MPL-2.0, used unmodified as a dependency) and
//! converted to DXF bytes for the caller's DXF reader; saving goes the other way. Keeping the
//! dependency behind this byte-level API prevents its document types from leaking to consumers.
//! Native targets only (the dependency memory-maps files).
//!
//! # Guardrails around the third-party decoder
//!
//! The decoder allocates tables and section buffers from sizes a (possibly damaged or hostile)
//! file declares, and once it starts it cannot be interrupted (an allocation failure aborts the
//! process, which `catch_unwind` cannot recover). Because the dependency is used unmodified, this
//! crate guards it from the outside:
//!
//! - Both directions reject oversized input *before* the decoder runs ([`Limits::max_dwg_bytes`]
//!   for DWG→DXF, [`Limits::max_dxf_bytes`] for DXF→DWG), and the DWG→DXF output is capped while
//!   it is written (`CappedWriter`).
//! - The reader and writer run inside `catch_unwind`, so a decode failure is reported instead of
//!   crashing.
//!
//! These bound the input- and output-size variants. A small file that declares a huge internal
//! table or section can still make the dependency allocate before any size is known, so the app
//! runs both directions in a child process ([`worker`]): what that kills is the child.
//!
//! Isolation is not optional for untrusted input. With no worker configured the conversion is
//! refused rather than run here, and a worker that cannot start is an error, so a missing worker
//! never turns into decoding a hostile file in the caller's process. [`worker::allow_in_process`]
//! is the explicit exception, for input the caller knows is trusted.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

/// DWG version codes we can write.
pub const VERSIONS: &[(&str, &str)] = &[
    ("AC1012", "R13"),
    ("AC1014", "R14"),
    ("AC1015", "2000"),
    ("AC1018", "2004"),
    ("AC1021", "2007"),
    ("AC1024", "2010"),
    ("AC1027", "2013"),
    ("AC1032", "2018"),
];

/// True when the bytes look like a DWG file (`AC10xx` magic).
pub fn is_dwg(bytes: &[u8]) -> bool {
    bytes.len() > 6 && bytes.starts_with(b"AC10") && bytes.get(4..6).is_some_and(|v| v.iter().all(u8::is_ascii_digit))
}

/// The DWG version code of a file (e.g. "AC1032").
pub fn version(bytes: &[u8]) -> Option<String> {
    is_dwg(bytes).then(|| String::from_utf8_lossy(bytes.get(0..6).unwrap_or_default()).to_string())
}

/// Size limits for reading a DWG file. DWG is compressed and the DXF text it converts to is
/// several times larger (about 6x in our tests: a 10 MB DWG becomes about 60 MB of DXF), so
/// the limits are generous for real drawings. They exist because a damaged file, or one the reader
/// misreads, can make the DWG reader produce a drawing thousands of times larger than the file.
///
/// These are fixed limits. Limits that follow the machine's free memory, and what they know of it,
/// are a [`LimitOptions`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Largest DWG file read at all (checked before reading starts). One section of the file may
    /// unpack to 1 GiB, and to twice this limit when that is more (in a 32-bit build, to less than
    /// 2 GiB).
    pub max_dwg_bytes: usize,
    /// Largest DXF rendition of a DWG (checked while it is written), and largest DXF converted
    /// to DWG (checked before the conversion starts).
    pub max_dxf_bytes: usize,
}

/// What a [`LimitOptions`] knows of the machine's free memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FreeMemory {
    /// The limit doesn't follow the memory ([`LimitOptions::fixed`], which [`Limits::DEFAULT`] is):
    /// an exceeded limit says the file is probably damaged.
    Fixed,
    /// The limit follows the memory, but this system's free memory isn't read (it is read on Linux,
    /// macOS and Windows, unless the reading fails) and [`MEMORY_ENV`] isn't set, so the limit is
    /// [`Limits::DEFAULT`]'s.
    NotRead,
    /// Bytes of free memory read from the operating system (for saving, with what the process
    /// holds).
    Read(u64),
    /// Bytes of free memory set with [`MEMORY_ENV`].
    Set(u64),
    /// What a save may take ([`LimitOptions::for_saving`]): the free memory plus what this process holds.
    /// Not free memory itself, so a message doesn't call it that.
    Budget(u64),
}

/// Environment variable giving the free memory to assume, in gigabytes (a positive number), for
/// [`LimitOptions::for_machine`] and [`LimitOptions::for_saving`]: for machines whose free memory this crate
/// can't read (it reads it on Linux, macOS and Windows), or to assume another figure than the one read. A figure
/// under [`Limits::DEFAULT_MEMORY`] gives the default limit, as on a machine with less free.
pub const MEMORY_ENV: &str = "CADCRAFT_MEMORY_GB";

impl Limits {
    /// Bytes of memory opening a DWG takes per byte of its DXF rendition: the rendition, its tag
    /// list, the entities staged while blocks are built and the finished drawing. Measured on two
    /// architects' plans of 238 MB: 8.6 (a 1.65 GB rendition, 14.2 GB resident) and 15.8 (a
    /// 1.61 GB rendition, 25.5 GB resident); 16 covers both.
    pub const MEMORY_PER_DXF_BYTE: u64 = 16;

    /// The free memory [`Self::DEFAULT`] assumes: 16 GB, for its 1 GB of DXF.
    pub const DEFAULT_MEMORY: u64 = 16 << 30;

    /// The 8 GiB cap for opening limits that follow memory, the default DXF limit of
    /// [`StreamLimits`], and the most one part of a worker request holds. A caller can set a
    /// larger fixed [`Limits`] or [`StreamLimits`] value. A request can have any number of parts.
    /// For opening, this cap assumes 128 GiB of memory, over three times what the largest plan
    /// measured so far needs (2.4 GiB of DXF). It bounds the rendition and the DXF reader's work
    /// on it. The DWG reader builds its own drawing before writing the rendition.
    pub const MAX_DXF_BYTES: u64 = 8 << 30;

    /// 512 MB of DWG, 1 GB of DXF (more than the DXF reader's group-code limit fills), assuming
    /// 16 GB of free memory. These are the limits of [`LimitOptions::fixed`] for the default, and
    /// what a machine with less free memory gets ([`LimitOptions::for_machine`]).
    pub const DEFAULT: Limits = Limits { max_dwg_bytes: 512 << 20, max_dxf_bytes: 1 << 30 };
}

/// The limits a DWG conversion runs under: the byte [`Limits`], and what they know of the machine's
/// free memory. Only limits that follow the memory ([`Self::for_machine`], [`Self::for_saving`])
/// say that memory was what ran short when the DXF limit is exceeded, and they say what was known
/// of it; [`Self::fixed`] limits say the file is probably damaged. Build one with a constructor and
/// read it with the accessors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LimitOptions {
    limits: Limits,
    memory: FreeMemory,
    max_tags: usize,
}

/// The DXF reader's default group-code budget: `craft_dxf::MAX_TAGS`. A build without the bridge
/// doesn't link the reader, so it states the same figure here.
#[cfg(not(no_dwg_bridge))]
const READER_DEFAULT_TAGS: usize = craft_dxf::MAX_TAGS;

/// The DXF reader's default group-code budget (`craft_dxf::MAX_TAGS`), stated here because a build
/// without the bridge doesn't link the reader.
#[cfg(no_dwg_bridge)]
const READER_DEFAULT_TAGS: usize = 100_000_000;

/// The operator's group-code budget in this build: the figure of `CADCRAFT_MAX_DXF_TAGS` when it is
/// a valid positive integer ([`craft_dxf::configured_max_tags`]), else `None`. A build without the
/// bridge doesn't link the reader, so it reads no such variable and has no configured budget; it
/// reads no DWG either.
#[cfg(not(no_dwg_bridge))]
fn configured_tags() -> Option<usize> {
    craft_dxf::configured_max_tags()
}

/// See the bridge build's [`configured_tags`]: this build reads no DWG and no operator budget.
#[cfg(no_dwg_bridge)]
fn configured_tags() -> Option<usize> {
    None
}

/// The group-code budget for reading a DXF of at most `max_dxf_bytes` bytes. A valid operator budget
/// (`configured`) is used as it is, whether it is above or below the default, so a lower one is a
/// real cap. Without one, the budget is [`derived_tags`]. The byte limit and this budget are
/// independent ceilings: neither is raised to admit exactly what the other admits.
fn tag_budget(max_dxf_bytes: usize, configured: Option<usize>) -> usize {
    configured.unwrap_or_else(|| derived_tags(max_dxf_bytes))
}

/// The derived group-code budget: [`READER_DEFAULT_TAGS`] at or below [`Limits::DEFAULT`]'s DXF
/// limit, and above it that budget scaled in proportion to the byte limit, rounded down
/// (`READER_DEFAULT_TAGS * max_dxf_bytes / Limits::DEFAULT.max_dxf_bytes`). The scaling saturates
/// rather than overflows, so any `max_dxf_bytes` gives a value without panicking.
fn derived_tags(max_dxf_bytes: usize) -> usize {
    let default_bytes = Limits::DEFAULT.max_dxf_bytes;
    if max_dxf_bytes <= default_bytes {
        return READER_DEFAULT_TAGS;
    }
    // Widened to u128 so the product of two usize-sized numbers cannot overflow; the saturation is
    // a guard for the arithmetic, not a reachable case.
    let scaled = (max_dxf_bytes as u128).saturating_mul(READER_DEFAULT_TAGS as u128) / (default_bytes as u128);
    usize::try_from(scaled).unwrap_or(usize::MAX)
}

impl LimitOptions {
    /// Options with `limits` and what they know of the memory, and the tag budget those limits give:
    /// the operator's valid budget ([`configured_tags`]) when there is one, else [`derived_tags`] of
    /// the DXF limit.
    fn new(limits: Limits, memory: FreeMemory) -> LimitOptions {
        LimitOptions { limits, memory, max_tags: tag_budget(limits.max_dxf_bytes, configured_tags()) }
    }

    /// The limits as given, which don't follow the memory: an exceeded DXF limit says the file is
    /// probably damaged. A [`Limits`] passed to the entry points that take one is these.
    pub fn fixed(limits: Limits) -> LimitOptions {
        Self::new(limits, FreeMemory::Fixed)
    }

    /// The limits for a machine with `free` bytes of memory to spare: the DXF may take what that
    /// holds at [`Limits::MEMORY_PER_DXF_BYTE`], never less than [`Limits::DEFAULT`]'s 1 GB (what a
    /// machine with less free memory got before) and never more than [`Limits::MAX_DXF_BYTES`]. So
    /// a damaged or hostile file's rendition can take what the machine has free, up to that cap,
    /// and a plain 238 MB architect's plan, whose rendition is 2.4 GB, opens on a workstation. A
    /// 32-bit build keeps [`Limits::DEFAULT`]: its 4 GB of address space can't hold a larger
    /// rendition at that rate. The figure is the caller's, not one read here, so the limits are
    /// [`FreeMemory::Fixed`].
    pub fn for_memory(free: u64) -> LimitOptions {
        Self::for_memory_in(free, usize::BITS)
    }

    /// [`Self::for_memory`] in a build whose addresses have `pointer_bits` bits.
    fn for_memory_in(free: u64, pointer_bits: u32) -> LimitOptions {
        Self::new(limits_within(free, most_memory(Work::Open, pointer_bits)), FreeMemory::Fixed)
    }

    /// The limits for this machine, for opening a DWG: [`Self::for_memory`] of its free memory
    /// ([`free_memory`]), or [`Limits::DEFAULT`]'s where that isn't known.
    pub fn for_machine() -> LimitOptions {
        Self::following(known_memory(set_memory(), os_free_memory()), Work::Open)
    }

    /// The limits for converting a drawing this process already holds, as saving it as DWG does:
    /// [`Self::for_memory`] of the free memory plus the memory the process holds now
    /// ([`craft_memory::held_beyond_available`]: on Linux without the files it has mapped, which
    /// the host's free memory counts already, or [`craft_memory::held`] where the room its cgroup
    /// leaves, which doesn't, gives less), without the cap of [`Limits::MAX_DXF_BYTES`], because the DXF
    /// is this process's own. A 32-bit build keeps the 1 GiB DXF limit of [`Limits::DEFAULT`].
    /// For opening a DWG, use [`Self::for_machine`]. The drawing being saved is part of what the
    /// process holds, and [`Limits::MEMORY_PER_DXF_BYTE`] counts the whole process (saving a 239 MB plan in process
    /// peaked at 12.5 bytes per byte of DXF with the open drawing included), so a drawing gets at
    /// least the limit it opened under unless something else has taken memory since. With a
    /// worker the conversion runs in a child that needs memory of its own while this process
    /// keeps the drawing, so there the figure is optimistic: a child that runs short is stopped
    /// and the save reported as failed, with the drawing still open, unless a memory limit this
    /// process shares with the child (a cgroup) stops both. A set [`MEMORY_ENV`] is taken
    /// as it is, as on opening, and where the free memory isn't known the limit is
    /// [`Limits::DEFAULT`]'s.
    pub fn for_saving() -> LimitOptions {
        let (free, held) = os_saving_memory();
        Self::following(saving_memory(set_memory(), free, held), Work::Save)
    }

    /// The limits for `work` with the free memory `memory` gives, or [`Limits::DEFAULT`]'s limits
    /// without a figure, carrying what was known.
    fn following(memory: FreeMemory, work: Work) -> LimitOptions {
        let limits = match memory {
            FreeMemory::Read(free) | FreeMemory::Set(free) | FreeMemory::Budget(free) => limits_within(free, most_memory(work, usize::BITS)),
            FreeMemory::Fixed | FreeMemory::NotRead => Limits::DEFAULT,
        };
        Self::new(limits, memory)
    }

    /// The byte limits, without what they know of the memory.
    pub fn limits(&self) -> Limits {
        self.limits
    }

    /// The group-code budget for reading a rendition of a DWG these options allow, for
    /// [`craft_dxf::parse_with_limit`]. A valid `CADCRAFT_MAX_DXF_TAGS` sets it, whether higher or
    /// lower than the default, and it is then a real cap. Without a valid one it is the default
    /// (`craft_dxf::MAX_TAGS`) at or below the default DXF byte limit ([`Limits::DEFAULT`]), and
    /// grows in proportion to [`Self::max_dxf_bytes`] above that. The budget and the byte limit are
    /// independent ceilings: a rendition within one may be refused by the other. The default reader
    /// budget is not raised for [`craft_dxf::parse`]. A DXF with more group codes than this is not
    /// converted to DWG.
    pub fn max_tags(&self) -> usize {
        self.max_tags
    }

    /// The largest DWG file read at all.
    pub fn max_dwg_bytes(&self) -> usize {
        self.limits.max_dwg_bytes
    }

    /// The largest DXF rendition of a DWG, and the largest DXF converted to DWG.
    pub fn max_dxf_bytes(&self) -> usize {
        self.limits.max_dxf_bytes
    }

    /// What the limits know of the machine's free memory.
    pub fn memory(&self) -> FreeMemory {
        self.memory
    }
}

/// What a DXF limit is for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Work {
    /// Reading a DWG, whose rendition can be far larger than the file accounts for.
    Open,
    /// Writing a DWG from a DXF this process made.
    Save,
}

/// The most memory a DXF limit for `work` may assume in a build whose addresses have
/// `pointer_bits` bits: what [`Limits::MAX_DXF_BYTES`] takes for opening, any amount for saving, or
/// [`Limits::DEFAULT_MEMORY`] in a 32-bit build.
const fn most_memory(work: Work, pointer_bits: u32) -> u64 {
    match work {
        _ if pointer_bits < 64 => Limits::DEFAULT_MEMORY,
        Work::Open => Limits::MAX_DXF_BYTES * Limits::MEMORY_PER_DXF_BYTE,
        Work::Save => u64::MAX,
    }
}

/// The memory a limit assumes for `free` bytes free: never less than [`Limits::DEFAULT_MEMORY`],
/// never more than `most` ([`most_memory`]).
fn assumed_memory(free: u64, most: u64) -> u64 {
    free.clamp(Limits::DEFAULT_MEMORY, most)
}

/// The limits for `free` bytes free, of which at most `most` count ([`assumed_memory`]).
fn limits_within(free: u64, most: u64) -> Limits {
    let max_dxf_bytes = usize::try_from(assumed_memory(free, most) / Limits::MEMORY_PER_DXF_BYTE).unwrap_or(Limits::DEFAULT.max_dxf_bytes);
    Limits { max_dxf_bytes, ..Limits::DEFAULT }
}

/// What is known of the free memory: the figure `set` with [`MEMORY_ENV`], else the one `read`
/// from the operating system, else that it isn't read.
fn known_memory(set: Option<u64>, read: Option<u64>) -> FreeMemory {
    set.map(FreeMemory::Set).or_else(|| read.map(FreeMemory::Read)).unwrap_or(FreeMemory::NotRead)
}

/// Free memory in bytes: [`MEMORY_ENV`] when set, else what the operating system reports, else
/// nothing. On macOS and Windows that is [`craft_memory::available`]. On Linux it is `MemAvailable`
/// in `/proc/meminfo`, the memory a program can take without swapping, and no more than this
/// process's cgroup v2 group leaves, which is placed in the mounted hierarchy; in a cgroup v2 group
/// that no mount holds, nothing. On other systems, the web among them, the limit stays at
/// [`Limits::DEFAULT`]'s 1 GB of DXF unless the variable is set.
pub fn free_memory() -> Option<u64> {
    set_memory().or_else(os_free_memory)
}

/// The memory [`MEMORY_ENV`] says to assume, if it is set to a positive number.
fn set_memory() -> Option<u64> {
    std::env::var(MEMORY_ENV).ok().and_then(|v| memory_gb(&v))
}

/// The memory [`LimitOptions::for_saving`] knows: the set figure as it is, else the free memory plus
/// what the process holds (only the free memory where that isn't known) as the save budget, else
/// that it isn't read.
fn saving_memory(set: Option<u64>, free: Option<u64>, held: Option<u64>) -> FreeMemory {
    set.map(FreeMemory::Set).or_else(|| free.map(|f| FreeMemory::Budget(f.saturating_add(held.unwrap_or(0))))).unwrap_or(FreeMemory::NotRead)
}

/// [`MEMORY_ENV`]'s value in bytes: a positive number of gigabytes, else nothing (also for one so
/// small that it is no whole byte).
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is finite, positive and below 1e9 GB, so the byte count fits a u64; the fraction of a byte is dropped"
)]
fn memory_gb(value: &str) -> Option<u64> {
    let gb: f64 = value.trim().parse().ok()?;
    (gb.is_finite() && gb > 0.0 && gb < 1e9).then(|| (gb * f64::from(1u32 << 30)) as u64).filter(|&bytes| bytes > 0)
}

#[cfg(target_os = "linux")]
fn os_free_memory() -> Option<u64> {
    proc_memory::free()
}

#[cfg(not(target_os = "linux"))]
fn os_free_memory() -> Option<u64> {
    craft_memory::available()
}

/// The free memory, and what this process holds that it doesn't count, for [`saving_memory`].
#[cfg(target_os = "linux")]
fn os_saving_memory() -> (Option<u64>, Option<u64>) {
    match proc_memory::host_and_room() {
        Some((available, room)) => tighter_sum(available, room, craft_memory::held(), craft_memory::held_beyond_available()),
        None => (None, None),
    }
}

#[cfg(not(target_os = "linux"))]
fn os_saving_memory() -> (Option<u64>, Option<u64>) {
    (craft_memory::available(), craft_memory::held_beyond_available())
}

/// The free memory and the held memory whose sum bounds the process: the host's `available` memory
/// with `beyond`, the part of the held memory it doesn't count, or, where that gives less, the
/// `room` that the process's cgroup leaves with all that is `held`, because a group's usage counts
/// the pages of mapped files too.
#[cfg(any(target_os = "linux", test))]
fn tighter_sum(available: u64, room: Option<u64>, held: Option<u64>, beyond: Option<u64>) -> (Option<u64>, Option<u64>) {
    let sum = |free: u64, held: Option<u64>| free.saturating_add(held.unwrap_or(0));
    match room {
        Some(room) if sum(room, held) < sum(available, beyond) => (Some(room), held),
        _ => (Some(available), beyond),
    }
}

/// Free memory from Linux's `/proc` and cgroup files.
#[cfg(target_os = "linux")]
mod proc_memory {
    use std::io;
    use std::path::{Path, PathBuf};

    /// `MemAvailable`, and no more than this process's cgroup leaves: inside a container
    /// `/proc/meminfo` shows the host's memory, and a process that takes more than its cgroup
    /// allows is killed, not refused. `None` when the process's cgroup membership can't be read,
    /// its cgroup v2 group isn't in a mounted hierarchy this can resolve, or a group's limit or a
    /// limited group's usage can't be read: the room under any of them can't be established, so
    /// the host's memory alone is not used for it.
    pub(super) fn free() -> Option<u64> {
        free_in(|p| std::fs::read_to_string(p))
    }

    /// [`free`] with the `/proc` and cgroup files read by `read`. Its error tells a file that isn't
    /// there ([`io::ErrorKind::NotFound`]) from one that is but can't be read: only the first is
    /// evidence that a group has no `memory.max` (see [`cgroup_room`]).
    pub(super) fn free_in(read: impl Fn(&Path) -> io::Result<String>) -> Option<u64> {
        host_and_room_in(read).map(|(available, room)| room.map_or(available, |room| room.min(available)))
    }

    /// The two figures [`free`] takes the smaller of: `MemAvailable`, and what this process's cgroup
    /// leaves when a limit holds for it.
    pub(super) fn host_and_room() -> Option<(u64, Option<u64>)> {
        host_and_room_in(|p| std::fs::read_to_string(p))
    }

    /// [`host_and_room`] with the files read by `read`, as [`free_in`] says.
    fn host_and_room_in(read: impl Fn(&Path) -> io::Result<String>) -> Option<(u64, Option<u64>)> {
        let available = kb_field(&read(Path::new("/proc/meminfo")).ok()?, "MemAvailable")?;
        // A membership that can't be read is not the absence of one.
        let proc_self_cgroup = read(Path::new("/proc/self/cgroup")).ok()?;
        // An unreadable mountinfo holds no mount, so a cgroup v2 membership stays unresolved.
        let mountinfo = read(Path::new("/proc/self/mountinfo")).unwrap_or_default();
        match locate(&proc_self_cgroup, &mountinfo) {
            Location::NoV2 => Some((available, None)),
            Location::Unresolved => None,
            Location::Mounted { dir, mount, whole } => match cgroup_room(&dir, &mount, whole, &read) {
                Room::Unlimited => Some((available, None)),
                Room::Left(room) => Some((available, Some(room))),
                Room::Unknown => None,
            },
        }
    }

    /// A field in kilobytes of a `/proc` text (`MemAvailable:   104857600 kB` in `/proc/meminfo`), in
    /// bytes.
    pub(super) fn kb_field(text: &str, field: &str) -> Option<u64> {
        let kb = text.lines().find_map(|l| l.strip_prefix(field)?.strip_prefix(':'))?.trim().trim_end_matches("kB").trim();
        kb.parse::<u64>().ok()?.checked_mul(1024)
    }

    /// Where this process's cgroup v2 group is, in the mounted hierarchy.
    #[derive(Debug, PartialEq, Eq)]
    pub(super) enum Location {
        /// No cgroup v2 membership (a machine with only cgroup v1: its `/proc/self/cgroup` has no
        /// `0::` line), so no group bounds the process here.
        NoV2,
        /// A cgroup v2 membership that no mounted cgroup2 hierarchy holds: its limits can't be
        /// found, so the free memory is unknown rather than taken from the host alone.
        Unresolved,
        /// The group's directory, the mount point the walk up to it stops at, and whether that
        /// mount shows the whole hierarchy (its mount root is `/`), so its mount point is the root
        /// group, or the root of the process's cgroup namespace, which can be another group on the
        /// host with a limit of its own.
        Mounted { dir: PathBuf, mount: PathBuf, whole: bool },
    }

    /// Where the process's cgroup v2 group is, from `/proc/self/cgroup` (`0::/user.slice/…`) and
    /// the mounts in `/proc/self/mountinfo`: of the cgroup2 mounts whose mount root holds the
    /// group's path (a subtree mount holds only the groups below its root), the one with the
    /// shortest root gives the directory, the mount point plus the path below that root. Every
    /// cgroup2 mount shows the same hierarchy, so that broadest mount sees each group a narrower
    /// one does and the groups above them, whose limits bound the process too; the order of the
    /// mounts doesn't matter. Only the groups from that mount point up are visible, so the walk
    /// stops there.
    pub(super) fn locate(proc_self_cgroup: &str, mountinfo: &str) -> Location {
        let Some(path) = membership(proc_self_cgroup) else { return Location::NoV2 };
        mounts(mountinfo)
            .into_iter()
            .filter_map(|m| {
                let below = Path::new(path).strip_prefix(&m.root).ok()?;
                let dir = below.iter().fold(m.point.clone(), |d, c| d.join(c));
                Some((m.root.components().count(), Location::Mounted { dir, mount: m.point, whole: m.root == Path::new("/") }))
            })
            .min_by_key(|(depth, _)| *depth)
            .map_or(Location::Unresolved, |(_, location)| location)
    }

    /// The path of the cgroup v2 membership in `/proc/self/cgroup`, `None` when there is none.
    fn membership(proc_self_cgroup: &str) -> Option<&str> {
        Some(proc_self_cgroup.lines().find_map(|l| l.strip_prefix("0::"))?.trim_end_matches('\r'))
    }

    /// A cgroup2 mount from `/proc/self/mountinfo`: the path of the hierarchy it shows (its root,
    /// `/` unless it is a subtree mount) and the directory it is mounted on.
    struct Mount {
        root: PathBuf,
        point: PathBuf,
    }

    /// The cgroup2 mounts of a `/proc/self/mountinfo` text, in order. A line is `id parent
    /// major:minor root point options [optional fields…] - fstype source superoptions`; the root
    /// and the mount point are escaped (see [`unescape`]), and the optional fields, which are
    /// absent or several, end at a lone `-`.
    fn mounts(mountinfo: &str) -> Vec<Mount> {
        mountinfo
            .lines()
            .filter_map(|line| {
                let fields: Vec<&str> = line.split(' ').collect();
                let dash = 6 + fields.get(6..)?.iter().position(|f| *f == "-")?;
                if *fields.get(dash + 1)? != "cgroup2" {
                    return None;
                }
                Some(Mount { root: PathBuf::from(unescape(fields.get(3)?)), point: PathBuf::from(unescape(fields.get(4)?)) })
            })
            .collect()
    }

    /// `field` with the octal escapes the kernel writes for a space, tab, newline or backslash in
    /// `/proc/self/mountinfo` (`\040`, `\011`, `\012`, `\134`) turned back into their bytes. A
    /// backslash not followed by three octal digits, or an escape above `\377`, is kept as it is.
    fn unescape(field: &str) -> String {
        let mut out = Vec::with_capacity(field.len());
        let mut rest = field.as_bytes();
        while let Some((&byte, tail)) = rest.split_first() {
            let octal = tail
                .get(..3)
                .and_then(|d| std::str::from_utf8(d).ok())
                .filter(|d| d.bytes().all(|c| (b'0'..=b'7').contains(&c)))
                .and_then(|d| u8::from_str_radix(d, 8).ok());
            match (byte, octal) {
                (b'\\', Some(value)) => {
                    out.push(value);
                    rest = &tail[3..];
                }
                _ => {
                    out.push(byte);
                    rest = tail;
                }
            }
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    /// What the cgroup limits of a process leave: the room, if some group has a limit, or that
    /// none does, or that the room can't be established.
    #[derive(Debug, PartialEq, Eq)]
    pub(super) enum Room {
        /// No group above the process has a limit: `memory.max` reads `max`, or it isn't there
        /// because the group has no memory controller (its `cgroup.controllers` doesn't list
        /// `memory`) or is the root of the whole hierarchy, which has no `memory.max`.
        Unlimited,
        /// The least room under the limited groups.
        Left(u64),
        /// A group's limit, or a limited group's usage, can't be read, so the room is unknown: a
        /// missing or unreadable file is not a group without a limit, nor an empty one.
        Unknown,
    }

    /// The memory left under the limits of the group `dir` and the groups above it, up to the mount
    /// point `mount` (groups above it are not in this hierarchy): the least of each limited group's
    /// `memory.max` less its `memory.current`, saturating at zero. `memory.current` includes the
    /// file cache, and none of it is credited back: the kernel may reclaim some, but no separate
    /// sample of that part is taken, so the room is never more than the limit less the usage.
    /// `whole` says the mount point is the top of the whole hierarchy (see [`Location::Mounted`]).
    /// `read` reads a file, telling one that isn't there from one that can't be read (see
    /// [`free_in`]).
    pub(super) fn cgroup_room(dir: &Path, mount: &Path, whole: bool, read: impl Fn(&Path) -> io::Result<String>) -> Room {
        let mut least: Option<u64> = None;
        for d in dir.ancestors().take_while(|d| d.starts_with(mount)) {
            let max = match read(&d.join("memory.max")) {
                Ok(text) if text.trim() == "max" => continue,
                Ok(text) => match text.trim().parse::<u64>() {
                    Ok(max) => max,
                    Err(_) => return Room::Unknown,
                },
                // Only a memory.max that isn't there is no limit: the root group has none, and nor
                // has a group without the memory controller. The top of a whole mount can be the
                // root of a cgroup namespace, another group on the host with a limit of its own, so
                // a memory.max there that can't be read is unknown like any other.
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    if whole && d == mount {
                        continue;
                    }
                    match read(&d.join("cgroup.controllers")) {
                        Ok(controllers) if !controllers.split_whitespace().any(|c| c == "memory") => continue,
                        _ => return Room::Unknown,
                    }
                }
                Err(_) => return Room::Unknown,
            };
            let Some(current) = read(&d.join("memory.current")).ok().and_then(|c| c.trim().parse::<u64>().ok()) else {
                return Room::Unknown;
            };
            let room = max.saturating_sub(current);
            least = Some(least.map_or(room, |l| l.min(room)));
        }
        least.map_or(Room::Unlimited, Room::Left)
    }
}

/// A byte count in megabytes for messages ("9.9 MB", "1024 MB").
#[cfg_attr(no_dwg_bridge, allow(dead_code))]
#[expect(
    clippy::cast_precision_loss,
    reason = "Megabyte formatting is rounded for display; exact integer precision beyond 2^53 bytes is not meaningful."
)]
fn mb(n: u64) -> String {
    let m = n as f64 / f64::from(1u32 << 20);
    if m >= 100.0 { format!("{m:.0} MB") } else { format!("{m:.1} MB") }
}

/// The error for a DWG of `size` bytes when `limit` are accepted.
#[cfg_attr(no_dwg_bridge, allow(dead_code))]
fn dwg_too_large(size: u64, limit: u64) -> String {
    format!("DWG: the file is {}, larger than the {} accepted by this bridge", mb(size), mb(limit))
}

/// The error for a DWG of `size` bytes whose DXF passes a `limit` that does not follow the memory.
#[cfg_attr(no_dwg_bridge, allow(dead_code))]
fn dxf_too_large(size: u64, limit: u64) -> String {
    format!(
        "DWG: converting this {} file produced more than {} of drawing data (the limit); \
         the file is probably damaged, or uses objects the DWG reader misreads",
        mb(size),
        mb(limit)
    )
}

mod stream;
pub use stream::{StreamError, StreamLimits, StreamProgress};

#[cfg(not(no_dwg_bridge))]
pub mod worker;
#[cfg(not(no_dwg_bridge))]
pub use worker::{
    WORKER_ARG, allow_in_process, crash_worker_for_test, decode, decode_options, decode_to, encode_as, encode_kept_noted, encode_kept_noted_options,
    encode_kept_noted_with, encode_noted, serve_if_asked, use_own_worker, use_worker,
};
#[cfg(not(no_dwg_bridge))]
mod proxy_transport;

#[cfg(not(no_dwg_bridge))]
mod native {
    use std::fmt::Write as _;
    use std::io::{Cursor, Write};
    use std::panic::AssertUnwindSafe;

    use super::{FreeMemory, LimitOptions, Limits, MEMORY_ENV, Work, assumed_memory, mb, most_memory};

    /// A byte count in gigabytes for messages ("10.0 GB", "0.5 GB").
    #[expect(clippy::cast_precision_loss, reason = "gigabytes are rounded to a tenth for display")]
    fn gb(n: u64) -> String {
        format!("{:.1} GB", n as f64 / f64::from(1u32 << 30))
    }

    /// Why an exceeded limit stopped a conversion when the limit follows the free memory, for the
    /// message, worded for what was known of the memory: read, set with [`MEMORY_ENV`], under the
    /// least any limit assumes, or not read at all. `None` for a fixed limit and at the cap, where
    /// the size, not the memory, is what's wrong.
    pub(super) fn memory_note(options: LimitOptions, work: Work) -> Option<String> {
        // A save within limits made for opening stops at their cap, however much more is free.
        let more_free = match options.memory() {
            FreeMemory::Read(free) | FreeMemory::Set(free) | FreeMemory::Budget(free) => free / Limits::MEMORY_PER_DXF_BYTE > Limits::MAX_DXF_BYTES,
            FreeMemory::Fixed | FreeMemory::NotRead => false,
        };
        if more_free && options.max_dxf_bytes() as u64 == Limits::MAX_DXF_BYTES {
            return None;
        }
        memory_note_in(options.memory(), work, usize::BITS)
    }

    /// [`memory_note`] of limits made for `work`, in a build whose addresses have `pointer_bits`
    /// bits.
    pub(super) fn memory_note_in(memory: FreeMemory, work: Work, pointer_bits: u32) -> Option<String> {
        let most = most_memory(work, pointer_bits);
        let (known, set, budget) = match memory {
            FreeMemory::Fixed => return None,
            FreeMemory::NotRead => (None, false, false),
            FreeMemory::Read(free) => (Some(free), false, false),
            FreeMemory::Set(free) => (Some(free), true, false),
            FreeMemory::Budget(bytes) => (Some(bytes), false, true),
        };
        let assumed = assumed_memory(known.unwrap_or(0), most);
        if assumed >= most {
            return None;
        }
        let (least, per_byte) = (gb(Limits::DEFAULT_MEMORY), Limits::MEMORY_PER_DXF_BYTE);
        let up_to = match work {
            Work::Open => format!(" (up to {})", gb(most)),
            Work::Save => String::new(),
        };
        Some(match known {
            None => format!(
                "free memory isn't read on this system, so this limit assumes {least}; \
                 set {MEMORY_ENV} to the gigabytes free to allow more{up_to}"
            ),
            Some(free) if free < Limits::DEFAULT_MEMORY && set => {
                format!(
                    "{MEMORY_ENV} sets {}, less than the {least} even the smallest limit assumes; set it above that to allow more{up_to}",
                    gb(free)
                )
            }
            Some(free) if free < Limits::DEFAULT_MEMORY && budget => {
                format!(
                    "a save may take only {} (the free memory plus what this process holds), less than the {least} even the smallest limit assumes; \
                     close other programs to free memory",
                    gb(free)
                )
            }
            Some(free) if free < Limits::DEFAULT_MEMORY => {
                format!(
                    "only {} of memory is free, less than the {least} even the smallest limit assumes; close other programs to free memory",
                    gb(free)
                )
            }
            Some(free) if set => format!(
                "that is as much as the {} set in {MEMORY_ENV} allows at {per_byte} bytes per byte of drawing data; \
                 set it higher to allow more{up_to}",
                gb(free)
            ),
            Some(free) if budget => format!(
                "that is as much as the {} a save may take (the free memory plus what this process holds) allows at {per_byte} bytes per byte \
                 of drawing data; close other programs to free memory, or set {MEMORY_ENV} to the gigabytes to assume{up_to}",
                gb(free)
            ),
            Some(free) => format!(
                "that is as much as the {} of free memory allows at {per_byte} bytes per byte of drawing data; \
                 close other programs to free memory, or set {MEMORY_ENV} to the gigabytes to assume{up_to}",
                gb(free)
            ),
        })
    }

    /// Read DWG bytes and return an ASCII DXF rendition, within [`Limits::DEFAULT`].
    ///
    /// # Errors
    ///
    /// Returns an error when the DWG cannot be read or post-processed, or its DXF rendition exceeds the default limits.
    pub fn dwg_to_dxf(bytes: &[u8]) -> Result<Vec<u8>, String> {
        dwg_to_dxf_with(bytes, Limits::DEFAULT)
    }

    /// [`dwg_to_dxf`] with explicit limits. Both are checked before the expensive step they
    /// guard: the input size before the DWG reader runs, the DXF size while it is written, so a
    /// runaway conversion stops at the limit instead of filling memory first.
    ///
    /// # Errors
    ///
    /// Returns an error when the input exceeds `limits`, decoding fails, or the DXF output exceeds `limits`.
    pub fn dwg_to_dxf_with(bytes: &[u8], limits: Limits) -> Result<Vec<u8>, String> {
        dwg_to_dxf_noted(bytes, limits).map(|(dxf, _)| dxf)
    }

    /// [`dwg_to_dxf_with`], also returning notes on what the read left out. The reader runs in
    /// failsafe mode: an object record it can't decode is skipped instead of failing the whole
    /// file, and the notes say how many were skipped and of which types, so a partial read never
    /// passes for a complete one.
    ///
    /// # Errors
    ///
    /// Returns an error when the input exceeds `limits`, decoding fails, or the DXF output exceeds `limits`.
    pub fn dwg_to_dxf_noted(bytes: &[u8], limits: Limits) -> Result<(Vec<u8>, Vec<String>), String> {
        dwg_to_dxf_noted_options(bytes, LimitOptions::fixed(limits))
    }

    /// [`dwg_to_dxf_noted`] within `options`. Where the DXF limit follows the free memory
    /// ([`LimitOptions::for_machine`]), an exceeded limit says what was known of the memory.
    ///
    /// # Errors
    ///
    /// Returns an error when the input exceeds the limits, decoding fails, or the DXF output exceeds them.
    pub fn dwg_to_dxf_noted_options(bytes: &[u8], options: LimitOptions) -> Result<(Vec<u8>, Vec<String>), String> {
        let limits = options.limits();
        if bytes.len() > limits.max_dwg_bytes {
            return Err(super::dwg_too_large(bytes.len() as u64, limits.max_dwg_bytes as u64));
        }
        let (doc, mut notes) = read_document(bytes, limits.max_dwg_bytes as u64, None)?;
        let mut out = CappedWriter { buf: Vec::new(), limit: limits.max_dxf_bytes, exceeded: false };
        let written = std::panic::catch_unwind(AssertUnwindSafe(|| {
            acadrust::DxfWriter::new(&doc).write_to_writer(&mut out)?;
            mtext_contents(&doc, &mut out)?;
            table_style_xdata_to_dxf(&doc, &mut out)?;
            add_header_vars(&mut out, &doc.header)
        }))
        .map_err(|_| "the DWG→DXF conversion failed on this file".to_string())?;
        if out.exceeded {
            // A drawing whose ASCII DXF passes the limit (a site plan held in huge
            // block definitions) is tried again as binary DXF, which holds the same data in far
            // fewer bytes and which the DXF reader reads as well. Drawings under the limit never
            // take this path, so they read exactly as before.
            out = CappedWriter { buf: Vec::new(), limit: limits.max_dxf_bytes, exceeded: false };
            let written = std::panic::catch_unwind(AssertUnwindSafe(|| {
                acadrust::DxfWriter::new_binary(&doc).write_to_writer(&mut out)?;
                table_style_xdata_to_binary_dxf(&doc, &mut out)?;
                add_header_vars_binary(&mut out, &doc.header)
            }))
            .map_err(|_| "the DWG→DXF conversion failed on this file".to_string())?;
            if !out.exceeded {
                written.map_err(|e| format!("DWG→DXF: {e}"))?;
                notes.push(format!(
                    "DWG: read through binary DXF ({}), its text form being larger than the {} limit",
                    mb(out.buf.len() as u64),
                    mb(limits.max_dxf_bytes as u64)
                ));
                return Ok((out.buf, notes));
            }
        }
        // Only when the binary form passes the limit too does the conversion stop.
        if out.exceeded {
            let (size, limit) = (bytes.len() as u64, limits.max_dxf_bytes as u64);
            return Err(match memory_note(options, Work::Open) {
                Some(note) => {
                    format!("DWG: converting this {} file takes more than {} of drawing data, as binary DXF too; {note}", mb(size), mb(limit))
                }
                None => super::dxf_too_large(size, limit),
            });
        }
        written.map_err(|e| format!("DWG→DXF: {e}"))?;
        Ok((add_purge_preventers(out.buf, &doc, limits.max_dxf_bytes), notes))
    }

    /// Told how far the reading of a DWG is, in thousandths, from any thread of the reader.
    pub(super) type ReadProgress = std::sync::Arc<dyn Fn(u16) + Send + Sync>;

    /// The most one section of a DWG may unpack to under the default DWG limit: acadrust's own default.
    const DEFAULT_SECTION_BYTES: u64 = 1 << 30;

    /// The most one section of a DWG may unpack to when the DWG may have `max_dwg_bytes`:
    /// [`DEFAULT_SECTION_BYTES`] up to the default DWG limit ([`Limits::DEFAULT`]), and in proportion
    /// to the limit above it, but no more than one allocation can hold.
    fn section_limit(max_dwg_bytes: u64) -> usize {
        let default_dwg = Limits::DEFAULT.max_dwg_bytes as u128;
        let scaled = u128::from(max_dwg_bytes).max(default_dwg) * u128::from(DEFAULT_SECTION_BYTES) / default_dwg;
        let most = isize::MAX.unsigned_abs();
        usize::try_from(scaled).map_or(most, |limit| limit.min(most))
    }

    /// Reads a DWG into acadrust's drawing, ready to be written as DXF, with notes on what the read
    /// left out. `max_dwg_bytes` is the DWG limit the caller has checked; the size of a section
    /// follows it ([`section_limit`]).
    fn read_document(bytes: &[u8], max_dwg_bytes: u64, progress: Option<ReadProgress>) -> Result<(acadrust::CadDocument, Vec<String>), String> {
        let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| {
            let options = acadrust::DwgReadOptions::failsafe().with_max_section_bytes(section_limit(max_dwg_bytes));
            let mut reader = acadrust::DwgReader::from_stream_with_options(Cursor::new(bytes), options);
            if let Some(progress) = progress {
                reader.set_progress_callback(progress);
            }
            reader.read_with_stats()
        }))
        .map_err(|_| "the DWG reader failed on this file".to_string())?
        .map_err(|e| format!("DWG: {e}"))?;
        // Failsafe skips records, not whole files: when the objects stream itself couldn't be
        // read (a damaged header or section map, or not a DWG at all), nothing was read.
        if !outcome.stats.record_stream_read {
            let why = outcome.stats.diagnostics.first().map(|d| d.message.trim_start_matches("Failsafe: ").to_string());
            return Err(format!("DWG: {}", why.unwrap_or_else(|| "the file's objects couldn't be read".to_string())));
        }
        let mut notes = read_notes(&outcome.stats);
        let mut doc = outcome.document;
        notes.extend(
            guarded(AssertUnwindSafe(|| application_objects(&mut doc))).map_err(|()| "the DWG application object conversion failed".to_string())?,
        );
        // After application_objects, so the proxy objects it makes are numbered as the DXF's.
        notes.extend(
            guarded(AssertUnwindSafe(|| super::proxy_transport::prepare(&mut doc))).map_err(|()| "the DWG proxy conversion failed".to_string())?,
        );
        let orphans = guarded(AssertUnwindSafe(|| post_process(&mut doc))).map_err(|()| "the DWG post-processing failed on this file".to_string())?;
        if orphans > 0 {
            let (s, were) = if orphans == 1 { ("", "was") } else { ("s", "were") };
            notes.push(format!("DWG: {orphans} DGN line style component{s} that no line style definition uses {were} left out"));
        }
        Ok((doc, notes))
    }

    mod streamed;
    pub(super) use streamed::{Stopped, dwg_to_dxf_streamed};

    /// The xdata application CADCraft keeps its own data under (DXF APPID `CADCRAFT`).
    const CADCRAFT_APP: &str = "CADCRAFT";

    /// CADCraft's xdata strings on table styles (custom cell styles, #3132). acadrust 0.6.6's DXF
    /// reader keeps a TABLESTYLE's xdata only in its raw groups, which its DWG writer ignores, so
    /// before a DWG is written the strings after `1001 CADCRAFT` are made the style's object xdata.
    ///
    /// A DWG's EED string is at most 255 bytes in its code page before R2007, and acadrust writes
    /// an application's block only when it is at most 32 767 bytes, silently leaving it out
    /// otherwise. A DWG before AutoCAD 2004 has no table styles (its writer leaves them out), so
    /// nothing is checked or stored for one. So each string is re-split by its encoded length (the strings are joined when
    /// read, so the split points don't matter), and a block that would not be written is an error.
    ///
    /// The DWG keeps the strings as a DXF of R2007 or later writes them, which acadrust reads
    /// without decoding `\U+` and `\M+` escapes. `decoded` indicates that acadrust read a DXF
    /// before R2007 or that [`decode_escapes`] ran before the read. In either case, the DWG stores
    /// a backslash that would start an escape as `\U+005C`.
    fn table_style_xdata_from_dxf(doc: &mut acadrust::CadDocument, decoded: bool) -> Result<(), String> {
        use acadrust::io::dxf::code_page::{dwg_code_page_index, encode_legacy_string, encoding_from_dwg_code_page};
        use acadrust::objects::ObjectType;
        use acadrust::xdata::{ExtendedDataRecord, XDataValue};
        if doc.version < MIN_DWG_VERSION {
            return Ok(());
        }
        let wide = doc.version >= acadrust::DxfVersion::AC1021;
        let encoding = encoding_from_dwg_code_page(dwg_code_page_index(&doc.header.code_page));
        let mut records = Vec::new();
        for o in doc.objects.values() {
            let ObjectType::TableStyle(s) = o else { continue };
            let Some(codes) = &s.raw_dxf_codes else { continue };
            let mut ours = false;
            let mut record = ExtendedDataRecord::new(CADCRAFT_APP);
            let mut size = 0usize;
            'codes: for (code, value) in codes {
                match code {
                    1001 => ours = value.trim() == CADCRAFT_APP,
                    1000 if ours => {
                        // A value of more than 4 bytes for each byte the block can hold has more
                        // characters than that, at least one byte each: it is over the limit
                        // before its escapes are protected.
                        if decoded && value.len() > 4 * usize::from(i16::MAX.unsigned_abs()) {
                            size = usize::from(i16::MAX.unsigned_abs()) + 1;
                            break 'codes;
                        }
                        let value = if decoded { protect_escapes(value) } else { std::borrow::Cow::Borrowed(value.as_str()) };
                        let mut rest: &str = &value;
                        while !rest.is_empty() {
                            let mut end = 0;
                            let mut bytes = 0;
                            // An escape stays in one string: the DWG reader decodes each on its own.
                            while let Some(tail) = rest.get(end..).filter(|t| !t.is_empty()) {
                                let unit = escape_unit(tail);
                                let n = if wide { 0 } else { encode_legacy_string(tail.get(..unit).unwrap_or_default(), encoding).len() };
                                if !wide && bytes + n > usize::from(u8::MAX) {
                                    break;
                                }
                                bytes += n;
                                end += unit;
                            }
                            // A character that alone is over the limit cannot happen (an escape is 7 bytes).
                            let (chunk, tail) = rest.split_at(end.max(rest.chars().next().map_or(0, char::len_utf8)));
                            size += if wide { 3 + 2 * chunk.encode_utf16().count() } else { 4 + bytes };
                            // Past the limit the block is an error: stop building it.
                            if size > usize::from(i16::MAX.unsigned_abs()) {
                                break 'codes;
                            }
                            record.add_value(XDataValue::String(chunk.to_string()));
                            rest = tail;
                        }
                    }
                    _ => {}
                }
            }
            if size > usize::from(i16::MAX.unsigned_abs()) {
                return Err(format!(
                    "DWG: the custom cell styles of table style \"{}\" take more than the {} bytes a DWG can keep for one object; \
                     remove some cell styles or shorten their names",
                    s.name,
                    i16::MAX
                ));
            }
            if !record.is_empty() {
                records.push((s.handle, record));
            }
        }
        for (handle, record) in records {
            doc.set_object_xdata_record(handle, record);
        }
        Ok(())
    }

    /// The other half of [`table_style_xdata_from_dxf`]: acadrust 0.6.6 reads a TABLESTYLE's
    /// xdata from DWG into the object xdata, but its DXF writer writes a table style's xdata only
    /// from raw groups, which a style read from DWG has none of. The CADCraft strings are added
    /// after the style's groups in the DXF it wrote; every other group stays byte-for-byte.
    fn table_style_xdata_to_dxf(doc: &acadrust::CadDocument, out: &mut CappedWriter) -> acadrust::Result<()> {
        let Some(mut strings) = TableStyleStrings::of(doc) else { return Ok(()) };
        let dxf = std::mem::take(&mut out.buf);
        let mut lines = dxf.split_inclusive(|b| *b == b'\n');
        while let Some(code) = lines.next() {
            let value = lines.next().ok_or_else(incomplete_pair)?;
            strings.before(code, value, out)?;
            out.write_all(code)?;
            out.write_all(value)?;
        }
        Ok(())
    }

    /// The error for DXF text that ends after a group code.
    fn incomplete_pair() -> std::io::Error {
        std::io::Error::other("incomplete DWG bridge DXF pair")
    }

    /// The handle a group's value line holds.
    fn handle_in(value: &[u8]) -> Option<u64> {
        std::str::from_utf8(value.trim_ascii()).ok().and_then(|s| u64::from_str_radix(s, 16).ok())
    }

    /// The code page acadrust writes the drawing's DXF text in, before R2007.
    fn legacy_encoding(doc: &acadrust::CadDocument) -> Option<acadrust::io::dxf::code_page::LegacyEncoding> {
        (doc.version < acadrust::DxfVersion::AC1021).then(|| acadrust::io::dxf::code_page::encoding_from_code_page(&doc.header.code_page)).flatten()
    }

    /// Adds the CADCraft strings ([`table_style_xdata_to_dxf`]) to DXF text that is given to it one
    /// group at a time.
    struct TableStyleStrings<'d> {
        strings: std::collections::HashMap<u64, Vec<&'d str>>,
        encoding: Option<acadrust::io::dxf::code_page::LegacyEncoding>,
        decoded: bool,
        /// In a table style whose handle has not come yet.
        style: bool,
        /// The style whose strings go before the next record.
        pending: Option<u64>,
    }

    impl<'d> TableStyleStrings<'d> {
        /// `None` when no table style has strings.
        fn of(doc: &'d acadrust::CadDocument) -> Option<Self> {
            let strings = table_style_strings(doc);
            let decoded = doc.version < acadrust::DxfVersion::AC1021;
            (!strings.is_empty()).then(|| Self { strings, encoding: legacy_encoding(doc), decoded, style: false, pending: None })
        }

        /// Writes what goes before this group.
        fn before(&mut self, code: &[u8], value: &[u8], out: &mut impl Write) -> acadrust::Result<()> {
            match code.trim_ascii() {
                b"0" => {
                    if let Some(values) = self.pending.take().and_then(|h| self.strings.get(&h)) {
                        let mut writer = acadrust::io::dxf::DxfTextWriter::new(out);
                        if let Some(encoding) = self.encoding {
                            writer.set_encoding(encoding);
                        }
                        write_cadcraft_strings(&mut writer, values, self.encoding, self.decoded)?;
                    }
                    self.style = value.trim_ascii() == b"TABLESTYLE";
                }
                b"5" if self.style => {
                    self.pending = handle_in(value);
                    self.style = false;
                }
                _ => {}
            }
            Ok(())
        }
    }

    /// [`table_style_xdata_to_dxf`] for acadrust's binary DXF, which the bridge writes when the
    /// ASCII DXF is over the limit: the same strings after each table style's groups, as two-byte
    /// group codes and null-terminated UTF-8 strings (acadrust writes binary DXF as R2007 or
    /// later). Every other group stays byte-for-byte, and data without the binary sentinel is left
    /// unchanged. The groups are inserted into the buffer in place, so a drawing near the limit is
    /// not held twice.
    fn table_style_xdata_to_binary_dxf(doc: &acadrust::CadDocument, out: &mut CappedWriter) -> acadrust::Result<()> {
        use acadrust::io::dxf::{DxfBinaryWriter, GroupCodeValueType};
        const SENTINEL: &[u8] = b"AutoCAD Binary DXF\r\n\x1a\0";
        let strings = table_style_strings(doc);
        if strings.is_empty() || !out.buf.starts_with(SENTINEL) {
            return Ok(());
        }
        let incomplete = || std::io::Error::other("incomplete DWG bridge binary DXF group");
        let decoded = doc.version < acadrust::DxfVersion::AC1021;
        let body = out.buf.get(SENTINEL.len()..).unwrap_or_default();
        // Every style's groups, one after another, capped at what the limit leaves (and the room
        // for one writer's sentinel, removed after each style).
        let room = out.limit.saturating_sub(out.buf.len());
        let mut groups = CappedWriter { buf: Vec::new(), limit: room.saturating_add(SENTINEL.len()), exceeded: out.exceeded };
        // Where each style's groups go (an offset in `out.buf`), and how many bytes they take.
        let mut inserts: Vec<(usize, usize)> = Vec::new();
        let (mut at, mut style, mut pending): (usize, bool, Option<&Vec<&str>>) = (0, false, None);
        while at < body.len() {
            let start = at;
            let code = body.get(at..at + 2).and_then(|b| <[u8; 2]>::try_from(b).ok()).ok_or_else(incomplete)?;
            let code = i32::from(i16::from_le_bytes(code));
            at += 2;
            let len = match GroupCodeValueType::from_raw_code(code) {
                GroupCodeValueType::Double | GroupCodeValueType::Point3D | GroupCodeValueType::Int64 => 8,
                GroupCodeValueType::Int32 => 4,
                GroupCodeValueType::Int16 | GroupCodeValueType::Byte => 2,
                GroupCodeValueType::Bool => 1,
                GroupCodeValueType::BinaryData => 1 + usize::from(*body.get(at).ok_or_else(incomplete)?),
                // Strings, handles and unknown codes are null-terminated, as acadrust reads them.
                _ => 1 + body.get(at..).and_then(|b| b.iter().position(|&c| c == 0)).ok_or_else(incomplete)?,
            };
            let value = body.get(at..at + len).ok_or_else(incomplete)?;
            at += len;
            let text = value.strip_suffix(b"\0").unwrap_or(value);
            match code {
                0 => {
                    if let Some(values) = pending.take() {
                        let before = groups.buf.len();
                        let written = DxfBinaryWriter::new(&mut groups).and_then(|mut w| write_cadcraft_strings(&mut w, values, None, decoded));
                        if groups.exceeded {
                            out.exceeded = true;
                        }
                        written?;
                        groups.buf.drain(before..before + SENTINEL.len());
                        inserts.push((SENTINEL.len() + start, groups.buf.len() - before));
                    }
                    style = text == b"TABLESTYLE";
                }
                5 if style => {
                    pending = std::str::from_utf8(text).ok().and_then(|s| u64::from_str_radix(s.trim(), 16).ok()).and_then(|h| strings.get(&h));
                    style = false;
                }
                _ => {}
            }
        }
        let added = groups.buf.len();
        if out.exceeded || added > room {
            out.exceeded = true;
            return Err(std::io::Error::other("DXF size limit reached").into());
        }
        // Grow the buffer once and fill it from the end, so every byte after the first style
        // moves once however many styles there are.
        let old = out.buf.len();
        out.buf.resize(old + added, 0);
        let (mut end, mut shift, mut from) = (old, added, added);
        for (at, len) in inserts.into_iter().rev() {
            out.buf.copy_within(at..end, at + shift);
            shift -= len;
            from -= len;
            let (Some(dst), Some(src)) = (out.buf.get_mut(at + shift..at + shift + len), groups.buf.get(from..from + len)) else {
                return Err(incomplete().into());
            };
            dst.copy_from_slice(src);
            end = at;
        }
        Ok(())
    }

    /// The CADCraft xdata strings of each table style, by the style's handle.
    fn table_style_strings(doc: &acadrust::CadDocument) -> std::collections::HashMap<u64, Vec<&str>> {
        use acadrust::objects::ObjectType;
        use acadrust::xdata::XDataValue;
        doc.objects
            .iter()
            .filter(|(_, o)| matches!(o, ObjectType::TableStyle(_)))
            .filter_map(|(h, _)| {
                let record = doc.object_xdata.get(h)?.get_record(CADCRAFT_APP)?;
                let values: Vec<&str> = record
                    .values
                    .iter()
                    .filter_map(|v| match v {
                        XDataValue::String(s) => Some(s.as_str()),
                        _ => None,
                    })
                    .collect();
                (!values.is_empty()).then_some((h.value(), values))
            })
            .collect()
    }

    /// Write `1001 CADCRAFT` and `values` as groups 1000. A group 1000 holds at most 255 bytes as
    /// written (the ASCII escapes and the code page included): a longer string is split, and the
    /// pieces join again when read, each on its own, so an escape stays in one group.
    ///
    /// The strings are the group values of the DXF the DWG was made from, which acadrust reads
    /// without decoding `\U+` and `\M+` escapes: a `\U+005C` that `craft_dxf` wrote for a literal
    /// backslash is still in them. A DWG before R2007 decodes the escapes in its EED strings when
    /// read, so for one (`decoded`) a backslash that would start an escape is written as
    /// `\U+005C` again, as `craft_dxf` writes it.
    fn write_cadcraft_strings(
        writer: &mut impl acadrust::io::dxf::DxfStreamWriter,
        values: &[&str],
        encoding: Option<acadrust::io::dxf::code_page::LegacyEncoding>,
        decoded: bool,
    ) -> acadrust::Result<()> {
        let binary = writer.is_binary();
        writer.write_string(1001, CADCRAFT_APP)?;
        for &v in values {
            let v = if decoded { protect_escapes(v) } else { std::borrow::Cow::Borrowed(v) };
            let v = if binary && v.contains('\0') { std::borrow::Cow::Owned(v.replace('\0', "\\U+0000")) } else { v };
            let mut rest: &str = &v;
            while !rest.is_empty() {
                let (mut end, mut bytes) = (0, 0);
                while let Some(tail) = rest.get(end..).filter(|t| !t.is_empty()) {
                    let unit = escape_unit(tail);
                    let mut n = 0;
                    for ch in tail.get(..unit).unwrap_or_default().chars() {
                        let mut buf = [0u8; 4];
                        // Binary DXF strings are written as they are; ASCII DXF escapes these.
                        let escaped: &str = match ch {
                            '^' if !binary => "^ ",
                            '\r' if !binary => "^M",
                            '\n' if !binary => "^J",
                            '\t' if !binary => "^I",
                            _ => ch.encode_utf8(&mut buf),
                        };
                        n += encoding.map_or(escaped.len(), |e| acadrust::io::dxf::code_page::encode_legacy_string(escaped, e).len());
                    }
                    if bytes + n > 255 && end > 0 {
                        break;
                    }
                    bytes += n;
                    end += unit;
                }
                let (chunk, tail) = rest.split_at(end);
                writer.write_xrecord_string(1000, chunk)?;
                rest = tail;
            }
        }
        Ok(())
    }

    /// Replaces the backslash at the start of each well-formed `\U+` or `\M+` escape with
    /// `\U+005C`. The function borrows `text` when there are no well-formed escapes.
    fn protect_escapes(text: &str) -> std::borrow::Cow<'_, str> {
        let mut escapes = text.match_indices('\\').filter(|&(at, _)| text.get(at..).is_some_and(|tail| escape_unit(tail) > 1)).peekable();
        if escapes.peek().is_none() {
            return std::borrow::Cow::Borrowed(text);
        }
        let mut out = String::with_capacity(text.len() + 12);
        let mut start = 0;
        for (at, _) in escapes {
            out.push_str(text.get(start..at).unwrap_or_default());
            out.push_str("\\U+005C");
            start = at + 1;
        }
        out.push_str(text.get(start..).unwrap_or_default());
        std::borrow::Cow::Owned(out)
    }

    /// The length in bytes of the start of `text` that has to stay in one string when a string is
    /// split: a `\U+XXXX` escape (a surrogate pair of them when the two make one character), a
    /// `\M+nXXXX` escape (`n` from 1 to 5), or else one character. A reader decodes each string
    /// on its own, so a split escape would read back as other text.
    fn escape_unit(text: &str) -> usize {
        let hex = |s: Option<&str>| {
            s.and_then(|s| s.get(..4)).filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit())).and_then(|h| u16::from_str_radix(h, 16).ok())
        };
        let unit16 = |s: Option<&str>| hex(s.and_then(|s| s.strip_prefix("\\U+")));
        if let Some(high) = unit16(Some(text)) {
            let low = unit16(text.get(7..));
            return if (0xD800..0xDC00).contains(&high) && low.is_some_and(|l| (0xDC00..0xE000).contains(&l)) { 14 } else { 7 };
        }
        if let Some(m) = text.strip_prefix("\\M+")
            && matches!(m.as_bytes().first(), Some(b'1'..=b'5'))
            && hex(m.get(1..)).is_some()
        {
            return 8;
        }
        text.chars().next().map_or(0, char::len_utf8)
    }

    #[cfg(test)]
    #[test]
    fn table_style_xdata_goes_after_the_styles_groups_only() -> acadrust::Result<()> {
        use acadrust::objects::{ObjectType, TableStyle};
        use acadrust::xdata::{ExtendedDataRecord, XDataValue};
        let mut doc = acadrust::CadDocument::new();
        let mut style = TableStyle::new("Costs");
        style.handle = acadrust::Handle::new(0x2A);
        doc.objects.insert(style.handle, ObjectType::TableStyle(style));
        let mut record = ExtendedDataRecord::new(CADCRAFT_APP);
        record.add_value(XDataValue::String("CELLSTYLES".into()));
        record.add_value(XDataValue::String("{\"v\":1}".into()));
        doc.set_object_xdata_record(acadrust::Handle::new(0x2A), record);
        // Another style (5 2B) and the style's own groups are left as they are.
        let style = b"  0\r\nTABLESTYLE\r\n  5\r\n2A\r\n100\r\nAcDbTableStyle\r\n";
        let rest = b"  0\r\nTABLESTYLE\r\n  5\r\n2B\r\n  0\r\nENDSEC\r\n";
        let mut out = CappedWriter { buf: [style.as_slice(), rest].concat(), limit: 4096, exceeded: false };
        table_style_xdata_to_dxf(&doc, &mut out)?;
        let xdata = b"1001\r\nCADCRAFT\r\n1000\r\nCELLSTYLES\r\n1000\r\n{\"v\":1}\r\n";
        assert_eq!(out.buf, [style.as_slice(), xdata, rest].concat());
        let mut limited = CappedWriter { buf: [style.as_slice(), rest].concat(), limit: 1, exceeded: false };
        assert!(table_style_xdata_to_dxf(&doc, &mut limited).is_err());
        assert!(limited.exceeded);
        Ok(())
    }

    /// The binary DXF counterpart: the strings go after the groups of the 2A and 2C styles,
    /// every value type before them is stepped over whole, and the 2B style and every group stay
    /// byte-for-byte. One byte less than the result needs is the size error.
    #[cfg(test)]
    #[test]
    fn table_style_xdata_goes_after_the_styles_groups_in_binary_dxf() -> acadrust::Result<()> {
        use acadrust::io::dxf::{DxfBinaryWriter, DxfStreamWriter};
        use acadrust::objects::{ObjectType, TableStyle};
        use acadrust::xdata::{ExtendedDataRecord, XDataValue};
        let mut doc = acadrust::CadDocument::new();
        for (handle, values) in [(0x2A, vec!["CELLSTYLES", "^{\"v\":1}"]), (0x2B, vec![]), (0x2C, vec!["C"])] {
            let mut style = TableStyle::new("Costs");
            style.handle = acadrust::Handle::new(handle);
            doc.objects.insert(style.handle, ObjectType::TableStyle(style));
            if values.is_empty() {
                continue;
            }
            let mut record = ExtendedDataRecord::new(CADCRAFT_APP);
            for v in values {
                record.add_value(XDataValue::String(v.into()));
            }
            doc.set_object_xdata_record(acadrust::Handle::new(handle), record);
        }
        let sentinel = b"AutoCAD Binary DXF\r\n\x1a\0".len();
        // Each record's groups, without the sentinel the writer starts with.
        let record = |handle: u64, more: bool| -> acadrust::Result<Vec<u8>> {
            let mut w = DxfBinaryWriter::new(Vec::new())?;
            w.write_string(0, "TABLESTYLE")?;
            w.write_handle(5, acadrust::Handle::new(handle))?;
            if more {
                // A double, integers of each width, a bool and binary data whose bytes include a 0.
                w.write_string(100, "AcDbTableStyle")?;
                w.write_double(40, 0.06)?;
                w.write_i16(70, 0)?;
                w.write_i32(90, 0)?;
                w.write_i64(160, 0)?;
                w.write_bool(290, false)?;
                w.write_binary(310, &[0, 0, 5])?;
            }
            Ok(w.into_inner().split_off(sentinel))
        };
        let head = b"AutoCAD Binary DXF\r\n\x1a\0".to_vec();
        let (a, b, c) = (record(0x2A, true)?, record(0x2B, false)?, record(0x2C, true)?);
        let end = b"\0\0ENDSEC\0".to_vec();
        let input = [head.as_slice(), &a, &b, &c, &end].concat();
        let mut out = CappedWriter { buf: input.clone(), limit: 4096, exceeded: false };
        table_style_xdata_to_binary_dxf(&doc, &mut out)?;
        let xa = b"\xe9\x03CADCRAFT\0\xe8\x03CELLSTYLES\0\xe8\x03^{\"v\":1}\0".as_slice();
        let xc = b"\xe9\x03CADCRAFT\0\xe8\x03C\0".as_slice();
        assert_eq!(out.buf, [head.as_slice(), &a, xa, &b, &c, xc, &end].concat());
        let mut limited = CappedWriter { buf: input, limit: out.buf.len() - 1, exceeded: false };
        assert!(table_style_xdata_to_binary_dxf(&doc, &mut limited).is_err());
        assert!(limited.exceeded);
        // ASCII DXF is left as it is.
        let ascii = b"  0\r\nTABLESTYLE\r\n  5\r\n2A\r\n  0\r\nENDSEC\r\n";
        let mut text = CappedWriter { buf: ascii.to_vec(), limit: 4096, exceeded: false };
        table_style_xdata_to_binary_dxf(&doc, &mut text)?;
        assert_eq!(text.buf, ascii);
        Ok(())
    }

    /// A NUL ends a binary DXF string, so one in a value is written as `\U+0000`, kept in one group.
    #[cfg(test)]
    #[test]
    fn table_style_xdata_escapes_nul_in_binary_dxf() -> acadrust::Result<()> {
        use acadrust::io::dxf::{DxfBinaryWriter, DxfStreamWriter};
        use acadrust::xdata::{ExtendedDataRecord, XDataValue};
        let mut doc = doc_with_cadcraft_strings(acadrust::DxfVersion::AC1032, &[]);
        let handle = acadrust::Handle::new(0x2A);
        let prefix = "x".repeat(252);
        let mut record = ExtendedDataRecord::new(CADCRAFT_APP);
        record.add_value(XDataValue::String(format!("{prefix}\0end")));
        doc.set_object_xdata_record(handle, record);

        let mut writer = DxfBinaryWriter::new(Vec::new())?;
        writer.write_string(0, "TABLESTYLE")?;
        writer.write_handle(5, handle)?;
        let head = writer.into_inner();
        let end = b"\0\0ENDSEC\0";
        let mut out = CappedWriter { buf: [head.as_slice(), end].concat(), limit: 4096, exceeded: false };
        table_style_xdata_to_binary_dxf(&doc, &mut out)?;
        assert_eq!(out.buf, [head.as_slice(), b"\xe9\x03CADCRAFT\0\xe8\x03", prefix.as_bytes(), b"\0\xe8\x03\\U+0000end\0", end].concat());
        Ok(())
    }

    #[cfg(test)]
    #[test]
    fn protect_escapes_only_protects_well_formed_escapes() {
        let text = r"é \U+0041 \M+58BF0 \U+D83D\U+DE00 \M+x \U+12 \U+";
        let expected = r"é \U+005CU+0041 \U+005CM+58BF0 \U+005CU+D83D\U+005CU+DE00 \M+x \U+12 \U+";
        assert_eq!(protect_escapes(text), expected);

        let malformed = r"\M+x \U+12 \U+";
        assert!(matches!(protect_escapes(malformed), std::borrow::Cow::Borrowed(text) if text == malformed));
    }

    /// Only a well-formed escape is kept whole: a malformed prefix is one character, so the escape
    /// after it starts a unit of its own.
    #[cfg(test)]
    #[test]
    fn escape_units() {
        for (text, unit) in [
            ("\\U+0041x", 7),
            ("\\U+D83D\\U+DE00x", 14),
            ("\\U+D83D\\U+0041", 7),
            ("\\U+DE00\\U+D83D", 7),
            ("\\M+58BF0x", 8),
            ("\\M+98BF0", 1),
            ("\\U+\\U+0041", 1),
            ("\\U++041", 1),
            ("\\M+5\\U+0041", 1),
            ("é", 2),
            ("", 0),
        ] {
            assert_eq!(escape_unit(text), unit, "{text}");
        }
    }

    #[cfg(test)]
    fn doc_with_cadcraft_strings(version: acadrust::DxfVersion, strings: &[String]) -> acadrust::CadDocument {
        use acadrust::objects::{ObjectType, TableStyle};
        let mut doc = acadrust::CadDocument::new();
        doc.version = version;
        let mut style = TableStyle::new("Costs");
        style.handle = acadrust::Handle::new(0x2A);
        let mut codes = vec![(1001, CADCRAFT_APP.to_string())];
        codes.extend(strings.iter().map(|s| (1000, s.clone())));
        style.raw_dxf_codes = Some(codes);
        doc.objects.insert(style.handle, ObjectType::TableStyle(style));
        doc
    }

    #[cfg(test)]
    #[test]
    fn table_style_xdata_strings_fit_the_legacy_string_limit() -> Result<(), String> {
        use acadrust::io::dxf::code_page::{dwg_code_page_index, encode_legacy_string, encoding_from_dwg_code_page};
        use acadrust::xdata::XDataValue;
        // 80 characters the code page lacks: each is a 7-byte `\U+XXXX` escape, 560 bytes in all.
        let long = "中".repeat(80);
        let mut doc = doc_with_cadcraft_strings(acadrust::DxfVersion::AC1018, std::slice::from_ref(&long));
        table_style_xdata_from_dxf(&mut doc, false)?;
        let record = doc.object_xdata.get(&acadrust::Handle::new(0x2A)).and_then(|x| x.get_record(CADCRAFT_APP)).ok_or("no record")?;
        let encoding = encoding_from_dwg_code_page(dwg_code_page_index(&doc.header.code_page));
        let mut joined = String::new();
        for v in &record.values {
            let XDataValue::String(s) = v else { return Err("not a string".into()) };
            assert!(encode_legacy_string(s, encoding).len() <= 255, "chunk of {} bytes", encode_legacy_string(s, encoding).len());
            joined.push_str(s);
        }
        assert!(record.values.len() > 1);
        assert_eq!(joined, long);
        Ok(())
    }

    #[cfg(test)]
    #[test]
    fn table_style_xdata_too_big_for_a_dwg_is_an_error() {
        let strings = vec!["x".repeat(255); 140];
        for version in [acadrust::DxfVersion::AC1018, acadrust::DxfVersion::AC1032] {
            let mut doc = doc_with_cadcraft_strings(version, &strings);
            let err = table_style_xdata_from_dxf(&mut doc, false).err().unwrap_or_default();
            assert!(err.contains("Costs"), "{version:?}: {err:?}");
            assert!(doc.object_xdata.is_empty(), "{version:?}: nothing is stored for a style that cannot be written");
        }
    }

    #[cfg(test)]
    #[test]
    fn table_style_xdata_too_big_to_protect_escapes_is_an_error() {
        let value = "\\U+0041".repeat(20_000);
        for version in [acadrust::DxfVersion::AC1018, acadrust::DxfVersion::AC1032] {
            let mut doc = doc_with_cadcraft_strings(version, std::slice::from_ref(&value));
            let err = table_style_xdata_from_dxf(&mut doc, true).err().unwrap_or_default();
            assert!(err.contains("table style \"Costs\" take more than the 32767 bytes"), "{version:?}: {err:?}");
            assert!(doc.object_xdata.is_empty(), "{version:?}: {err:?}");
        }
    }

    /// A block of exactly 32 767 bytes is kept; one more byte is an error; before AutoCAD 2004 (no
    /// table styles in the DWG) nothing is checked (review on #4972).
    #[cfg(test)]
    #[test]
    fn table_style_xdata_size_limit_is_inclusive_and_only_for_versions_with_table_styles() {
        // 126 strings of 255 bytes at 4 bytes of overhead each, and one of 129 or 130 bytes.
        let strings = |last: usize| {
            let mut v = vec!["x".repeat(255); 126];
            v.push("x".repeat(last));
            v
        };
        let mut doc = doc_with_cadcraft_strings(acadrust::DxfVersion::AC1018, &strings(129));
        assert!(table_style_xdata_from_dxf(&mut doc, false).is_ok(), "32 767 bytes fit");
        assert!(!doc.object_xdata.is_empty());
        let mut doc = doc_with_cadcraft_strings(acadrust::DxfVersion::AC1018, &strings(130));
        assert!(table_style_xdata_from_dxf(&mut doc, false).is_err(), "32 768 bytes don't");
        let mut doc = doc_with_cadcraft_strings(acadrust::DxfVersion::AC1015, &strings(130));
        assert!(table_style_xdata_from_dxf(&mut doc, false).is_ok(), "R2000 writes no table styles");
        assert!(doc.object_xdata.is_empty());
    }

    /// A string over 255 bytes (R2007 and later keep them whole) is written to the DXF as groups
    /// of at most 255 bytes that join to the string, after one `1001 CADCRAFT` (review on #4972).
    #[cfg(test)]
    #[test]
    fn long_table_style_strings_are_split_into_groups_of_255_bytes() -> acadrust::Result<()> {
        use acadrust::objects::{ObjectType, TableStyle};
        use acadrust::xdata::{ExtendedDataRecord, XDataValue};
        let long = format!("{}^{}", "a".repeat(300), "é".repeat(200));
        let mut doc = acadrust::CadDocument::new();
        doc.version = acadrust::DxfVersion::AC1032;
        let mut style = TableStyle::new("Costs");
        style.handle = acadrust::Handle::new(0x2A);
        doc.objects.insert(style.handle, ObjectType::TableStyle(style));
        let mut record = ExtendedDataRecord::new(CADCRAFT_APP);
        record.add_value(XDataValue::String(long.clone()));
        doc.set_object_xdata_record(acadrust::Handle::new(0x2A), record);
        let mut out = CappedWriter { buf: b"  0\r\nTABLESTYLE\r\n  5\r\n2A\r\n  0\r\nENDSEC\r\n".to_vec(), limit: 1 << 20, exceeded: false };
        table_style_xdata_to_dxf(&doc, &mut out)?;
        let text = String::from_utf8(out.buf).map_err(|e| std::io::Error::other(e.to_string()))?;
        assert_eq!(text.matches("1001\r\nCADCRAFT\r\n").count(), 1);
        let groups: Vec<&str> = text.split("1000\r\n").skip(1).map(|g| g.split("\r\n").next().unwrap_or_default()).collect();
        assert!(groups.len() > 1);
        assert!(groups.iter().all(|g| g.len() <= 255), "{:?}", groups.iter().map(|g| g.len()).collect::<Vec<_>>());
        assert_eq!(groups.concat().replace("^ ", "^"), long);
        Ok(())
    }

    /// acadrust 0.6.6's ASCII writer treats a caret followed by a literal space as already
    /// escaped, and turns line feeds into paragraph codes. Serialize affected MTEXT contents
    /// from the native values instead, using its lossless string writer. All other groups,
    /// including embedded-object data, remain byte-for-byte as the DXF writer emitted them.
    fn mtext_contents(doc: &acadrust::CadDocument, out: &mut CappedWriter) -> acadrust::Result<()> {
        let Some(mut contents) = MTextContents::of(doc) else { return Ok(()) };
        let dxf = std::mem::take(&mut out.buf);
        let mut lines = dxf.split_inclusive(|b| *b == b'\n');
        while let Some(code) = lines.next() {
            let value = lines.next().ok_or_else(incomplete_pair)?;
            if !contents.replaces(code, value, out)? {
                out.write_all(code)?;
                out.write_all(value)?;
            }
        }
        Ok(())
    }

    /// Replaces the MTEXT contents ([`mtext_contents`]) in DXF text that is given to it one group at a
    /// time.
    struct MTextContents<'d> {
        contents: std::collections::HashMap<u64, &'d str>,
        encoding: Option<acadrust::io::dxf::code_page::LegacyEncoding>,
        /// In an MTEXT, before its embedded object.
        mtext: bool,
        /// The contents of the MTEXT it is in, when they are to be replaced.
        text: Option<&'d str>,
        written: bool,
    }

    impl<'d> MTextContents<'d> {
        /// `None` when no contents need it.
        fn of(doc: &'d acadrust::CadDocument) -> Option<Self> {
            let contents: std::collections::HashMap<_, _> = doc
                .entities()
                .filter_map(|e| match e {
                    acadrust::EntityType::MText(t) if t.value.contains(['^', '\t', '\n']) => Some((t.common.handle.value(), t.value.as_str())),
                    _ => None,
                })
                .collect();
            (!contents.is_empty()).then(|| Self { contents, encoding: legacy_encoding(doc), mtext: false, text: None, written: false })
        }

        /// Whether this group holds contents to replace. The first such group of an MTEXT writes them.
        fn replaces(&mut self, code: &[u8], value: &[u8], out: &mut impl Write) -> acadrust::Result<bool> {
            use acadrust::io::dxf::{DxfStreamWriter, DxfTextWriter};
            match code.trim_ascii() {
                b"0" => {
                    self.mtext = value.trim_ascii() == b"MTEXT";
                    self.text = None;
                    self.written = false;
                }
                b"5" if self.mtext => self.text = handle_in(value).and_then(|h| self.contents.get(&h).copied()),
                b"101" => self.mtext = false,
                b"1" | b"3" if self.mtext => {
                    let Some(mut rest) = self.text else { return Ok(false) };
                    if !self.written {
                        let mut writer = DxfTextWriter::new(out);
                        if let Some(encoding) = self.encoding {
                            writer.set_encoding(encoding);
                        }
                        // Each character can expand to two caret-escape characters. Keep
                        // those pairs together and each group within 250 characters.
                        while let Some((end, _)) = rest.char_indices().nth(125) {
                            let (chunk, tail) = rest.split_at(end);
                            writer.write_xrecord_string(3, chunk)?;
                            rest = tail;
                        }
                        writer.write_xrecord_string(1, rest)?;
                        self.written = true;
                    }
                    return Ok(true);
                }
                _ => {}
            }
            Ok(false)
        }
    }

    #[cfg(test)]
    #[test]
    fn mtext_contents_keeps_other_groups_and_the_output_limit() -> acadrust::Result<()> {
        for version in [acadrust::DxfVersion::AC1015, acadrust::DxfVersion::AC1032] {
            let mut doc = acadrust::CadDocument::new();
            doc.version = version;
            doc.header.code_page = "ANSI_1252".into();
            let mut t = acadrust::MText::with_value("é ^ C", acadrust::Vector3::ZERO);
            t.common.handle = acadrust::Handle::new(0x10);
            doc.add_entity(acadrust::EntityType::MText(Box::new(t)))?;
            // Only the MTEXT's own 1/3 groups change. The embedded object's groups and the
            // following TEXT record must survive byte-for-byte, including their spaces.
            let prefix = b"  0\r\nMTEXT\r\n  5\r\n10\r\n  8\r\n0\r\n";
            let suffix = b"101\r\nEmbedded Object\r\n  1\r\n^ embedded\r\n  3\r\n^ tail\r\n  0\r\nTEXT\r\n  1\r\n^ plain\r\n";
            let raw = [prefix.as_slice(), b"  3\r\nold\r\n  1\r\ntext\r\n", suffix.as_slice()].concat();
            let mut out = CappedWriter { buf: raw.clone(), limit: 4096, exceeded: false };
            mtext_contents(&doc, &mut out)?;
            let value: &[u8] = if version == acadrust::DxfVersion::AC1015 { b"\xe9 ^  C" } else { "é ^  C".as_bytes() };
            assert_eq!(out.buf, [prefix.as_slice(), b"  1\r\n", value, b"\r\n", suffix.as_slice()].concat());
            let mut limited = CappedWriter { buf: raw, limit: 1, exceeded: false };
            assert!(mtext_contents(&doc, &mut limited).is_err());
            assert!(limited.exceeded);
        }
        Ok(())
    }

    /// Most record types named in the skipped-records note.
    const NOTE_TYPES: usize = 6;

    /// The note on object records a failsafe read skipped: how many, and how many of each type
    /// (most first), or nothing when the read was complete.
    pub(crate) fn read_notes(stats: &acadrust::ReadStats) -> Vec<String> {
        let skipped = stats.skipped_source_records;
        if skipped == 0 {
            return Vec::new();
        }
        let label = |t: Option<&str>| match t.map(str::parse::<i16>) {
            Some(Ok(code)) => type_name(code).map_or_else(|| format!("type {code}"), str::to_string),
            Some(Err(_)) => t.unwrap_or_default().to_string(),
            None => "unknown".to_string(),
        };
        let mut by_type: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
        for d in stats.diagnostics.iter().filter(|d| d.record_handle.is_some()) {
            *by_type.entry(label(d.record_type.as_deref())).or_default() += 1;
        }
        let mut types: Vec<(String, usize)> = by_type.into_iter().collect();
        types.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        let mut list: Vec<String> = types.iter().take(NOTE_TYPES).map(|(t, n)| format!("{t} × {n}")).collect();
        if types.len() > NOTE_TYPES {
            list.push(format!("{} more types", types.len() - NOTE_TYPES));
        }
        let of = if stats.source_records > 0 { format!(" of {}", stats.source_records) } else { String::new() };
        let records = if skipped == 1 && of.is_empty() { "object record" } else { "object records" };
        let (were, them) = if skipped == 1 { ("was", "it") } else { ("were", "them") };
        let which = if list.is_empty() { String::new() } else { format!(" ({})", list.join(", ")) };
        vec![format!(
            "DWG: {skipped}{of} {records} couldn't be read and {were} left out{which}; \
             saving over the original file would lose {them}"
        )]
    }

    /// The DXF name of a DWG object type code with a fixed number (classes, 500 and up, are
    /// numbered per file).
    fn type_name(code: i16) -> Option<&'static str> {
        Some(match code {
            1 => "TEXT",
            2 => "ATTRIB",
            3 => "ATTDEF",
            4 => "BLOCK",
            5 => "ENDBLK",
            6 => "SEQEND",
            7 => "INSERT",
            8 => "MINSERT",
            10..=14 => "VERTEX",
            15 | 16 | 29 | 30 => "POLYLINE",
            17 => "ARC",
            18 => "CIRCLE",
            19 => "LINE",
            20..=26 => "DIMENSION",
            27 => "POINT",
            28 => "3DFACE",
            31 => "SOLID",
            32 => "TRACE",
            33 => "SHAPE",
            34 => "VIEWPORT",
            35 => "ELLIPSE",
            36 => "SPLINE",
            37 => "REGION",
            38 => "3DSOLID",
            39 => "BODY",
            40 => "RAY",
            41 => "XLINE",
            42 => "DICTIONARY",
            43 => "OLEFRAME",
            44 => "MTEXT",
            45 => "LEADER",
            46 => "TOLERANCE",
            47 => "MLINE",
            48 => "BLOCK_CONTROL",
            49 => "BLOCK_RECORD",
            50 => "LAYER_CONTROL",
            51 => "LAYER",
            52 => "STYLE_CONTROL",
            53 => "STYLE",
            56 => "LTYPE_CONTROL",
            57 => "LTYPE",
            60 => "VIEW_CONTROL",
            61 => "VIEW",
            62 => "UCS_CONTROL",
            63 => "UCS",
            64 => "VPORT_CONTROL",
            65 => "VPORT",
            66 => "APPID_CONTROL",
            67 => "APPID",
            68 => "DIMSTYLE_CONTROL",
            69 => "DIMSTYLE",
            70 => "VX_CONTROL",
            71 => "VX_TABLE_RECORD",
            72 => "GROUP",
            73 => "MLINESTYLE",
            74 => "OLE2FRAME",
            77 => "LWPOLYLINE",
            78 => "HATCH",
            79 => "XRECORD",
            80 => "ACDBPLACEHOLDER",
            82 => "LAYOUT",
            _ => return None,
        })
    }

    /// Merged table cells onto the cells. acadrust 0.6.3 reads a 2010+ (AC1024+) DWG table's
    /// merged cells into the table's `merged_ranges` only, while its DXF writer writes each cell's
    /// own merge groups (173, 175, 176), so without this the merges would be lost. Tables whose
    /// cells already carry merges are left alone. Each range's first cell gets the span; the
    /// cells it covers are marked merged with no span of their own, as CADCraft's DXF writer does.
    fn table_merges(doc: &mut acadrust::CadDocument) {
        table_merges_within(doc, MAX_MERGE_CELLS);
    }

    /// The most table cells [`table_merges`] visits in one document: each range is capped, but
    /// can cover rows × cols cells, so the total is bounded too.
    const MAX_MERGE_CELLS: usize = 1 << 24;

    /// A table cell's own text height only when the file says it overrides the table style's.
    /// acadrust's DXF writer writes a cell style's height (group 140) whenever the cell has a
    /// style record, even a default 0.18 with no override flag, and CADCraft reads a 140 as an
    /// override (#2501). The override is the cell style's TEXT_HEIGHT property flag or the
    /// content's format override bit 128; without either the row style's override is used, and
    /// with none at all the height is cleared (0 is no override), so the table style's applies.
    fn table_cell_heights(doc: &mut acadrust::CadDocument) {
        use acadrust::entities::table::{CellStyle, CellStylePropertyFlags};
        const CONTENT_TEXT_HEIGHT: i32 = 128;
        // The DXF writer's own numbering: with any override flag set, it writes group 140 only
        // when this one is set too (#4579).
        const DXF_TEXT_HEIGHT: i32 = 0x20;
        let write_height = |style: &mut CellStyle| {
            if style.override_flags != 0 {
                style.override_flags |= DXF_TEXT_HEIGHT;
            }
        };
        for e in doc.entities_mut() {
            let acadrust::entities::EntityType::Table(t) = e else { continue };
            for (row_height, cell) in t.rows.iter_mut().flat_map(|r| {
                let height = r
                    .style
                    .as_ref()
                    .filter(|s| s.sets(CellStylePropertyFlags::TEXT_HEIGHT))
                    .map(|s| s.text_height)
                    .filter(|h| h.is_finite() && *h > 0.0);
                r.cells.iter_mut().map(move |c| (height, c))
            }) {
                // The first content's own height (group 144) when its format override sets bit 128.
                // CADCraft keeps one height for the cell's text, so a later content's override
                // must not stand in for the first content's.
                let content_height = cell
                    .contents
                    .first()
                    .filter(|c| c.format_override_flags & CONTENT_TEXT_HEIGHT != 0)
                    .map(|c| c.text_height)
                    .filter(|h| h.is_finite() && *h > 0.0);
                if let Some(h) = content_height {
                    // CADCraft reads only the style's height (group 140), so carry it there.
                    let style = cell.style.get_or_insert_with(CellStyle::new);
                    style.text_height = h;
                    write_height(style);
                    continue;
                }
                // A style overrides through its property flags or, in newer files, its override
                // flags; anything else is the writer's default and is cleared.
                match (cell.style.as_mut(), row_height) {
                    (Some(style), _) if style.sets(CellStylePropertyFlags::TEXT_HEIGHT) => write_height(style),
                    (Some(style), Some(h)) => {
                        style.text_height = h;
                        write_height(style);
                    }
                    (Some(style), None) => style.text_height = 0.0,
                    (None, Some(h)) => {
                        // Only the height, so the new style overrides nothing else.
                        cell.style = Some(CellStyle { text_height: h, override_flags: DXF_TEXT_HEIGHT, ..CellStyle::new() });
                    }
                    (None, None) => {}
                }
            }
        }
    }

    /// The fix-ups made to a document after the DWG read, returning how many orphaned DGN
    /// components were dropped. The document comes from a third-party reader and is hostile.
    fn post_process(doc: &mut acadrust::CadDocument) -> usize {
        super::fail_in_test("post_process");
        current_style_names(doc);
        table_merges(doc);
        table_cell_heights(doc);
        table_style_rows(doc, false);
        drop_built_rows(doc);
        keep_sort_handles(doc);
        jog_angles(doc);
        drop_orphaned_dgn_components(doc)
    }

    /// Dimension styles' jog angles in a DWG older than 2007 (AC1021), whose DIMSTYLE objects
    /// have no DIMJOGANG (ODA DWG specification, DIMSTYLE: R2007+). acadrust 0.6.6 leaves 0
    /// there, and its DXF writer then gives every style a group 50 of 5° (0 clamped to the
    /// shortest jog) that isn't in the file. Its default, 45°, is left out of the DXF instead, so
    /// a style's jog angle comes from its xdata or the reader's default.
    fn jog_angles(doc: &mut acadrust::CadDocument) {
        if doc.version >= acadrust::DxfVersion::AC1021 {
            return;
        }
        for s in doc.dim_styles.iter_mut() {
            s.dimjogang = std::f64::consts::FRAC_PI_4;
        }
    }

    /// Runs `f`, turning a panic into an error (the reader and writer are guarded the same way).
    fn guarded<R>(f: impl FnOnce() -> R + std::panic::UnwindSafe) -> Result<R, ()> {
        std::panic::catch_unwind(f).map_err(|_| ())
    }

    /// Drop built-in rows that match an in-memory reconstruction, subject to conservative guards
    /// for known differences in DXF row serialization and regeneration order.
    fn drop_built_rows(doc: &mut acadrust::CadDocument) {
        use acadrust::objects::{ObjectType, TableBorderType, TableCellBorder};
        use acadrust::types::Color;
        if doc.version < acadrust::DxfVersion::AC1024
            || !doc.objects.values().any(|object| matches!(object, ObjectType::TableStyle(style) if style.modern_overrides.iter().any(|(_, row)| ROW_NAMES.contains(&row.name.as_str()))))
        {
            return;
        }
        let mut rebuilt = acadrust::CadDocument::new();
        rebuilt.version = doc.version;
        rebuilt.text_styles = doc.text_styles.clone();
        rebuilt.objects = doc
            .objects
            .iter()
            .filter_map(|(h, o)| {
                let ObjectType::TableStyle(style) = o else { return None };
                let mut style = style.clone();
                style.modern_overrides.retain(|(_, row)| !ROW_NAMES.contains(&row.name.as_str()));
                Some((*h, ObjectType::TableStyle(style)))
            })
            .collect();
        if table_style_row_margins(&mut rebuilt).is_err() {
            return;
        }
        // The DXF writer does not refresh an existing map once the overrides are empty. Keep the
        // rows for any style with a linked map so stale map cells cannot replace them on reread.
        let mapped: std::collections::HashSet<_> = doc
            .objects
            .iter()
            .filter_map(|(handle, object)| {
                if !matches!(object, ObjectType::TableStyle(_)) {
                    return None;
                }
                let dictionary = doc.extension_dictionary_handle(*handle)?;
                let Some(ObjectType::Dictionary(entries)) = doc.objects.get(&dictionary) else { return None };
                entries.get("ACAD_ROUNDTRIP_2008_TABLESTYLE_CELLSTYLEMAP").map(|_| *handle)
            })
            .collect();
        for (h, object) in &mut doc.objects {
            let ObjectType::TableStyle(style) = object else { continue };
            if mapped.contains(h) {
                continue;
            }
            let Some(ObjectType::TableStyle(generated)) = rebuilt.objects.get(h) else { continue };
            // Missing rows are reinserted in built-in order. Keep the map if that could reorder
            // rows, or if legacy DXF row groups omit these border or colour values. Raw DXF codes
            // can also differ from the in-memory rows used in the comparison.
            // A legacy fill with no colour rebuilds as a coloured background, so keep the rows.
            if [&style.title_row_style, &style.header_row_style, &style.data_row_style]
                .iter()
                .any(|row| row.fill_enabled && row.fill_color == Color::None)
                || style.raw_dxf_codes.is_some()
                || !style.modern_overrides.iter().take(3).map(|(_, row)| row.name.as_str()).eq(ROW_NAMES)
                || ROW_NAMES.iter().any(|name| style.modern_overrides.iter().filter(|(_, row)| row.name.eq_ignore_ascii_case(name)).count() != 1)
                || style.modern_overrides.iter().take(3).any(|(_, row)| {
                    let cell = &row.cell_style;
                    cell.content_format.content_color == Color::None
                        || cell.borders.iter().any(|grid| {
                            grid.border.border_type != TableBorderType::Single
                                || grid.border.double_line_spacing != 0.0
                                || grid.border.property_flags != TableCellBorder::default().property_flags
                        })
                })
            {
                continue;
            }
            // DXF does not carry the modern base. Its replacement has symmetric margins and
            // default spacing, so do not discard rows that depend on a different base.
            if base_margins(style) != Some(default_base(style)) {
                continue;
            }
            let unique = ROW_NAMES.map(|name| style.modern_overrides.iter().filter(|(_, row)| row.name == name).count() == 1);
            // A retained data row can change the legacy margins written to DXF. Those margins,
            // rather than the DWG's modern base style, are used to rebuild missing rows on read.
            // Keep the other rows too when the data row cannot itself be removed.
            let data_can_be_dropped = unique[2]
                && style.modern_overrides.iter().filter(|(_, row)| row.name == "_DATA").all(|(key, row)| {
                    generated.modern_overrides.iter().any(|(generated_key, generated_row)| key == generated_key && row == generated_row)
                });
            if !data_can_be_dropped && style.modern_overrides.iter().any(|(_, row)| row.name.eq_ignore_ascii_case("_DATA")) {
                continue;
            }
            style.modern_overrides.retain(|(key, row)| {
                !ROW_NAMES.iter().zip(unique).any(|(name, one)| *name == row.name && one)
                    || !generated.modern_overrides.iter().any(|(generated_key, generated_row)| key == generated_key && row == generated_row)
            });
        }
    }

    /// The version a proxy record of a DWG of `version` names its format by (Open Design
    /// Specification for .dwg, proxy objects): 19 for R13, 21 for R14, 23 for 2000, 25 for 2004,
    /// 27 for 2007, 29 for 2010, 31 for 2013 and 33 for 2018; `None` for any other version.
    pub(super) fn proxy_dwg_version(version: acadrust::DxfVersion) -> Option<i32> {
        Some(match version.version_code() {
            1012 => 19,
            1014 => 21,
            1015 => 23,
            1018 => 25,
            1021 => 27,
            1024 => 29,
            1027 => 31,
            1032 => 33,
            _ => return None,
        })
    }

    /// Objects of another application's class that acadrust keeps only as their DWG record
    /// (`ObjectType::Unknown`, which has no DXF form): its DXF writer left them out, and the
    /// references to them went with them (a dimension's extension dictionary entry naming its
    /// application data, say), with no note. Each is carried as a proxy object of its class instead
    /// (DXF Reference, ACAD_PROXY_OBJECT), so the DXF keeps it and a DWG written from that DXF has it
    /// again: its common object data (owner, reactors, extension dictionary) and the streams after
    /// it (data bits, R2007+ strings, object references), as the Open Design Specification for .dwg
    /// splits an object record. Objects of the drawing database's own classes are not turned into
    /// another application's proxies. What is still without a DXF form is named in the notes, so a
    /// save over the original is not mistaken for a complete one.
    fn application_objects(doc: &mut acadrust::CadDocument) -> Vec<String> {
        use acadrust::objects::{ObjectType, ProxyObject};
        let classes: Vec<acadrust::classes::DxfClass> = doc.classes.iter().cloned().collect();
        let source = doc.dwg_source_version.unwrap_or(doc.version);
        if let Some(dwg_version) = proxy_dwg_version(source) {
            let maintenance = i32::from(doc.maintenance_version);
            for object in doc.objects.values_mut() {
                let ObjectType::Unknown { handle, raw_dwg_data: Some(data), raw_dwg_handle_bits, raw_dwg_version: Some(version), type_name, .. } =
                    &*object
                else {
                    continue;
                };
                if !application_class(&classes, type_name) {
                    continue;
                }
                let raw = acadrust::entities::RawRecord { data: data.clone(), handle_bits: *raw_dwg_handle_bits, version: *version };
                let handle = *handle;
                // A record that doesn't split stays as it was, and is named below.
                let Ok(Ok(record)) = std::panic::catch_unwind(AssertUnwindSafe(|| object_record(&raw, handle.value()))) else { continue };
                let Some(class) = classes.iter().find(|c| c.class_number == record.kind && !c.is_an_entity) else { continue };
                *object = ObjectType::ProxyObject(ProxyObject {
                    handle,
                    owner: record.owner,
                    reactors: record.reactors,
                    xdictionary_handle: record.xdictionary,
                    proxy_id: 499,
                    class_id: i32::from(class.class_number),
                    dwg_version,
                    maintenance_version: maintenance,
                    version: (maintenance << 16) | dwg_version,
                    payload: record.payload,
                    text_payload: record.text_payload,
                    object_ids: record.object_ids,
                    ..Default::default()
                });
            }
        }
        let mut left: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
        for object in doc.objects.values() {
            if let ObjectType::Unknown { type_name, raw_dxf_codes: None, .. } = object {
                let n = left.entry(type_name.as_str()).or_insert(0);
                *n = n.saturating_add(1);
            }
        }
        if left.is_empty() {
            return Vec::new();
        }
        let total = left.values().fold(0usize, |a, n| a.saturating_add(*n));
        let mut list: Vec<String> = left.iter().take(NOTE_TYPES).map(|(t, n)| format!("{t:.60} × {n}")).collect();
        if left.len() > NOTE_TYPES {
            list.push(format!("{} more types", left.len() - NOTE_TYPES));
        }
        vec![format!(
            "DWG: {total} objects of types this bridge can't preserve were left out ({}); saving over the original file would lose them",
            list.join(", ")
        )]
    }

    /// Whether `name` is an object class of another application, which only that application
    /// rebuilds: not one of the drawing database's own classes (`AcDb…`/`ACDB…`/`ACAD_…`), whose
    /// leftovers the database regenerates itself.
    fn application_class(classes: &[acadrust::classes::DxfClass], name: &str) -> bool {
        classes.iter().any(|c| {
            !c.is_an_entity
                && c.dxf_name.eq_ignore_ascii_case(name)
                && !c.cpp_class_name.starts_with("AcDb")
                && !["ACDB", "ACAD_", "ACAD"].iter().any(|p| c.dxf_name.to_ascii_uppercase().starts_with(p))
        })
    }

    /// An application object acadrust kept only as its record: the parts a proxy object carries.
    struct ObjectRecord {
        kind: i16,
        owner: acadrust::types::Handle,
        reactors: Vec<acadrust::types::Handle>,
        xdictionary: Option<acadrust::types::Handle>,
        payload: acadrust::objects::ProxyPayload,
        text_payload: acadrust::objects::ProxyPayload,
        object_ids: Vec<acadrust::objects::ProxyObjectReference>,
    }

    /// Split an object record into its common object data and the uninterpreted streams after it
    /// (data bits, R2007+ strings and object references), as an application object's proxy holds
    /// them (Open Design Specification for .dwg, common object data and proxy objects). The record
    /// is hostile: sizes are checked against it, and acadrust's checked stream reader does the rest.
    fn object_record(raw: &acadrust::entities::RawRecord, handle: u64) -> Result<ObjectRecord, String> {
        use acadrust::io::dwg::{
            DwgVersion, dwg_reference_type::DwgReferenceType, dwg_stream_readers::object_reader::DwgObjectReader,
            dwg_stream_writers::bit_writer::DwgBitWriter,
        };
        use acadrust::objects::{ProxyObjectReference, ProxyPayload, ProxyReferenceKind};
        use acadrust::types::{DxfVersion, Handle};
        if raw.data.len() > 32 << 20 {
            return Err("object record exceeds the transport limit".into());
        }
        let handle_bits = usize::try_from(raw.handle_bits).map_err(|_| "object has a negative handle stream size")?;
        let total_bits = raw.data.len().checked_mul(8).ok_or("object record is too large")?;
        if handle_bits > total_bits {
            return Err("object handle stream exceeds its record".into());
        }
        let version = DwgVersion::from_dxf_version(raw.version).map_err(|e| e.to_string())?;
        let mut frame = DwgBitWriter::new(version, raw.version);
        frame.write_modular_short(raw.data.len());
        if raw.version >= DxfVersion::AC1024 {
            frame.write_modular_char(handle_bits);
        }
        frame.write_bytes(&raw.data);
        let reader = DwgObjectReader::new(frame.into_bytes(), raw.version, std::collections::HashMap::new()).map_err(|e| e.to_string())?;
        let (kind, mut streams) = reader.read_record_at(0).map_err(|e| e.to_string())?;
        if kind < 500 {
            return Err("object has no application class".into());
        }
        let common = reader.read_common_non_entity_data(&mut streams, kind);
        streams.check_error().map_err(|e| e.to_string())?;
        if common.common.handle != handle {
            return Err("object record names another handle".into());
        }
        let read_bits = |count: usize, bit: &mut dyn FnMut() -> bool| -> Result<ProxyPayload, String> {
            if count > total_bits {
                return Err("object stream exceeds its record".into());
            }
            let n = u32::try_from(count).map_err(|_| "object stream is too large")?;
            let mut bytes = vec![0u8; count.div_ceil(8)];
            for index in 0..count {
                if bit()
                    && let Some(b) = bytes.get_mut(index / 8)
                {
                    *b |= 0x80 >> (index % 8);
                }
            }
            Ok(ProxyPayload::from_bits(&bytes, n))
        };
        let main = usize::try_from(streams.main_remaining_bits()).map_err(|_| "object body has an invalid size")?;
        let payload = read_bits(main, &mut || streams.read_bit())?;
        let text_payload = if raw.version >= DxfVersion::AC1021 {
            let bits = usize::try_from(streams.text_remaining_bits()).map_err(|_| "object has a negative string stream size")?;
            read_bits(bits, &mut || streams.read_text_bit())?
        } else {
            ProxyPayload::default()
        };
        // Every reference to the end of the handle stream, null ones too: an object keeps a null pointer in its
        // field's place, and the references after it are the next fields' (as acadrust reads a proxy's own). R2010+
        // records give the stream's exact length; the bits of its last byte past it are padding.
        let mut object_ids = Vec::new();
        let mut left = if raw.version >= DxfVersion::AC1024 {
            streams.get_handle_bits().max(0).min(streams.handle_remaining_bits())
        } else {
            streams.handle_remaining_bits()
        };
        while left >= 8 {
            if object_ids.len() >= 100_000 {
                return Err("object has too many references".into());
            }
            let before = streams.handle_remaining_bits();
            let (target, reference) = streams.read_handle_reference(handle);
            let used = before.saturating_sub(streams.handle_remaining_bits());
            if used <= 0 || used > left {
                break;
            }
            left -= used;
            let kind = match reference {
                DwgReferenceType::SoftOwnership => ProxyReferenceKind::SoftOwnership,
                DwgReferenceType::HardOwnership => ProxyReferenceKind::HardOwnership,
                DwgReferenceType::SoftPointer => ProxyReferenceKind::SoftPointer,
                DwgReferenceType::HardPointer => ProxyReferenceKind::HardPointer,
                DwgReferenceType::Undefined => ProxyReferenceKind::Undefined,
            };
            object_ids.push(ProxyObjectReference { handle: Handle::from(target), kind });
        }
        streams.check_error().map_err(|e| e.to_string())?;
        Ok(ObjectRecord {
            kind,
            owner: Handle::from(common.owner_handle),
            reactors: common.reactors.into_iter().map(Handle::from).collect(),
            xdictionary: common.xdictionary_handle.map(Handle::from),
            payload,
            text_payload,
            object_ids,
        })
    }

    /// [`table_merges`] visiting at most `budget` cells in all; a range that would pass it is
    /// left unmerged. Returns the cells visited.
    fn table_merges_within(doc: &mut acadrust::CadDocument, budget: usize) -> usize {
        let mut left = budget;
        for e in doc.entities_mut() {
            let acadrust::entities::EntityType::Table(t) = e else { continue };
            if t.merged_ranges.is_empty() || t.rows.iter().flat_map(|r| &r.cells).any(|c| c.merge_width > 1 || c.merge_height > 1) {
                continue;
            }
            let (rows, cols) = (t.rows.len(), t.columns.len());
            // A real table has at most one merge per cell; more ranges than that come from a
            // damaged file and would only make this rows × cols × ranges.
            let max_ranges = rows.saturating_mul(cols).min(1 << 16);
            for r in t.merged_ranges.iter().take(max_ranges).copied().collect::<Vec<_>>() {
                // Clamp to the table: the ranges come from the file.
                let (bottom, right) = (r.bottom_row.min(rows.saturating_sub(1)), r.right_col.min(cols.saturating_sub(1)));
                if r.top_row > bottom || r.left_col > right || rows == 0 || cols == 0 || (r.top_row, r.left_col) == (bottom, right) {
                    continue;
                }
                let area = (bottom - r.top_row + 1).saturating_mul(right - r.left_col + 1);
                if area > left {
                    continue;
                }
                left -= area;
                let span = |n: usize| i32::try_from(n + 1).unwrap_or(i32::MAX);
                for (ri, row) in t.rows.iter_mut().enumerate().take(bottom + 1).skip(r.top_row) {
                    for (ci, cell) in row.cells.iter_mut().enumerate().take(right + 1).skip(r.left_col) {
                        cell.merged = 1;
                        let first = (ri, ci) == (r.top_row, r.left_col);
                        cell.merge_width = if first { span(right - r.left_col) } else { 0 };
                        cell.merge_height = if first { span(bottom - r.top_row) } else { 0 };
                    }
                }
            }
        }
        budget - left
    }

    /// Draw-order tables (SORTENTSTABLE) keep the sort handles the file gave them. acadrust's DXF
    /// writer renumbers them past every entity handle, but an entity left out of a table sorts by
    /// its own handle, so after renumbering it would draw below every listed entity (#2410). Giving
    /// the table its codes verbatim makes the writer emit them unchanged.
    fn keep_sort_handles(doc: &mut acadrust::CadDocument) {
        use acadrust::objects::ObjectType;
        let version = doc.version;
        for o in doc.objects.values_mut() {
            let ObjectType::SortEntitiesTable(t) = o else { continue };
            let hex = |h: acadrust::types::Handle| format!("{:X}", h.value());
            let mut codes =
                vec![(5, hex(t.handle)), (330, hex(t.owner_handle)), (100, "AcDbSortentsTable".to_string()), (330, hex(t.block_owner_handle))];
            for e in t.entries() {
                codes.push((331, hex(e.entity_handle)));
                codes.push((5, hex(e.sort_handle)));
            }
            t.raw_dxf_codes = Some(codes);
            t.raw_dxf_version = Some(version);
        }
    }

    /// Table styles' title and header suppression between the two places acadrust 0.6.3 keeps
    /// it. 2010+ (AC1024+) DWG stores it only in the style's flags (title 1, header 2), while
    /// acadrust's DXF reader and writer use the `title_suppressed`/`header_suppressed` fields
    /// (groups 280, 281). `to_flags` copies the fields into the flags before a DWG is written;
    /// otherwise the flags are copied into the fields after one is read. Older versions store
    /// both and are left alone.
    fn table_style_rows(doc: &mut acadrust::CadDocument, to_flags: bool) {
        use acadrust::objects::{ObjectType, TableStyleFlags};
        if doc.version < acadrust::DxfVersion::AC1024 {
            return;
        }
        for o in doc.objects.values_mut() {
            let ObjectType::TableStyle(s) = o else { continue };
            for (bit, suppressed) in
                [(TableStyleFlags::TITLE_SUPPRESSED, &mut s.title_suppressed), (TableStyleFlags::HEADER_SUPPRESSED, &mut s.header_suppressed)]
            {
                if to_flags {
                    s.flags.set(bit, *suppressed);
                } else {
                    *suppressed = s.flags.contains(bit);
                }
            }
        }
    }

    /// A FIELD's format string between the two places acadrust 0.6.6 keeps it. Its DXF reader
    /// puts a pre-2007 field's format (group 4) only in `Field::format`, and its DWG writer
    /// writes that one only for versions before 2007; from 2007 it writes `value.format`. A field
    /// read from an older drawing and written as DWG 2007 or later would lose its format
    /// (`dd/MM/yyyy`, `%lu2`). The child values hold no format of their own in the old DXF.
    ///
    /// `legacy`: the group 4 formats of a DXF that was read as a newer version than it declares
    /// ([`legacy_field_formats`]), which the reader then skipped. They go back into an empty
    /// `Field::format` first, as the reader puts them there under the DXF's own version, so a
    /// DWG before 2007 keeps them too.
    fn field_formats(doc: &mut acadrust::CadDocument, legacy: &[(acadrust::Handle, String)]) {
        for (handle, format) in legacy {
            if let Some(acadrust::objects::ObjectType::Field(f)) = doc.objects.get_mut(handle)
                && f.format.is_empty()
            {
                f.format.clone_from(format);
            }
        }
        if doc.version < acadrust::DxfVersion::AC1021 {
            return;
        }
        for o in doc.objects.values_mut() {
            let acadrust::objects::ObjectType::Field(f) = o else { continue };
            if f.value.format.is_empty() && !f.format.is_empty() {
                f.value.format = f.format.clone();
            }
        }
    }

    /// Application name of the record version xdata on a pre-R2010 MLEADERSTYLE.
    pub(super) const MLEADER_VERSION_APP: &str = "ACAD_MLEADERVER";

    /// Every multileader style written before 2010 (AC1024) gets the `ACAD_MLEADERVER` xdata
    /// (1070 = 2) that AutoCAD and ZWCAD write on it. A style read from DXF has none, and ZWCAD
    /// 2025 AUDIT drops such a 2004 (AC1018) style as an invalid, doubly owned dictionary entry,
    /// then clears `CMLEADERSTYLE` (#2875). acadrust adds it itself from hakanaktt/acadrust#351;
    /// this fix-up can go when CADCraft moves to a release with it.
    pub(super) fn mleader_style_versions(doc: &mut acadrust::CadDocument) {
        use acadrust::objects::ObjectType;
        use acadrust::xdata::{ExtendedDataRecord, XDataValue};
        if doc.version >= acadrust::DxfVersion::AC1024 {
            return;
        }
        // The APPID goes in whenever there is a style: one read with the xdata but no APPID would
        // otherwise lose the record in the DWG.
        if !doc.objects.values().any(|o| matches!(o, ObjectType::MultiLeaderStyle(_))) {
            return;
        }
        let styles: Vec<acadrust::Handle> = doc
            .objects
            .iter()
            .filter(|(h, o)| {
                matches!(o, ObjectType::MultiLeaderStyle(_)) && doc.object_xdata.get(h).and_then(|x| x.get_record(MLEADER_VERSION_APP)).is_none()
            })
            .map(|(h, _)| *h)
            .collect();
        if !doc.app_ids.contains(MLEADER_VERSION_APP) {
            let mut app = acadrust::tables::AppId::new(MLEADER_VERSION_APP);
            app.handle = doc.allocate_handle();
            let _ = doc.app_ids.add(app);
        }
        for h in styles {
            let mut record = ExtendedDataRecord::new(MLEADER_VERSION_APP);
            record.add_value(XDataValue::Integer16(2));
            doc.object_xdata.entry(h).or_default().add_record(record);
        }
    }

    /// The DWG dimension flags byte. Its bit 1 is DXF group 70's bit 32 (ODA DWG specification,
    /// common dimension data), which acadrust keeps no copy of from DXF: it is set here as
    /// CADCraft's DXF writer always sets it (#1094). Bit 0, the opposite of group 70's bit 128,
    /// acadrust 0.6.6 reads and writes itself.
    fn dimension_flags(doc: &mut acadrust::CadDocument) {
        for e in doc.entities_mut() {
            let acadrust::entities::EntityType::Dimension(d) = e else { continue };
            d.base_mut().dwg_flags_byte |= 0x02;
        }
    }

    /// Leave out DGN line style components (`LS*COMPONENT`) that no line style definition uses
    /// (#1482). A drawing that once came from `MicroStation` can carry hundreds of thousands of
    /// them, orphaned copies piled up by earlier DGN imports and copy-pastes (`AutoCAD`'s PURGE
    /// removes them as orphaned data): in a real 83 MB site plan they were 888,483 of 889,053
    /// components and made its DXF rendition 1.2 GB, over [`Limits::DEFAULT`], so the file
    /// didn't open at all. No definition that was read refers to them (a definition the reader
    /// skipped can't use them either) and CADCraft doesn't draw DGN line styles, so nothing
    /// visible is lost.
    /// Every component a definition reaches (directly, or through compound and point
    /// components) is kept, as are the definitions; dictionary entries that named a dropped
    /// component go with it. Returns how many were left out.
    fn drop_orphaned_dgn_components(doc: &mut acadrust::CadDocument) -> usize {
        use acadrust::objects::{DgnLineStyleData, ObjectType};
        use std::collections::{HashMap, HashSet};
        // Each component's references, and the definitions' root components to start from.
        let mut refs: HashMap<acadrust::Handle, Vec<acadrust::Handle>> = HashMap::new();
        let mut stack: Vec<acadrust::Handle> = Vec::new();
        for (h, o) in &doc.objects {
            let ObjectType::DgnLineStyle(ls) = o else { continue };
            match &ls.data {
                DgnLineStyleData::Definition { root_component, .. } => stack.push(*root_component),
                DgnLineStyleData::Component { component, .. } => {
                    refs.insert(*h, component.references());
                }
                DgnLineStyleData::Registered { .. } => {}
            }
        }
        if refs.is_empty() {
            return 0;
        }
        // Each component is visited once, so cycles and shared subtrees end.
        let mut used: HashSet<acadrust::Handle> = HashSet::new();
        while let Some(h) = stack.pop() {
            if let Some(r) = refs.get(&h)
                && used.insert(h)
            {
                stack.extend(r.iter().copied());
            }
        }
        let orphans: HashSet<acadrust::Handle> = refs.into_keys().filter(|h| !used.contains(h)).collect();
        if orphans.is_empty() {
            return 0;
        }
        doc.objects.retain(|h, _| !orphans.contains(h));
        doc.dgn_ls_components.retain(|h, _| !orphans.contains(h));
        for o in doc.objects.values_mut() {
            let ObjectType::Dictionary(d) = o else { continue };
            if d.entries.iter().any(|(_, e)| orphans.contains(e)) {
                d.entries.retain(|(_, e)| !orphans.contains(e));
                let keys: HashSet<&str> = d.entries.iter().map(|(k, _)| k.as_str()).collect();
                d.hard_owner_entries.retain(|k| keys.contains(k.as_str()));
            }
        }
        orphans.len()
    }

    /// The old fixed-property layout cannot be written faithfully as DWG 2007 (#3240).
    /// Inspect the original tags: an explicitly present zero 176/177 group is still modern.
    pub(super) fn fixed_visualstyles(dxf: &[u8], doc: &acadrust::CadDocument) -> Result<std::collections::HashSet<acadrust::Handle>, String> {
        use acadrust::objects::ObjectType;
        let mut fixed = std::collections::HashSet::new();
        if doc.version != acadrust::DxfVersion::AC1021 || !doc.objects.values().any(|o| matches!(o, ObjectType::VisualStyle(_))) {
            return Ok(fixed);
        }
        let keep = |record: &VisualStyleRecord, fixed: &mut std::collections::HashSet<_>| {
            if record.candidate
                && record.fixed
                && !record.modern
                && let Some(handle) = record.handle.filter(|h| matches!(doc.objects.get(h), Some(ObjectType::VisualStyle(_))))
            {
                fixed.insert(handle);
            }
        };
        let mut in_section = false;
        let mut section_name = false;
        let mut objects = false;
        let mut record = VisualStyleRecord::default();
        // Every encoded tag takes at least one input byte. Inspect each tag once without
        // retaining geometry or a second drawing-wide tag list beside the decoded document.
        craft_dxf::visit_with_limit(dxf, dxf.len(), |tag| {
            if section_name {
                objects = tag.code == 2 && tag.str_ref().is_some_and(|name| name.trim_end() == "OBJECTS");
                in_section = true;
                section_name = false;
                return;
            }
            if !in_section {
                section_name = tag.code == 0 && tag.str_ref().is_some_and(|name| name.trim_end() == "SECTION");
                return;
            }
            if tag.code == 0 && tag.str_ref().is_some_and(|name| matches!(name.trim_end(), "ENDSEC" | "EOF")) {
                keep(&record, &mut fixed);
                record = VisualStyleRecord::default();
                in_section = false;
            } else if objects {
                if tag.code == 0 {
                    keep(&record, &mut fixed);
                    record = VisualStyleRecord { candidate: tag.str_ref() == Some("VISUALSTYLE"), ..VisualStyleRecord::default() };
                } else {
                    record.read(&tag);
                }
            }
        })
        .map_err(|e| format!("DXF: the VISUALSTYLE layout couldn't be read ({e})"))?;
        keep(&record, &mut fixed);
        Ok(fixed)
    }

    #[derive(Default)]
    struct VisualStyleRecord {
        candidate: bool,
        handle: Option<acadrust::Handle>,
        handle_seen: bool,
        visual_style: bool,
        fixed: bool,
        modern: bool,
    }

    impl VisualStyleRecord {
        fn read(&mut self, tag: &craft_dxf::Tag) {
            if !self.candidate {
                return;
            }
            if tag.code == 5 && !self.handle_seen {
                self.handle_seen = true;
                self.handle = tag.str_ref().and_then(|h| u64::from_str_radix(h.trim(), 16).ok().map(acadrust::Handle::new));
            }
            if tag.code == 100 {
                self.visual_style = tag.str_ref() == Some("AcDbVisualStyle");
            } else if self.visual_style {
                self.fixed |= matches!(tag.code, 40..=44 | 62..=67 | 70..=79 | 90..=93 | 170 | 171 | 173..=175 | 290 | 291 | 421);
                self.modern |= matches!(tag.code, 176 | 177);
            }
        }
    }

    fn clear_style_handle(handle: &mut acadrust::Handle, removed: &std::collections::HashSet<acadrust::Handle>) {
        if removed.contains(handle) {
            *handle = acadrust::Handle::NULL;
        }
    }

    fn clear_style_common(common: &mut acadrust::entities::EntityCommon, removed: &std::collections::HashSet<acadrust::Handle>) {
        for handle in [&mut common.full_visual_style_handle, &mut common.face_visual_style_handle, &mut common.edge_visual_style_handle] {
            if handle.is_some_and(|h| removed.contains(&h)) {
                *handle = None;
            }
        }
    }

    fn clear_style_object(object: &mut acadrust::objects::ObjectType, removed: &std::collections::HashSet<acadrust::Handle>) {
        use acadrust::objects::ObjectType;
        match object {
            ObjectType::Dictionary(d) => {
                let mut keys: std::collections::HashSet<String> =
                    d.entries.iter().filter(|(_, h)| removed.contains(h)).map(|(key, _)| key.to_ascii_lowercase()).collect();
                d.entries.retain(|(_, h)| !removed.contains(h));
                // A duplicate key can still have a retained entry. Do not change unrelated
                // ownership metadata, including metadata that was already orphaned.
                for (key, _) in &d.entries {
                    keys.remove(&key.to_ascii_lowercase());
                }
                d.hard_owner_entries.retain(|key| !keys.contains(&key.to_ascii_lowercase()));
            }
            ObjectType::DictionaryWithDefault(d) => {
                clear_style_handle(&mut d.default_handle, removed);
                d.entries.retain(|(_, h)| !removed.contains(h));
            }
            ObjectType::Layout(layout) => clear_style_handle(&mut layout.visual_style_handle, removed),
            ObjectType::PlotSettings(settings) => clear_style_handle(&mut settings.visual_style_handle, removed),
            ObjectType::TableContent(table) => clear_style_common(&mut table.common, removed),
            _ => {}
        }
    }

    fn clear_style_references(doc: &mut acadrust::CadDocument, removed: &std::collections::HashSet<acadrust::Handle>) {
        if removed.is_empty() {
            return;
        }
        for object in doc.objects.values_mut() {
            clear_style_object(object, removed);
        }
        for view in doc.views.iter_mut() {
            clear_style_handle(&mut view.visual_style_handle, removed);
        }
        for vport in doc.vports.iter_mut() {
            clear_style_handle(&mut vport.visual_style_handle, removed);
        }
        for entity in doc.entities_mut() {
            clear_style_common(entity.common_mut(), removed);
            if let acadrust::entities::EntityType::Viewport(viewport) = entity {
                clear_style_handle(&mut viewport.visual_style_handle, removed);
                clear_style_handle(&mut viewport.shade_plot_handle, removed);
            }
        }
    }

    /// Leave out what acadrust can't write as this DWG version: other programs' custom entities
    /// and objects without raw DWG data of that version. acadrust 0.6.4 refuses the whole file
    /// for one of them (0.6.3 left them out); CADCraft already tells the user which entity types
    /// a DWG doesn't keep (`not_saved`), so the rest of the drawing is written. Returns how many
    /// records of each DXF type were left out, so a save can say so.
    pub(super) fn drop_unwritable(doc: &mut acadrust::CadDocument, fixed_styles: &std::collections::HashSet<acadrust::Handle>) -> super::Unwritten {
        let version = doc.version;
        let mut dropped = super::Unwritten::new();
        let mut count = |name: &str| {
            let n = dropped.entry(name.trim().to_ascii_uppercase()).or_insert(0);
            *n = n.saturating_add(1);
        };
        let unwritable: Vec<acadrust::Handle> = doc
            .entities()
            .filter_map(|e| match e {
                acadrust::entities::EntityType::Unknown(u)
                    if u.raw_dwg_data.is_none() || u.dwg_source_version.is_some_and(|v| v != version) || version == acadrust::DxfVersion::AC1009 =>
                {
                    count(&u.dxf_name);
                    Some(u.common.handle)
                }
                _ => None,
            })
            .collect();
        for h in &unwritable {
            doc.remove_entity(*h);
        }
        let objects: Vec<acadrust::Handle> = doc
            .objects
            .iter()
            .filter_map(|(h, o)| match o {
                acadrust::objects::ObjectType::VisualStyle(_) if version == acadrust::DxfVersion::AC1021 && fixed_styles.contains(h) => {
                    count("VISUALSTYLE");
                    Some(*h)
                }
                acadrust::objects::ObjectType::Unknown { type_name, raw_dwg_data, raw_dwg_version, .. }
                    if raw_dwg_data.is_none() || raw_dwg_version.is_some_and(|v| v != version) || version == acadrust::DxfVersion::AC1009 =>
                {
                    count(type_name);
                    Some(*h)
                }
                _ => None,
            })
            .collect();
        let removed_styles = objects.iter().filter(|h| fixed_styles.contains(h)).copied().collect();
        for h in &objects {
            doc.objects.remove(h);
        }
        clear_style_references(doc, &removed_styles);
        dropped
    }

    /// Header variables the DWG reader fills in but acadrust's DXF writer (0.6.3) leaves out of
    /// the HEADER section: (name, group code, value).
    fn unwritten_header_vars(h: &acadrust::document::HeaderVariables) -> [(&'static str, i32, String); 7] {
        [
            // DWG holds radians; `$ANGBASE` is in degrees.
            ("$ANGBASE", 50, h.angle_base.to_degrees().to_string()),
            ("$ANGDIR", 70, h.angle_direction.to_string()),
            ("$FILLETRAD", 40, h.fillet_radius.to_string()),
            ("$CHAMFERA", 40, h.chamfer_distance_a.to_string()),
            ("$CHAMFERB", 40, h.chamfer_distance_b.to_string()),
            ("$ELEVATION", 40, h.elevation.to_string()),
            ("$THICKNESS", 40, h.thickness.to_string()),
        ]
    }

    /// Add the [`unwritten_header_vars`] to the HEADER section of acadrust's DXF text, before its
    /// ENDSEC; a variable the writer already wrote is left alone. Text of another layout than
    /// acadrust's (`  0\r\nSECTION\r\n  2\r\nHEADER\r\n` … `  0\r\nENDSEC\r\n`) is left unchanged.
    /// Fails when the variables would take the text past the limit of `out`.
    fn add_header_vars(out: &mut CappedWriter, h: &acadrust::document::HeaderVariables) -> acadrust::Result<()> {
        const START: &[u8] = b"  0\r\nSECTION\r\n  2\r\nHEADER\r\n";
        const END: &[u8] = b"\r\n  0\r\nENDSEC\r\n";
        if !out.buf.starts_with(START) {
            return Ok(());
        }
        let Some(end) = out.buf.windows(END.len()).position(|w| w == END).map(|p| p + 2) else { return Ok(()) };
        let section = out.buf.get(..end).unwrap_or_default();
        let mut add = String::new();
        for (name, code, value) in unwritten_header_vars(h) {
            let written = section.windows(name.len() + 2).any(|w| w.starts_with(name.as_bytes()) && w.ends_with(b"\r\n"));
            if !written {
                push_header_var(&mut add, name, code, &value);
            }
        }
        Ok(out.insert(end, add.as_bytes())?)
    }

    /// Adds one header variable to `out` as DXF text, unless its value is not a finite number.
    fn push_header_var(out: &mut String, name: &str, code: i32, value: &str) {
        if value.parse::<f64>().is_ok_and(f64::is_finite) {
            let _ = write!(out, "  9\r\n{name}\r\n{code:>3}\r\n{value}\r\n");
        }
    }

    /// Dynamic block purge preventers (`ACDB_DYNAMICBLOCKPURGEPREVENTER_VERSION`, in a dynamic
    /// block record's extension dictionary) into the DXF. acadrust 0.6.5's DXF writer left them
    /// out, entry and object (0.6.9 writes them, and then nothing is added), though its DXF reader
    /// and DWG writer handle them; without them a DWG
    /// saved by CADCraft lets AutoCAD's PURGE remove a dynamic block's representations after a
    /// round trip through an older version. Each goes back (groups after the DXF Reference's
    /// common object groups: 70 version, 340 block record) with its entry in its dictionary (before
    /// the dictionary's xdata, when it has any: entries come before the 1001 groups); one whose
    /// handle is already there, or already restored by this call, is left alone. A name that isn't a
    /// plain DXF name, or a key with a line break, is left out, and so is what would take the text
    /// past `limit` bytes (a later, smaller one still goes back). A key is written in the drawing's
    /// code page before AC1021, with a caret escaped as an XRECORD string is, so the DXF reader's
    /// `^ ` decoding gives the key back. The OBJECTS section is indexed once.
    fn add_purge_preventers(mut dxf: Vec<u8>, doc: &acadrust::CadDocument, limit: usize) -> Vec<u8> {
        use acadrust::objects::{DynamicBlockData, ObjectType};
        let preventer = |name: &str| {
            let plain = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            let n: String = name.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_uppercase()).collect();
            plain && n.starts_with("ACDBDYNAMICBLOCKPURGEPREVENTER")
        };
        let mut found: Vec<(acadrust::Handle, &str, &acadrust::objects::DynamicBlockObject)> = Vec::new();
        for (h, o) in &doc.objects {
            let ObjectType::Dictionary(d) = o else { continue };
            for (key, e) in &d.entries {
                if let Some(ObjectType::DynamicBlock(p)) = doc.objects.get(e)
                    && preventer(&p.dxf_name)
                    && !key.contains(['\r', '\n'])
                    && p.owner == *h
                {
                    found.push((*h, key.as_str(), p));
                }
            }
        }
        if found.is_empty() {
            return dxf;
        }
        let find = |dxf: &[u8], pat: &[u8], from: usize| dxf.get(from..).and_then(|t| t.windows(pat.len()).position(|w| w == pat)).map(|p| p + from);
        // The section's own header: a layer or block named OBJECTS has a group 2 of that value too.
        let Some(objects) = find(&dxf, b"  0\r\nSECTION\r\n  2\r\nOBJECTS\r\n", 0) else { return dxf };
        let Some(objects_end) = find(&dxf, b"  0\r\nENDSEC\r\n", objects) else { return dxf };
        let index = ObjectIndex::of(&dxf, objects, objects_end);
        // (where, groups): dictionary entries, then the objects at the section's end.
        let mut inserts: Vec<(usize, Vec<u8>)> = Vec::new();
        let mut restored = std::collections::HashSet::new();
        let mut records = String::new();
        let mut added = 0usize;
        let hex = |h: acadrust::Handle| format!("{:X}", h.value());
        for (dict, key, p) in found {
            let DynamicBlockData::Representation(r) = &p.data else { continue };
            let handle = hex(p.handle);
            // Two keys naming one preventer restore it once, under the first.
            if index.handles.contains(&handle) || restored.contains(&handle) {
                continue;
            }
            let Some(&at) = index.dictionaries.get(&hex(dict)) else { continue };
            let mut entry = Vec::new();
            {
                use acadrust::io::dxf::{DxfStreamWriter, DxfTextWriter};
                let mut writer = DxfTextWriter::new(&mut entry);
                if doc.version < acadrust::DxfVersion::AC1021
                    && let Some(encoding) = acadrust::io::dxf::code_page::encoding_from_code_page(&doc.header.code_page)
                {
                    writer.set_encoding(encoding);
                }
                if writer.write_xrecord_string(3, key).is_err() {
                    continue;
                }
            }
            entry.extend_from_slice(format!("360\r\n{handle}\r\n").as_bytes());
            let reactors: String = p.reactors.iter().map(|h| format!("330\r\n{}\r\n", hex(*h))).collect();
            let reactors = if reactors.is_empty() { String::new() } else { format!("102\r\n{{ACAD_REACTORS\r\n{reactors}102\r\n}}\r\n") };
            // Its extension dictionary, when the output holds that object.
            let xdictionary = match p.xdictionary_handle.map(hex) {
                Some(x) if index.handles.contains(&x) => format!("102\r\n{{ACAD_XDICTIONARY\r\n360\r\n{x}\r\n102\r\n}}\r\n"),
                _ => String::new(),
            };
            let record = format!(
                "  0\r\n{name}\r\n  5\r\n{h}\r\n{reactors}{xdictionary}330\r\n{owner}\r\n100\r\nAcDbDynamicBlockPurgePreventer\r\n 70\r\n{flags}\r\n340\r\n{block}\r\n",
                name = p.dxf_name,
                h = hex(p.handle),
                owner = hex(p.owner),
                flags = r.flags,
                block = hex(r.block),
            );
            let grown = added.saturating_add(entry.len()).saturating_add(record.len());
            if dxf.len().saturating_add(grown) > limit {
                continue;
            }
            added = grown;
            restored.insert(handle);
            inserts.push((at, entry));
            records.push_str(&record);
        }
        // First among insertions at the same place (stable sort; one spliced later goes before it):
        // an entry for the section's last dictionary stays in it, ahead of the new objects.
        inserts.insert(0, (objects_end, records.into_bytes()));
        inserts.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
        for (at, text) in inserts {
            dxf.splice(at..at, text);
        }
        dxf
    }

    /// The records of an ASCII DXF's OBJECTS section, read once: every record's own handle, and
    /// for each DICTIONARY where a new entry goes: at the start of its xdata (its first 1001
    /// group) when it has any, else at the end of its record (upper-case hex).
    struct ObjectIndex {
        handles: std::collections::HashSet<String>,
        dictionaries: std::collections::HashMap<String, usize>,
    }

    impl ObjectIndex {
        /// Index the records between `from` and `to` (the section's `ENDSEC` record).
        fn of(dxf: &[u8], from: usize, to: usize) -> ObjectIndex {
            let mut index = ObjectIndex { handles: Default::default(), dictionaries: Default::default() };
            // The record being read: (kind, own handle, where its xdata starts).
            let mut open: Option<(String, Option<String>, Option<usize>)> = None;
            let close = |open: Option<(String, Option<String>, Option<usize>)>, end: usize, index: &mut ObjectIndex| {
                if let Some((kind, Some(h), xdata)) = open {
                    if kind == "DICTIONARY" {
                        index.dictionaries.entry(h.clone()).or_insert(xdata.unwrap_or(end));
                    }
                    index.handles.insert(h);
                }
            };
            let body = dxf.get(from..to).unwrap_or(&[]);
            let mut at = 0;
            let line = |at: usize| -> Option<(&[u8], usize)> {
                let rest = body.get(at..)?;
                let n = rest.windows(2).position(|w| w == b"\r\n")?;
                Some((rest.get(..n)?, at + n + 2))
            };
            while let Some((code, next)) = line(at)
                && let Some((value, after)) = line(next)
            {
                let value = String::from_utf8_lossy(value).trim().to_ascii_uppercase();
                match String::from_utf8_lossy(code).trim() {
                    "0" => {
                        close(open.take(), from + at, &mut index);
                        open = Some((value, None, None));
                    }
                    "5" => {
                        if let Some((_, h @ None, _)) = &mut open {
                            *h = Some(value);
                        }
                    }
                    "1001" => {
                        if let Some((_, _, x)) = &mut open {
                            x.get_or_insert(from + at);
                        }
                    }
                    _ => {}
                }
                at = after;
            }
            close(open, to, &mut index);
            index
        }
    }

    /// [`add_header_vars`] for acadrust's binary DXF: the same variables, added before the
    /// HEADER section's ENDSEC with two-byte group codes, values as 8-byte doubles (codes 40, 50)
    /// or 2-byte integers (code 70), little-endian; a variable already written is left alone.
    /// Data of another layout (no sentinel, or a HEADER section not first) is left unchanged.
    /// Fails when the variables would take the data past the limit of `out`.
    fn add_header_vars_binary(out: &mut CappedWriter, h: &acadrust::document::HeaderVariables) -> acadrust::Result<()> {
        const START: &[u8] = b"AutoCAD Binary DXF\r\n\x1a\0\0\0SECTION\0\x02\0HEADER\0";
        const END: &[u8] = b"\0\0ENDSEC\0";
        if !out.buf.starts_with(START) {
            return Ok(());
        }
        let Some(end) = out.buf.windows(END.len()).position(|w| w == END) else { return Ok(()) };
        let section = out.buf.get(..end).unwrap_or_default();
        let mut add = Vec::new();
        for (name, code, value) in unwritten_header_vars(h) {
            let mut key = vec![9u8, 0];
            key.extend_from_slice(name.as_bytes());
            key.push(0);
            if section.windows(key.len()).any(|w| w == key.as_slice()) {
                continue;
            }
            let Ok(v) = value.parse::<f64>() else { continue };
            let bytes = match code {
                // Integer codes hold whole values in range; anything else is not written.
                70 if v.fract() == 0.0 && (f64::from(i16::MIN)..=f64::from(i16::MAX)).contains(&v) => {
                    i16::try_from(v as i64).ok().map(|n| n.to_le_bytes().to_vec())
                }
                70 => None,
                _ if v.is_finite() => Some(v.to_le_bytes().to_vec()),
                _ => None,
            };
            let (Some(bytes), Ok(code)) = (bytes, u16::try_from(code)) else { continue };
            add.extend_from_slice(&key);
            add.extend_from_slice(&code.to_le_bytes());
            add.extend_from_slice(&bytes);
        }
        Ok(out.insert(end, &add)?)
    }

    /// Collects the DXF text and fails the write once it would grow past `limit`.
    struct CappedWriter {
        buf: Vec<u8>,
        limit: usize,
        exceeded: bool,
    }

    impl CappedWriter {
        /// Fails when `more` bytes don't fit. Once over, every later call fails too.
        fn check(&mut self, more: usize) -> std::io::Result<()> {
            if self.exceeded || self.buf.len().saturating_add(more) > self.limit {
                self.exceeded = true;
                return Err(std::io::Error::other("DXF size limit reached"));
            }
            Ok(())
        }

        /// Puts `b` into what is already written, before the byte at `at`.
        fn insert(&mut self, at: usize, b: &[u8]) -> std::io::Result<()> {
            self.check(b.len())?;
            self.buf.splice(at..at, b.iter().copied());
            Ok(())
        }
    }

    impl Write for CappedWriter {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.check(b.len())?;
            self.buf.extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// Oldest DWG version written; older DXF input is written as this version.
    const MIN_DWG_VERSION: acadrust::DxfVersion = acadrust::DxfVersion::AC1018;

    /// Convert DXF bytes into a DWG file of the DXF's version, and at least `AutoCAD` 2004
    /// (AC1018).
    ///
    /// # Errors
    ///
    /// Returns an error when the DXF cannot be decoded or the DWG cannot be written, including oversized input.
    pub fn dxf_to_dwg(dxf: &[u8]) -> Result<Vec<u8>, String> {
        convert(dxf, None, None, LimitOptions::fixed(Limits::DEFAULT)).map(|(dwg, _)| dwg)
    }

    /// Convert DXF bytes into a DWG file of `version`, a code from [`super::VERSIONS`] ("AC1032"),
    /// whatever version the DXF declares.
    ///
    /// # Errors
    ///
    /// Returns an error for an unsupported version, invalid DXF, oversized input, or a DWG write failure.
    pub fn dxf_to_dwg_as(dxf: &[u8], version: &str) -> Result<Vec<u8>, String> {
        dxf_to_dwg_noted(dxf, version).map(|(dwg, _)| dwg)
    }

    /// [`dxf_to_dwg_as`], also returning what the DWG writer left out: how many records of each
    /// DXF type it can't write (other programs' custom entities and objects that the DWG reader
    /// didn't read from a DWG of this version), empty when the DWG keeps everything.
    pub fn dxf_to_dwg_noted(dxf: &[u8], version: &str) -> Result<(Vec<u8>, super::Unwritten), String> {
        dxf_to_dwg_noted_with(dxf, version, None, Limits::DEFAULT)
    }

    /// [`dxf_to_dwg_noted`] or, with a `kept` version, [`dxf_to_dwg_kept_noted`], within `limits`:
    /// the DXF may be as large as `limits.max_dxf_bytes`. A fixed limit: see
    /// [`dxf_to_dwg_noted_options`] for limits that follow the memory.
    ///
    /// # Errors
    ///
    /// Returns an error for an unsupported version, a DXF over `limits.max_dxf_bytes` or with more
    /// group codes than [`LimitOptions::max_tags`] gives for these limits, invalid DXF, or a DWG
    /// write failure.
    pub fn dxf_to_dwg_noted_with(dxf: &[u8], version: &str, kept: Option<&str>, limits: Limits) -> Result<(Vec<u8>, super::Unwritten), String> {
        dxf_to_dwg_noted_options(dxf, version, kept, LimitOptions::fixed(limits))
    }

    /// [`dxf_to_dwg_noted_with`] within `options`. Saving a drawing as DWG takes
    /// [`LimitOptions::for_saving`], which counts the memory the open drawing holds, so a plan whose
    /// rendition was over the default 1 GB can be saved as DWG where it could be opened.
    ///
    /// # Errors
    ///
    /// Returns an error for an unsupported version, a DXF over the DXF limit of `options` or with
    /// more group codes than [`LimitOptions::max_tags`], invalid DXF, or a DWG write failure.
    pub fn dxf_to_dwg_noted_options(
        dxf: &[u8],
        version: &str,
        kept: Option<&str>,
        options: LimitOptions,
    ) -> Result<(Vec<u8>, super::Unwritten), String> {
        let kept = kept.map(|k| acadrust::DxfVersion::from_version_string(k.trim().to_ascii_uppercase().as_str()));
        let kept = kept.filter(|k| *k != acadrust::DxfVersion::Unknown);
        convert(dxf, Some(writable(version)?), kept, options)
    }

    /// Like [`dxf_to_dwg_as`], for a DXF that declares an older version than the groups it carries
    /// over from another file. CADCraft's R2000 DWG bridge holds the objects it keeps without
    /// modelling them (render settings, fields, associative and dynamic block data) as they were
    /// read from a file of version `kept` ("AC1032"), and acadrust reads several of those
    /// differently by version: read as R2000, an AC1032 file's mental ray render settings came out
    /// a class version too high, for which the ODA rejects the whole DWG, and a field lost its
    /// cached value. So the DXF is read as `kept` declares; the formats of the DXF's own pre-2007
    /// fields, which the reader skips then, are restored. A `kept`
    /// version that is unknown, or not newer than the DXF's own, changes nothing.
    pub fn dxf_to_dwg_kept_as(dxf: &[u8], version: &str, kept: &str) -> Result<Vec<u8>, String> {
        dxf_to_dwg_kept_noted(dxf, version, kept).map(|(dwg, _)| dwg)
    }

    /// [`dxf_to_dwg_kept_as`], also returning what the DWG writer left out, as
    /// [`dxf_to_dwg_noted`] does.
    pub fn dxf_to_dwg_kept_noted(dxf: &[u8], version: &str, kept: &str) -> Result<(Vec<u8>, super::Unwritten), String> {
        dxf_to_dwg_noted_with(dxf, version, Some(kept), Limits::DEFAULT)
    }

    /// The DWG version for a code from [`super::VERSIONS`].
    fn writable(version: &str) -> Result<acadrust::DxfVersion, String> {
        Ok(match version.trim().to_ascii_uppercase().as_str() {
            "AC1012" => acadrust::DxfVersion::AC1012,
            "AC1014" => acadrust::DxfVersion::AC1014,
            "AC1015" => acadrust::DxfVersion::AC1015,
            "AC1018" => acadrust::DxfVersion::AC1018,
            "AC1021" => acadrust::DxfVersion::AC1021,
            "AC1024" => acadrust::DxfVersion::AC1024,
            "AC1027" => acadrust::DxfVersion::AC1027,
            "AC1032" => acadrust::DxfVersion::AC1032,
            _ => return Err(super::unsupported(version)),
        })
    }

    /// The ASCII DXF with its `$ACADVER` set to `kept` when that is newer than the version it
    /// declares, or `None` to read it as it is (binary, no `$ACADVER`, or non-ASCII text without a
    /// `$DWGCODEPAGE` to decode it by). From AutoCAD 2007 (AC1021) a DXF is UTF-8, so other bytes
    /// are first decoded with the code page the DXF declares. The code-page escapes an older DXF
    /// writes (`\U+XXXX`, `\M+`; CADCraft's R2000 DXF is ASCII with such escapes) stay: `convert`
    /// decodes them once its own scans are done ([`decode_escapes`]).
    pub(super) fn declare_version(dxf: &[u8], kept: acadrust::DxfVersion) -> Option<Vec<u8>> {
        if dxf.starts_with(b"AutoCAD Binary DXF") {
            return None;
        }
        let (_, declared) = header_value(dxf, b"$ACADVER")?;
        let declared = acadrust::DxfVersion::from_version_string(std::str::from_utf8(declared).ok()?);
        if declared >= kept {
            return None;
        }
        let text: std::borrow::Cow<'_, [u8]> = if dxf.is_ascii() || kept < acadrust::DxfVersion::AC1021 {
            std::borrow::Cow::Borrowed(dxf)
        } else {
            // As acadrust decodes an older DXF: by its code page, Windows-1252 for one it doesn't
            // know; a code page that names UTF-8 needs no decoding.
            let (_, code_page) = header_value(dxf, b"$DWGCODEPAGE")?;
            match acadrust::io::dxf::code_page::encoding_from_code_page(std::str::from_utf8(code_page).ok()?) {
                Some(encoding) => {
                    let (text, errors) = encoding.decode_without_bom_handling(dxf);
                    if errors {
                        return None;
                    }
                    std::borrow::Cow::Owned(text.into_owned().into_bytes())
                }
                None => std::borrow::Cow::Borrowed(std::str::from_utf8(dxf).ok()?.as_bytes()),
            }
        };
        let (at, value) = header_value(&text, b"$ACADVER")?;
        let code = kept.to_string();
        let mut out = Vec::with_capacity(text.len().saturating_add(code.len()));
        out.extend_from_slice(text.get(..at)?);
        out.extend_from_slice(code.as_bytes());
        out.extend_from_slice(text.get(at.checked_add(value.len())?..)?);
        Some(out)
    }

    /// DXF text with the code-page escapes (`\U+XXXX`, `\M+`) of each line decoded, as acadrust's
    /// reader decodes them in a DXF before 2007, or `None` when it has none.
    ///
    /// acadrust's reader decodes a line's code-page escapes and then its caret escapes (`^J`,
    /// `^M`, `^I`, `^ `), and drops a carriage return that ends the line. A line feed that an
    /// escape stands for is written as `^J`, and a carriage return that ends the decoded line as
    /// `^M`, so no value is cut in two and the reader of a later DXF reads the same text. Each of
    /// those escapes is at least 7 bytes, so the text does not get longer.
    pub(super) fn decode_escapes(s: &str) -> Option<String> {
        use acadrust::io::dxf::code_page::{decode_legacy_escapes, has_legacy_escape};
        if !has_legacy_escape(s) {
            return None;
        }
        let mut out = String::with_capacity(s.len());
        for line in s.split_inclusive('\n') {
            let body = line.trim_end_matches(['\r', '\n']);
            if !has_legacy_escape(body) {
                out.push_str(line);
                continue;
            }
            let decoded = decode_legacy_escapes(body);
            let mut chars = decoded.chars().peekable();
            while let Some(c) = chars.next() {
                match c {
                    '\n' => out.push_str("^J"),
                    '\r' if chars.peek().is_none() => out.push_str("^M"),
                    c => out.push(c),
                }
            }
            out.push_str(line.get(body.len()..).unwrap_or_default());
        }
        Some(out)
    }

    /// The format (group 4) of each FIELD record in an ASCII DXF, by handle. acadrust 0.6.6 reads
    /// it only from a DXF that declares a version before 2007 (AC1021), where it follows the
    /// field code or the object handles, before group 91 (`read_field_object_dxf`). When
    /// [`declare_version`] made an older DXF read as 2007 or later, a field the DXF wrote itself
    /// would lose its format; a field carried over from a 2007+ file has none and keeps its own
    /// `value.format`.
    fn legacy_field_formats(dxf: &[u8]) -> Vec<(acadrust::Handle, String)> {
        let Some(pairs) = super::proxy_transport::text_pairs(dxf) else { return Vec::new() };
        let mut formats = Vec::new();
        let (mut in_field, mut handle, mut format, mut past) = (false, None, None, false);
        for pair in pairs {
            let Some((code, value)) = pair else { break };
            match code {
                0 => {
                    if let (Some(h), Some(f)) = (handle.take(), format.take()) {
                        formats.push((h, f));
                    }
                    in_field = value == "FIELD" || value == "ACDBFIELD";
                    (handle, format, past) = (None, None, false);
                }
                5 if in_field && handle.is_none() => handle = u64::from_str_radix(value.trim(), 16).ok().map(acadrust::Handle::new),
                4 if in_field && !past && format.is_none() => format = Some(value),
                91 if in_field => past = true,
                _ => {}
            }
        }
        formats
    }

    /// The byte offset and the trimmed value of header variable `name` in an ASCII DXF: the value
    /// of the group that follows the `9` group naming it. The file is read as (group code,
    /// value) line pairs, in one pass with no buffering, up to the first `0`/`ENDSEC`, the end
    /// of the HEADER section: a large input without one costs time, not memory (a line index of
    /// a 32 MiB file used 0.8 GB). Lines may end in `\r\n`.
    pub(super) fn header_value<'a>(dxf: &'a [u8], name: &[u8]) -> Option<(usize, &'a [u8])> {
        let mut offset = 0usize;
        let mut lines = dxf.split(|b| *b == b'\n').map(|line| {
            let at = offset.saturating_add(line.len() - line.trim_ascii_start().len());
            offset = offset.saturating_add(line.len()).saturating_add(1);
            (at, line.trim_ascii())
        });
        while let (Some((_, code)), Some((_, value))) = (lines.next(), lines.next()) {
            if code == b"0" && value == b"ENDSEC" {
                return None;
            }
            if code == b"9" && value == name {
                let (_, code) = lines.next()?;
                let (at, value) = lines.next()?;
                return (code != b"0" && code != b"9").then_some((at, value));
            }
        }
        None
    }

    /// The current dimension and text styles' names from their handles: a DWG stores the
    /// handles, and the reader leaves the names at "Standard", so a drawing reopened from DWG
    /// lost its current dimension style (#1051).
    fn current_style_names(doc: &mut acadrust::CadDocument) {
        let h = doc.header.current_dimstyle_handle;
        if let Some(n) = doc.dim_styles.iter().find(|ds| ds.handle == h && !h.is_null()).map(|ds| ds.name.clone()) {
            doc.header.current_dimstyle_name = n;
        }
        let h = doc.header.current_text_style_handle;
        if let Some(n) = doc.text_styles.iter().find(|ts| ts.handle == h && !h.is_null()).map(|ts| ts.name.clone()) {
            doc.header.current_text_style_name = n;
        }
    }

    /// The current dimension style (`$DIMSTYLE`) by its name: the DXF gives the name, and the
    /// handle read with it needn't be the style's in the document, in which case the DWG writer
    /// fell back to Standard and `AutoCAD` opened the drawing with Standard current (#1051).
    fn current_dimstyle(doc: &mut acadrust::CadDocument) {
        let name = doc.header.current_dimstyle_name.clone();
        if let Some(h) = doc.dim_styles.iter().find(|ds| ds.name.eq_ignore_ascii_case(&name)).map(|ds| ds.handle) {
            doc.header.current_dimstyle_handle = h;
        }
    }

    /// The current text style (`$TEXTSTYLE`) by its name, the same way as [`current_dimstyle`]:
    /// the handle read with the DXF needn't be the style's in the document, in which case the DWG
    /// writer fell back to Standard and `AutoCAD` opened the drawing with Standard current (#1650).
    fn current_text_style(doc: &mut acadrust::CadDocument) {
        let name = doc.header.current_text_style_name.clone();
        if let Some(h) = doc.text_styles.iter().find(|ts| ts.name.eq_ignore_ascii_case(&name)).map(|ts| ts.handle) {
            doc.header.current_text_style_handle = h;
        }
    }

    /// The R2010+ row cell styles of a table style, in their order.
    const ROW_NAMES: [&str; 3] = ["_TITLE", "_HEADER", "_DATA"];

    /// Whether a table style carries no cell style named `name` (cell style names ignore case).
    fn missing(s: &acadrust::objects::TableStyle, name: &str) -> bool {
        !s.modern_overrides.iter().any(|(_, o)| o.name.eq_ignore_ascii_case(name))
    }

    /// Whether a table style gets row cell styles: it lacks some and they all fit. The DWG reader
    /// keeps only 64 cell styles per table style, so a style with no room for every missing row gets
    /// none (nothing added, nothing dropped; the rows it has still get their margins, see
    /// [`table_style_row_margins`]) and the drawing still converts.
    fn gets_rows(s: &acadrust::objects::TableStyle) -> bool {
        let missing_rows = ROW_NAMES.iter().filter(|n| missing(s, n)).count();
        missing_rows > 0 && s.modern_overrides.len().saturating_add(missing_rows) <= 64
    }

    /// The spacing between cells of the base cell style the DWG writer builds for a table style
    /// that has none of its own (`modern_style` `None`): the fallback when the style has no base.
    const ROW_SPACING: f64 = 0.18;

    /// The margins and spacing of a table style's cell styles: vertical, horizontal, bottom and
    /// right margin, horizontal and vertical spacing.
    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Margins {
        vertical: f64,
        horizontal: f64,
        bottom: f64,
        right: f64,
        horizontal_spacing: f64,
        vertical_spacing: f64,
    }

    /// What the DWG writer's own default base cell style carries for the style: its margins, and
    /// [`ROW_SPACING`]. Rows added to a style whose base carries no margins get these.
    fn default_base(s: &acadrust::objects::TableStyle) -> Margins {
        Margins {
            vertical: s.vertical_margin,
            horizontal: s.horizontal_margin,
            bottom: s.vertical_margin,
            right: s.horizontal_margin,
            horizontal_spacing: ROW_SPACING,
            vertical_spacing: ROW_SPACING,
        }
    }

    /// The margins and spacing of the base cell style the writer actually emits for the style, if
    /// that carries any: the style's own `modern_style` when it has cell style data with margin
    /// overrides (the writer writes nothing past the data flags otherwise, as after reading a DWG
    /// whose base has none), or the writer's default base ([`default_base`]) when it has none.
    /// `None` when the base it emits has no margins: there is nothing to copy to a row then.
    fn base_margins(s: &acadrust::objects::TableStyle) -> Option<Margins> {
        let Some(m) = &s.modern_style else { return Some(default_base(s)) };
        let c = &m.cell_style;
        (c.data_flags != 0 && c.margin_override_flags != 0).then_some(Margins {
            vertical: c.vertical_margin,
            horizontal: c.horizontal_margin,
            bottom: c.bottom_margin,
            right: c.right_margin,
            horizontal_spacing: c.horizontal_spacing,
            vertical_spacing: c.vertical_spacing,
        })
    }

    /// The cell styles of the table style a built-in row name stands for: every one spelled
    /// exactly so (the DWG reader applies each in turn, so the last decides), else the first one
    /// spelled in another case (cell style names ignore case; the reader only takes the exact
    /// spelling for the row).
    fn row_indices(s: &acadrust::objects::TableStyle, name: &str) -> Vec<usize> {
        let at = |exact: bool| -> Vec<usize> {
            let same = |n: &str| if exact { n == name } else { n.eq_ignore_ascii_case(name) };
            s.modern_overrides.iter().enumerate().filter(|(_, (_, o))| same(&o.name)).map(|(i, _)| i).collect()
        };
        let exact = at(true);
        if exact.is_empty() { at(false).into_iter().take(1).collect() } else { exact }
    }

    /// Whether a row cell style needs no margins of its own: it carries margin overrides, judged as
    /// the DWG writer and reader judge them (any nonzero `margin_override_flags`), or has no cell
    /// style data at all (`data_flags` 0: the writer leaves everything past the flag out, so the
    /// row sets nothing and the base cell style, which carries the style's margins, applies).
    fn has_margins(c: &acadrust::objects::TableCellStyleData) -> bool {
        c.data_flags == 0 || c.margin_override_flags != 0
    }

    /// Whether any of the three built-in rows a table style carries needs work: the row is not
    /// spelled as the DWG reader knows it (`_title`, which it would take for a custom cell style,
    /// not the title row), or it has no margins ([`has_margins`]; the writer then reads the style's
    /// margins as 0.06) and the style's base has margins to give it ([`base_margins`]). Every row
    /// of a name is looked at, not only the first.
    fn rows_need_work(s: &acadrust::objects::TableStyle) -> bool {
        let fillable = base_margins(s).is_some();
        ROW_NAMES.iter().any(|n| {
            row_indices(s, n)
                .into_iter()
                .filter_map(|i| s.modern_overrides.get(i))
                .any(|(_, o)| o.name != *n || (fillable && !has_margins(&o.cell_style)))
        })
    }

    /// The lowest cell style id from 101 up to `max` that nothing in `held` holds; `None` when
    /// they are all held.
    fn free_id(held: &std::collections::HashSet<i32>, max: i32) -> Option<i32> {
        (101..=max).find(|n| !held.contains(n))
    }

    /// Table styles' R2010+ row cell styles (`_TITLE`, `_HEADER`, `_DATA`) with the style's cell
    /// margins (#2920). Without row cell styles of its own (as after reading a DXF), acadrust
    /// 0.6.6's DWG writer builds them with no margin override, and the reference app then reads
    /// the style's margins as 0.06 where the drawing has another value. They are built here the
    /// way that writer builds them, with the margins the writer gives the base `Table` cell
    /// style. Only missing rows are added, so every style ends with all three (when they fit): a
    /// row a style carries already keeps its values, except that one with no margin overrides
    /// gets the margins and spacing of the base cell style the writer emits (the style's own
    /// `modern_style` when it carries margins, else the writer's default base; none when its base
    /// has none, and then nothing is copied), and one spelled `_title` takes
    /// the reader's spelling `_TITLE` only when the style has no exact `_TITLE` (with one, `_title`
    /// is left as it is); a row whose id another cell style holds gets a free one.
    ///
    /// Versions before 2010 return at once, as does a drawing none of whose styles is missing a
    /// row or has a row that needs work (see above): it is left exactly as it is. Otherwise the
    /// one thing changed besides the rows is the
    /// handle of a text style that an added row names and that was read without one (R12,
    /// HANDLING 0): it is numbered here, as the writer would number it later, so the row finds
    /// its style as it would there rather than falling to Standard. Other table entries without
    /// a handle are left for the writer, so the drawing's handle numbering stays the writer's
    /// own. A style with no room for all its missing rows (64 cell styles at most) gets none, and
    /// is otherwise changed only as above. An `Err` means a style has no free cell style id (not
    /// possible short of two billion cell styles).
    fn table_style_row_margins(doc: &mut acadrust::CadDocument) -> Result<(), String> {
        table_style_row_margins_up_to(doc, i32::MAX)
    }

    /// [`table_style_row_margins`] with cell style ids numbered up to `max_id` at most.
    fn table_style_row_margins_up_to(doc: &mut acadrust::CadDocument, max_id: i32) -> Result<(), String> {
        use acadrust::objects::{
            NamedTableCellStyle, ObjectType, RowCellStyle, TableCellBorder, TableCellStyleData, TableContentFormat, TableGridFormat,
        };
        use acadrust::types::{Color, Handle};
        if doc.version < acadrust::DxfVersion::AC1024 {
            return Ok(());
        }
        // The text styles the added rows name that have no handle: the writer gives them one
        // before it looks rows up, so they get it here, and nothing else is numbered.
        let mut unnumbered: Vec<String> = Vec::new();
        for o in doc.objects.values() {
            let ObjectType::TableStyle(s) = o else { continue };
            if !gets_rows(s) {
                continue;
            }
            let rows = [&s.title_row_style, &s.header_row_style, &s.data_row_style];
            for (name, row) in ROW_NAMES.iter().zip(rows) {
                if !missing(s, name) {
                    continue;
                }
                let by_handle = row.text_style_handle.is_some_and(|h| !h.is_null() && doc.text_styles.iter().any(|ts| ts.handle == h));
                if !by_handle && doc.text_styles.get(&row.text_style_name).is_some_and(|ts| ts.handle.is_null()) {
                    unnumbered.push(row.text_style_name.clone());
                }
            }
        }
        for name in unnumbered {
            if doc.text_styles.get(&name).is_some_and(|ts| ts.handle.is_null()) {
                let handle = doc.allocate_handle();
                if let Some(ts) = doc.text_styles.get_mut(&name) {
                    ts.handle = handle;
                }
            }
        }
        // A row's text style as the writer finds it: its handle when it is a text style's, else
        // its name's; a null handle is left for the writer, which gives such a row Standard.
        let text_styles = &doc.text_styles;
        let handles: std::collections::HashSet<Handle> = text_styles.iter().map(|ts| ts.handle).filter(|h| !h.is_null()).collect();
        let text_style = |row: &RowCellStyle| {
            row.text_style_handle
                .filter(|h| handles.contains(h))
                .or_else(|| text_styles.get(&row.text_style_name).map(|ts| ts.handle))
                .unwrap_or(Handle::NULL)
        };
        for o in doc.objects.values_mut() {
            let ObjectType::TableStyle(s) = o else { continue };
            let adds_rows = gets_rows(s);
            if !adds_rows && !rows_need_work(s) {
                continue;
            }
            let base = base_margins(s);
            // Added rows get the base's margins, or when it has none the default base's ones.
            let m = base.unwrap_or_else(|| default_base(s));
            // The rows the style carries already. A built-in row spelled in another case (and
            // with no exact spelling in the style) takes the DWG reader's spelling, keeping its id
            // and formatting, so the reader takes it for the row. One with no margin overrides gets
            // the base's margins and spacing (nothing when the base the writer emits has none); an
            // override it has, in any of its flags, is its own and stays. When the style holds the exact spelling too, only that
            // row is the row (all of them, if it holds it more than once): the other spelling is
            // left as it is.
            for name in ROW_NAMES {
                for i in row_indices(s, name) {
                    let Some((_, o)) = s.modern_overrides.get_mut(i) else { continue };
                    o.name = name.to_string();
                    let c = &mut o.cell_style;
                    if let Some(b) = base.filter(|_| !has_margins(c)) {
                        c.margin_override_flags |= 1;
                        (c.vertical_margin, c.bottom_margin) = (b.vertical, b.bottom);
                        (c.horizontal_margin, c.right_margin) = (b.horizontal, b.right);
                        (c.horizontal_spacing, c.vertical_spacing) = (b.horizontal_spacing, b.vertical_spacing);
                    }
                }
            }
            if !adds_rows {
                continue;
            }
            let row_style = |row: &RowCellStyle, id: i32, style_type: i32, name: &str, merge_flags: i32| {
                // R2010+ edge order; the grid flag is set for a hidden edge, the reverse of the
                // row border's `is_invisible`.
                let borders = [
                    (1, &row.top_border),
                    (2, &row.horizontal_inside_border),
                    (4, &row.bottom_border),
                    (8, &row.left_border),
                    (16, &row.vertical_inside_border),
                    (32, &row.right_border),
                ]
                .into_iter()
                .map(|(index_mask, border)| TableGridFormat {
                    index_mask,
                    border: TableCellBorder { is_invisible: !border.is_invisible, ..border.clone() },
                    line_type: Handle::NULL,
                })
                .collect();
                NamedTableCellStyle {
                    cell_style: TableCellStyleData {
                        style_type: 5,
                        data_flags: 1,
                        merge_flags,
                        background_color: if row.fill_enabled { row.fill_color } else { Color::None },
                        content_layout: 1,
                        content_format: TableContentFormat {
                            value_data_type: row.data_type,
                            value_unit_type: row.unit_type,
                            value_format_string: row.format_string.clone(),
                            block_scale: 1.0,
                            cell_alignment: row.alignment as i32,
                            content_color: row.text_color,
                            text_style: text_style(row),
                            text_height: row.text_height,
                            ..TableContentFormat::default()
                        },
                        margin_override_flags: 1,
                        vertical_margin: m.vertical,
                        horizontal_margin: m.horizontal,
                        bottom_margin: m.bottom,
                        right_margin: m.right,
                        horizontal_spacing: m.horizontal_spacing,
                        vertical_spacing: m.vertical_spacing,
                        borders,
                        ..TableCellStyleData::default()
                    },
                    id,
                    style_type,
                    name: name.to_string(),
                }
            };
            // Only the rows the style doesn't already carry (a DXF's CELLSTYLEMAP may hold some of
            // them); the ones it has are dealt with above. A row's id held already by another cell
            // style (as key or id) gives the row a free id instead, so no two styles share one. An
            // added row goes right after the last row that comes before it (or first), so the rows
            // keep _TITLE, _HEADER, _DATA order.
            let rank = |name: &str| ROW_NAMES.iter().position(|r| r.eq_ignore_ascii_case(name)).unwrap_or(ROW_NAMES.len());
            let rows = [(1, 1, 0x8000, s.title_row_style.clone()), (2, 1, 0, s.header_row_style.clone()), (3, 2, 0, s.data_row_style.clone())];
            // A set of the numbers held, kept up to date as rows go in, keeps the search linear.
            let mut held: std::collections::HashSet<i32> = s.modern_overrides.iter().flat_map(|(k, o)| [*k, o.id]).collect();
            for (name, (id, style_type, merge_flags, row)) in ROW_NAMES.iter().zip(rows) {
                if !missing(s, name) {
                    continue;
                }
                let id = if held.contains(&id) {
                    free_id(&held, max_id).ok_or_else(|| format!("table style {}: no free cell style id for {name}", s.name))?
                } else {
                    id
                };
                let at = s.modern_overrides.iter().rposition(|(_, o)| rank(&o.name) < rank(name)).map_or(0, |j| j + 1);
                let row = row_style(&row, id, style_type, name, merge_flags);
                held.insert(id);
                s.modern_overrides.insert(at, (id, row));
            }
        }
        Ok(())
    }

    /// Table style rows' text style handles from their names, else Standard. acadrust 0.6.6
    /// writes a pre-R2010 row without a handle as null, which ZWCAD's AUDIT reports (#2871).
    pub(super) fn table_style_text_styles(doc: &mut acadrust::CadDocument) {
        // Names uppercased as acadrust's tables key them; the first style of a name wins.
        let handles: std::collections::HashSet<_> = doc.text_styles.iter().map(|ts| ts.handle).collect();
        let mut by_name = std::collections::HashMap::new();
        for ts in doc.text_styles.iter() {
            by_name.entry(ts.name.to_uppercase()).or_insert(ts.handle);
        }
        let standard = by_name.get("STANDARD").copied();
        for o in doc.objects.values_mut() {
            let acadrust::objects::ObjectType::TableStyle(s) = o else { continue };
            for row in [&mut s.data_row_style, &mut s.header_row_style, &mut s.title_row_style] {
                if row.text_style_handle.is_some_and(|h| handles.contains(&h)) {
                    continue;
                }
                row.text_style_handle = by_name.get(&row.text_style_name.to_uppercase()).copied().or(standard);
            }
        }
    }

    /// The DXF names of an ASCII DXF's CLASS records, in CLASSES order: a proxy's class number
    /// (group 91) is 500 plus its class's place here (DXF Reference, ACAD_PROXY_OBJECT). Empty for
    /// one without a CLASSES section. `None` for a binary DXF, whose classes this doesn't read:
    /// CADCraft's own bridge DXF is always ASCII, and only a binary DXF given to the public
    /// conversion functions comes here.
    pub(super) fn dxf_class_names(dxf: &[u8]) -> Option<Vec<String>> {
        let pairs = super::proxy_transport::text_pairs(dxf)?;
        let mut names = Vec::new();
        let (mut section, mut in_classes, mut in_class) = (false, false, false);
        for pair in pairs {
            let (code, value) = pair?;
            match (code, value.as_str()) {
                (0, "ENDSEC") if in_classes => break,
                (0, "SECTION") => section = true,
                (2, name) if section => {
                    in_classes = name == "CLASSES";
                    section = false;
                }
                (0, kind) if in_classes => {
                    in_class = kind == "CLASS";
                    // Even an unnamed record keeps its place in the source class table.
                    if in_class {
                        names.push(String::new());
                    }
                }
                (1, value) if in_class => {
                    if let Some(last) = names.last_mut() {
                        *last = value.to_string();
                    }
                    in_class = false;
                }
                _ => section = false,
            }
        }
        Some(names)
    }

    /// Proxy objects' and entities' class numbers as the DWG numbers its classes. A DXF proxy
    /// names its class by its place in the DXF's CLASSES (`classes`, from 500), but acadrust's
    /// reader puts its own default classes first and numbers the DXF's after them, so the DXF
    /// number named another class in the DWG: a 2018 drawing's piping proxies became
    /// LARGE_RADIAL_DIMENSION and SECTIONOBJECT, and the ODA File Converter refused the file. A
    /// proxy whose number names no class of the DXF is left out: kept as it is, its number would
    /// name some other class of the DWG, for the same reason.
    ///
    /// Before 2013 (AC1027) acadrust writes only the classes it knows a pre-2013 DWG needs, and a
    /// proxy's class is not one of them: the proxy would name a missing class (the ODA refuses
    /// the file: "No ClassId") or, by its old number, some other class. Such a DWG leaves the
    /// proxies out instead, as it does other programs' data it can't write (`not_saved` reports
    /// the entities). So does a DXF whose classes are unknown (`classes` is `None`, a binary
    /// DXF): its proxies' numbers can't be mapped, and kept as they are they would name the
    /// wrong classes and the ODA would refuse the file. Returns the proxies left out, by DXF type, for
    /// what the DWG writer left out ([`super::Unwritten`]).
    fn proxy_classes(doc: &mut acadrust::CadDocument, classes: Option<&[String]>) -> super::Unwritten {
        let classes = match classes {
            Some(c) if doc.version >= acadrust::DxfVersion::AC1027 => c,
            _ => {
                let entities: Vec<acadrust::Handle> = doc
                    .entities()
                    .filter_map(|e| match e {
                        acadrust::entities::EntityType::Extended(x) if matches!(x.data, acadrust::entities::ExtendedEntityData::Proxy(_)) => {
                            Some(x.common.handle)
                        }
                        _ => None,
                    })
                    .collect();
                let objects: Vec<acadrust::Handle> =
                    doc.objects.iter().filter_map(|(h, o)| matches!(o, acadrust::objects::ObjectType::ProxyObject(_)).then_some(*h)).collect();
                for h in &entities {
                    doc.remove_entity(*h);
                }
                for h in &objects {
                    doc.objects.remove(h);
                }
                return left_out(objects.len(), entities.len());
            }
        };
        // Name matching cannot choose between different source classes with the same name.
        // Count those proxies as unwritten rather than silently changing their class identity.
        let mut unique = std::collections::HashMap::new();
        for name in classes {
            unique.entry(name.to_uppercase()).and_modify(|value| *value = false).or_insert(true);
        }
        let number = |id: i32| -> Option<i32> {
            let name = classes.get(usize::try_from(id.checked_sub(500)?).ok()?)?;
            if unique.get(&name.to_uppercase()) != Some(&true) {
                return None;
            }
            doc.classes.get_by_name(name).map(|c| i32::from(c.class_number))
        };
        let objects: Vec<(acadrust::Handle, Option<i32>)> = doc
            .objects
            .iter()
            .filter_map(|(h, o)| match o {
                acadrust::objects::ObjectType::ProxyObject(p) => Some((*h, number(p.class_id))),
                _ => None,
            })
            .collect();
        let entities: Vec<(acadrust::Handle, Option<i32>)> = doc
            .entities()
            .filter_map(|e| match e {
                acadrust::entities::EntityType::Extended(x) => match &x.data {
                    acadrust::entities::ExtendedEntityData::Proxy(p) => Some((x.common.handle, number(p.class_id))),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        let unmapped = |list: &[(acadrust::Handle, Option<i32>)]| list.iter().filter(|(_, n)| n.is_none()).map(|(h, _)| *h).collect::<Vec<_>>();
        let (gone_objects, gone_entities) = (unmapped(&objects), unmapped(&entities));
        for h in &gone_objects {
            doc.objects.remove(h);
        }
        for h in &gone_entities {
            doc.remove_entity(*h);
        }
        let objects = objects.into_iter().filter_map(|(h, n)| Some((h, n?)));
        let entities = entities.into_iter().filter_map(|(h, n)| Some((h, n?)));
        for (h, n) in objects {
            if let Some(acadrust::objects::ObjectType::ProxyObject(p)) = doc.objects.get_mut(&h) {
                p.class_id = n;
            }
        }
        let entities: std::collections::HashMap<acadrust::Handle, i32> = entities.into_iter().collect();
        for e in doc.entities_mut() {
            if let acadrust::entities::EntityType::Extended(x) = e {
                let Some(n) = entities.get(&x.common.handle).copied() else { continue };
                if let acadrust::entities::ExtendedEntityData::Proxy(p) = &mut x.data {
                    p.class_id = n;
                }
            }
        }
        left_out(gone_objects.len(), gone_entities.len())
    }

    /// Proxy objects and entities left out of the DWG, by their DXF types.
    fn left_out(objects: usize, entities: usize) -> super::Unwritten {
        [("ACAD_PROXY_OBJECT", objects), ("ACAD_PROXY_ENTITY", entities)]
            .into_iter()
            .filter(|(_, n)| *n > 0)
            .map(|(t, n)| (t.to_string(), n))
            .collect()
    }

    /// The current layer (`$CLAYER`) by its name, the same way as [`current_dimstyle`]: a DWG
    /// stores the handle of the layer, and the one read with the DXF needn't be the layer's in
    /// the document, so the drawing reopened with layer "0" current (#2252).
    fn current_layer(doc: &mut acadrust::CadDocument) {
        let name = doc.header.current_layer_name.clone();
        // The table's own lookup compares Unicode case-insensitively ("Survey_Ä" = "Survey_ä").
        if let Some(layer) = doc.layers.get(&name) {
            doc.header.current_layer_handle = layer.handle;
        }
    }

    /// `kept`: the version the DXF's carried-over groups were read from ([`dxf_to_dwg_kept_as`]).
    fn convert(
        dxf: &[u8],
        version: Option<acadrust::DxfVersion>,
        kept: Option<acadrust::DxfVersion>,
        options: LimitOptions,
    ) -> Result<(Vec<u8>, super::Unwritten), String> {
        let limits = options.limits();
        // Reject a pathologically large DXF before handing it to the third-party decoder, which
        // allocates tables and section buffers from the input's declared sizes and cannot be
        // interrupted once it starts (CWE-789). This bounds the large-input variant; the decoder
        // runs inside `catch_unwind` so a decode failure is reported rather than crashing.
        let too_large = |size: usize, as_what: &str| {
            let refusal = format!(
                "DXF: the input is {}{as_what}, larger than the {} accepted for DWG conversion",
                mb(size as u64),
                mb(limits.max_dxf_bytes as u64)
            );
            match memory_note(options, Work::Save) {
                Some(note) => format!("{refusal}; {note}"),
                None => refusal,
            }
        };
        if dxf.len() > limits.max_dxf_bytes {
            return Err(too_large(dxf.len(), ""));
        }
        let older = header_value(dxf, b"$ACADVER")
            .and_then(|(_, v)| std::str::from_utf8(v).ok())
            .is_some_and(|v| acadrust::DxfVersion::from_version_string(v) < acadrust::DxfVersion::AC1021);
        // Decoding a code page to UTF-8 can grow the text, so the limit applies again.
        let (data, legacy) = match kept.and_then(|k| declare_version(dxf, k).map(|d| (k, d))) {
            Some((_, d)) if d.len() > limits.max_dxf_bytes => {
                return Err(too_large(d.len(), " as UTF-8"));
            }
            // Read as 2007 or later, the DXF's own fields lose their formats: restored after.
            Some((k, d)) => (d, k >= acadrust::DxfVersion::AC1021),
            None => (dxf.to_vec(), false),
        };
        // Before the scans below, which collect what they find.
        refuse_exhausted_handles(&data, options.max_tags())?;
        // An older DXF read as 2007 or later: its escapes, decoded by the scans below, are text to
        // acadrust (0.6.9) in a UTF-8 DXF, so its reader gets them decoded.
        let escapes = legacy && older;
        let (classes, source, legacy, numbers) = guarded(AssertUnwindSafe(|| {
            let legacy = if legacy { legacy_field_formats(&data) } else { Vec::new() };
            let numbers = super::proxy_transport::file_class_numbers(&data);
            (dxf_class_names(&data), super::proxy_transport::source_classes(&data), legacy, numbers)
        }))
        .map_err(|_| "the DXF proxy class conversion failed".to_string())?;
        let decoded = if escapes { std::str::from_utf8(&data).ok().and_then(decode_escapes) } else { None };
        let data = match decoded.map(String::into_bytes) {
            Some(decoded) => {
                // A group code spelled with an escape ends the check above early, and the reader
                // gets it decoded, so what the reader gets is checked too.
                refuse_exhausted_handles(&decoded, options.max_tags())?;
                decoded
            }
            None => data,
        };
        let mut doc = std::panic::catch_unwind(move || acadrust::DxfReader::from_reader(Cursor::new(data)).and_then(acadrust::DxfReader::read))
            .map_err(|_| "the DXF→DWG conversion failed".to_string())?
            .map_err(|e| format!("DXF: {e}"))?;
        let read_version = doc.version;
        // The reader gives handles too (to records without group 5, and one past the largest), and
        // wraps without checking in a release build, so a count at or below the largest handle
        // it kept means it wrapped during the read.
        if doc.next_handle() <= highest_kept_handle(&doc) {
            return Err(HANDLES_EXHAUSTED.to_string());
        }
        match version {
            Some(v) => doc.version = v,
            // Without a version asked for, write at least AutoCAD 2004 (AC1018) DWG: R2000 DWG
            // has no true colours, transparency, table styles or gradients. The DXF stays R2000;
            // only the DWG is newer.
            None if doc.version < MIN_DWG_VERSION => doc.version = MIN_DWG_VERSION,
            None => {}
        }
        let fixed_styles = guarded(AssertUnwindSafe(|| fixed_visualstyles(dxf, &doc)))
            .map_err(|()| "the DXF visual style inspection failed on this file".to_string())??;
        // The fix-ups run on the third-party reader's document, so a panic in one is an error, not a crash.
        let mut margin_error: Option<String> = None;
        let unwritten = guarded(AssertUnwindSafe(|| {
            super::fail_in_test("convert");
            super::proxy_transport::keep_file_class_numbers(&mut doc, &numbers);
            // From 2013 the DWG takes the source classes as they are, duplicates and metadata
            // included; otherwise (before 2013, a binary DXF, classes that can't be written back)
            // proxies are matched to classes by name or left out.
            let restored = match source {
                Some(source) if doc.version >= acadrust::DxfVersion::AC1027 => super::proxy_transport::restore_classes(&mut doc, source),
                _ => None,
            };
            let proxies = match restored {
                Some((objects, entities)) => left_out(objects, entities),
                None => proxy_classes(&mut doc, classes.as_deref()),
            };
            other_layout_owners(&mut doc);
            table_style_rows(&mut doc, true);
            field_formats(&mut doc, &legacy);
            margin_error = table_style_row_margins(&mut doc).err();
            mleader_style_versions(&mut doc);
            table_style_xdata_from_dxf(&mut doc, older || read_version < acadrust::DxfVersion::AC1021)?;
            dimension_flags(&mut doc);
            heavy_polylines(&mut doc);
            let mut unwritten = drop_unwritable(&mut doc, &fixed_styles);
            for (kind, n) in proxies {
                let total = unwritten.entry(kind).or_insert(0);
                *total = total.saturating_add(n);
            }
            current_dimstyle(&mut doc);
            add_variable_dictionary(&mut doc);
            current_text_style(&mut doc);
            table_style_text_styles(&mut doc);
            current_layer(&mut doc);
            Ok::<_, String>(unwritten)
        }))
        .map_err(|()| "the DXF to DWG conversion failed on this file".to_string())??;
        if let Some(e) = margin_error {
            return Err(e);
        }
        // acadrust's allocator adds one per record without checking, so a fix-up that runs out of
        // handles wraps it back towards zero in a release build and the writer renumbers records
        // that clash (cadcraft#4018). A count at or below the largest handle it kept means that
        // happened.
        if doc.next_handle() <= highest_kept_handle(&doc) {
            return Err(HANDLES_EXHAUSTED.to_string());
        }
        let dwg = std::panic::catch_unwind(AssertUnwindSafe(|| acadrust::DwgWriter::write_to_vec(&doc)))
            .map_err(|_| "the DWG writer failed on this drawing".to_string())?
            .map_err(|e| format!("DWG write: {e}"))?;
        Ok((dwg, unwritten))
    }

    /// Handles kept free below `u64::MAX` for the records the reader and the fix-ups add. It is
    /// the room CADCraft's own DXF writer reserves above its handle seed for generated records.
    pub(super) const HANDLE_HEADROOM: u64 = 0x1000;

    const HANDLES_EXHAUSTED: &str =
        "DWG: this drawing's object handles are too close to the largest possible handle to add the records a DWG needs; save as DXF";

    /// Refuses a DXF whose record handles (groups 5 and 105) leave less than [`HANDLE_HEADROOM`]
    /// below `u64::MAX`. acadrust's reader sets its allocator one above the largest handle without
    /// checking: at the top of the range that wraps to zero in a release build and the DWG
    /// writer renumbers the records that clash, so the save would succeed with changed handles
    /// (cadcraft#4018). A DXF the scan can't parse is left to the reader to report, but one with
    /// more than `max_tags` group codes is refused, because its handles are not all checked.
    ///
    /// The header's `$HANDSEED` counts toward the headroom like a record handle.
    fn refuse_exhausted_handles(dxf: &[u8], max_tags: usize) -> Result<(), String> {
        let mut highest = 0u64;
        let mut seed = 0u64;
        let mut in_seed = false;
        let scanned = craft_dxf::visit_with_limit(dxf, max_tags, |tag| {
            if tag.code == 9 {
                in_seed = matches!(&tag.value, craft_dxf::Value::Str(name) if name.trim() == "$HANDSEED");
            } else if let (5 | 105, craft_dxf::Value::Str(hex)) = (tag.code, &tag.value)
                && let Ok(handle) = u64::from_str_radix(hex.trim(), 16)
            {
                if tag.code == 5 && in_seed {
                    seed = seed.max(handle);
                } else {
                    highest = highest.max(handle);
                }
                in_seed = false;
            }
        });
        match scanned {
            Err(e @ craft_dxf::DxfError::TooLarge { .. }) => Err(format!("DXF: {e}")),
            Ok(()) if highest.max(seed) > u64::MAX - HANDLE_HEADROOM => Err(HANDLES_EXHAUSTED.to_string()),
            _ => Ok(()),
        }
    }

    /// The highest handle among the records acadrust keeps at document level, which is what its
    /// allocator rises above (`synchronize_handle_allocator`). A handle that only appears in the
    /// file, such as a polyline's VERTEX or SEQEND or an INSERT's ATTRIB, is not counted by
    /// acadrust, so the allocator may be below it without having wrapped. The allocator must stay
    /// above this bound: a count at or below it means a wrap.
    fn highest_kept_handle(doc: &acadrust::CadDocument) -> u64 {
        use acadrust::tables::TableEntry;
        let mut highest = 0u64;
        let mut keep = |handle: acadrust::Handle| highest = highest.max(handle.value());
        macro_rules! table {
            ($table:expr) => {
                keep($table.handle());
                for entry in $table.iter() {
                    keep(entry.handle());
                }
            };
        }
        table!(doc.layers);
        table!(doc.line_types);
        table!(doc.text_styles);
        table!(doc.dim_styles);
        table!(doc.app_ids);
        table!(doc.views);
        table!(doc.vports);
        table!(doc.ucss);
        table!(doc.vx_table);
        table!(doc.block_records);
        for record in doc.block_records.iter() {
            keep(record.block_entity_handle);
            keep(record.block_end_handle);
            record.entity_handles.iter().for_each(|h| keep(*h));
        }
        doc.entities().for_each(|e| keep(e.common().handle));
        for (handle, object) in &doc.objects {
            keep(*handle);
            keep(object.intrinsic_handle());
        }
        highest
    }

    /// Before R14 (AC1014) a DWG has no LWPOLYLINE, so each one becomes the 2D POLYLINE those
    /// versions have, with the same handle, vertices, bulges, widths, elevation, thickness and
    /// extrusion, as craft-dxf writes it before R14 (`heavy` in `craft-dxf`'s `model/write.rs`).
    fn heavy_polylines(doc: &mut acadrust::CadDocument) {
        use acadrust::entities::{EntityType, Polyline2D, PolylineFlags, Vertex2D};
        if doc.version >= acadrust::DxfVersion::AC1014 {
            return;
        }
        for entity in doc.entities_mut() {
            let EntityType::LwPolyline(p) = entity else { continue };
            let plinegen = if p.plinegen { PolylineFlags::LINETYPE_CONTINUOUS.bits() } else { 0 };
            let flags = PolylineFlags::from_bits(u16::from(p.is_closed) | plinegen);
            let vertices = p
                .vertices
                .iter()
                .map(|v| {
                    let mut vertex = Vertex2D::new(acadrust::types::Vector3::new(v.location.x, v.location.y, p.elevation));
                    vertex.bulge = v.bulge;
                    vertex.start_width = v.start_width;
                    vertex.end_width = v.end_width;
                    vertex
                })
                .collect();
            let heavy = Polyline2D {
                common: p.common.clone(),
                flags,
                start_width: p.constant_width,
                end_width: p.constant_width,
                thickness: p.thickness,
                elevation: p.elevation,
                normal: p.normal,
                vertices,
                ..Polyline2D::new()
            };
            *entity = EntityType::Polyline2D(heavy);
        }
    }

    /// `AutoCAD`'s entry name for the drawing variables dictionary (the DXF Reference calls it the
    /// ACDBVARIABLEDICTIONARY; dictionary keys are case-insensitive).
    const VARIABLE_DICTIONARY: &str = "AcDbVariableDictionary";

    /// A style or scale name, or `default` when the drawing has none.
    fn name_or_default(name: &str, default: &str) -> String {
        let name = name.trim();
        if name.is_empty() { default.to_string() } else { name.to_string() }
    }

    /// A drawing variable's value as text, or `default` when the header holds a value the
    /// variable doesn't accept (a hostile file can put any integer in it).
    fn variable_value(value: i16, valid: &[i16], default: i16) -> String {
        if valid.contains(&value) { value.to_string() } else { default.to_string() }
    }

    /// Add the drawing variables dictionary `AutoCAD` always writes into the named object
    /// dictionary, with the variables it keeps there, when the drawing has none (#1813).
    /// Vectric Aspire 10.5 reads a 2004 (AC1018) DWG without it as empty ("No data was imported
    /// from the DXF / DWG file"), though it reads the same drawing as DXF — which has no such
    /// dictionary either, as CADCraft's and ezdxf's writers don't make one. ZWCAD 2025's AUDIT reports
    /// an AC1032 DWG without it as an error, so every version gets it. A dictionary the drawing
    /// does have keeps its own entries and values. An empty one counts as none: acadrust (0.6.9)
    /// gives every document it starts, a DXF's included, an empty dictionary.
    fn add_variable_dictionary(doc: &mut acadrust::CadDocument) {
        use acadrust::objects::ObjectType;
        let Some(ObjectType::Dictionary(root)) = doc.objects.get(&doc.header.named_objects_dict_handle) else { return };
        if let Some(handle) = root.get(VARIABLE_DICTIONARY)
            && !matches!(doc.objects.get(&handle), Some(ObjectType::Dictionary(d)) if d.entries.is_empty())
        {
            return;
        }
        // The variables AutoCAD writes for a drawing with default styles and a 1:1 annotation
        // scale. DIMASSOC and HIDETEXT keep the drawing's own header values; LAYEREVAL and
        // LAYERNOTIFY have no DXF header variable.
        let variables = [
            ("CMLEADERSTYLE", name_or_default(&doc.header.current_mleader_style_name, "Standard")),
            ("CTABLESTYLE", name_or_default(&doc.header.current_table_style_name, "Standard")),
            ("CANNOSCALE", name_or_default(&doc.header.current_annotation_scale, "1:1")),
            ("DIMASSOC", variable_value(doc.header.dimension_associativity, &[0, 1, 2], 2)),
            ("HIDETEXT", variable_value(doc.header.hide_text, &[0, 1], 1)),
            ("LAYEREVAL", "0".to_string()),
            ("LAYERNOTIFY", "0".to_string()),
        ];
        // Makes the dictionary when there is none and adds each variable to it.
        for (name, value) in variables {
            doc.set_drawing_variable(name, &value);
        }
    }

    /// Entities of a layout other than the one in `*Paper_Space` are written owned by their block
    /// (entity mode 0, with its handle). acadrust writes every paper-space entity with mode 1,
    /// "paper space", which `AutoCAD` reads as the `*Paper_Space` block's: everything drawn on a
    /// second layout landed on the first one, and the second stayed empty (#1057).
    fn other_layout_owners(doc: &mut acadrust::CadDocument) {
        let others: std::collections::HashSet<acadrust::Handle> = doc
            .block_records
            .iter()
            .filter(|br| {
                let n = br.name.to_ascii_uppercase();
                n.len() > 12 && n.starts_with("*PAPER_SPACE") && n[12..].bytes().all(|b| b.is_ascii_digit())
            })
            .map(|br| br.handle)
            .collect();
        if others.is_empty() {
            return;
        }
        for e in doc.entities_mut() {
            let c = e.common_mut();
            if others.contains(&c.owner_handle) {
                c.entity_mode = Some(0);
            }
        }
    }

    #[cfg(test)]
    mod purge_preventer_tests {
        use acadrust::objects::{BlockRepresentationData, DynamicBlockData, DynamicBlockObject, ObjectType};
        use acadrust::{CadDocument, DxfVersion};

        const NAME: &str = "ACDB_DYNAMICBLOCKPURGEPREVENTER_VERSION";

        /// acadrust's DXF of `doc`, as an acadrust that leaves the purge preventer's record out writes
        /// it: acadrust 0.6.9 writes the record itself, so it is cut out here, and these tests hold for
        /// either version of the writer.
        fn dxf_without_preventer(doc: &CadDocument) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
            let mut dxf = Vec::new();
            acadrust::DxfWriter::new(doc).write_to_writer(&mut dxf)?;
            let head = format!("  0\r\n{NAME}\r\n");
            let Some(start) = dxf.windows(head.len()).position(|w| w == head.as_bytes()) else { return Ok(dxf) };
            let from = start + head.len();
            let end = dxf[from..].windows(5).position(|w| w == b"  0\r\n").map_or(dxf.len(), |n| from + n);
            let record = String::from_utf8_lossy(&dxf[start..end]).into_owned();
            dxf.drain(start..end);
            // Its dictionary entries (`3` key, `360` handle) go too, as acadrust 0.6.6 leaves them out.
            let handle = record.split("\r\n").skip_while(|l| l.trim() != "5").nth(1).ok_or("the record's handle")?.to_string();
            let mut text = String::from_utf8(dxf)?;
            let tail = format!("360\r\n{handle}\r\n");
            while let Some(at) = text.find(&tail) {
                let key_start = text[..at].trim_end_matches("\r\n").rfind("\r\n").ok_or("the entry's key")? + 2;
                let group = text[..key_start - 2].rfind("\r\n").map_or(0, |n| n + 2);
                text.replace_range(group..at + tail.len(), "");
            }
            Ok(text.into_bytes())
        }

        /// A document whose model space extension dictionary holds a purge preventer named `name`,
        /// and its DXF without the preventer's record.
        fn source(name: &str) -> Result<(CadDocument, Vec<u8>), Box<dyn std::error::Error>> {
            let mut doc = CadDocument::with_version(DxfVersion::AC1032);
            let ms = doc.block_records.get("*Model_Space").ok_or("model space")?.handle;
            let xd = doc.ensure_extension_dictionary(ms);
            let h = doc.allocate_handle();
            let mut p = DynamicBlockObject::new(name, "AcDbDynamicBlockPurgePreventer");
            p.handle = h;
            p.owner = xd;
            p.reactors = vec![xd];
            p.data = DynamicBlockData::Representation(BlockRepresentationData { flags: 1, block: ms });
            doc.objects.insert(h, ObjectType::DynamicBlock(p));
            let Some(ObjectType::Dictionary(d)) = doc.objects.get_mut(&xd) else { return Err("extension dictionary".into()) };
            d.entries.push(("AcDbDynamicBlockRoundTripPurgePreventer".into(), h));
            let dxf = dxf_without_preventer(&doc)?;
            Ok((doc, dxf))
        }

        /// How many times `pat` occurs in `dxf`.
        fn count(dxf: &[u8], pat: &str) -> usize {
            dxf.windows(pat.len()).filter(|w| *w == pat.as_bytes()).count()
        }

        /// A preventer goes back into the DXF once; a second pass leaves the text alone.
        #[test]
        fn a_preventer_goes_back_once() -> Result<(), Box<dyn std::error::Error>> {
            let (doc, dxf) = source(NAME)?;
            assert_eq!(count(&dxf, &format!("  0\r\n{NAME}\r\n")), 0, "the record is out");
            let once = super::add_purge_preventers(dxf, &doc, usize::MAX);
            assert_eq!(count(&once, &format!("  0\r\n{NAME}\r\n")), 1);
            assert_eq!(count(&once, "AcDbDynamicBlockRoundTripPurgePreventer"), 1);
            // Already there: left alone.
            let twice = super::add_purge_preventers(once.clone(), &doc, usize::MAX);
            assert_eq!(twice, once);
            Ok(())
        }

        /// A DXF that has the record already (acadrust 0.6.9 writes it) keeps it once.
        #[test]
        fn a_record_acadrust_wrote_is_not_added_again() -> Result<(), Box<dyn std::error::Error>> {
            let (doc, _) = source(NAME)?;
            let mut dxf = Vec::new();
            acadrust::DxfWriter::new(&doc).write_to_writer(&mut dxf)?;
            let out = super::add_purge_preventers(dxf, &doc, usize::MAX);
            assert_eq!(count(&out, &format!("  0\r\n{NAME}\r\n")), 1);
            Ok(())
        }

        /// A layer named OBJECTS (its group 2 comes before the OBJECTS section's) doesn't take the
        /// restored records: they go into the OBJECTS section.
        #[test]
        fn a_layer_named_objects_is_not_the_objects_section() -> Result<(), Box<dyn std::error::Error>> {
            let (mut doc, _) = source(NAME)?;
            doc.layers.add(acadrust::tables::Layer::new("OBJECTS"))?;
            let dxf = dxf_without_preventer(&doc)?;
            let out = super::add_purge_preventers(dxf, &doc, usize::MAX);
            let text = String::from_utf8_lossy(&out);
            let section = text.find("  0\r\nSECTION\r\n  2\r\nOBJECTS\r\n").ok_or("OBJECTS section")?;
            let record = text.find(&format!("  0\r\n{NAME}\r\n")).ok_or("restored record")?;
            let end = text[section..].find("  0\r\nENDSEC\r\n").ok_or("end of the OBJECTS section")? + section;
            assert!(section < record && record < end, "the record is inside the OBJECTS section");
            let entry = text.find("  3\r\nAcDbDynamicBlockRoundTripPurgePreventer\r\n360\r\n").ok_or("dictionary entry")?;
            assert!(section < entry && entry < record, "the entry is in a dictionary, ahead of the new record");
            Ok(())
        }

        /// A dictionary that carries xdata gets its entry before the xdata (the 1001 groups come
        /// last in a record) and the preventer's record in the section (review on #4974).
        #[test]
        fn a_dictionary_with_xdata_gets_its_entry_before_the_xdata() -> Result<(), Box<dyn std::error::Error>> {
            let (doc, dxf) = source(NAME)?;
            let text = String::from_utf8(dxf)?;
            // Mark the model space's extension dictionary as carrying xdata, after its entries.
            let xd = doc.block_records.get("*Model_Space").and_then(|b| doc.extension_dictionary_handle(b.handle)).ok_or("extension dictionary")?;
            let head = format!("  0\r\nDICTIONARY\r\n  5\r\n{:X}\r\n", xd.value());
            let start = text.find(&head).ok_or("the dictionary")?;
            let end = text[start + head.len()..].find("  0\r\n").ok_or("its end")? + start + head.len();
            let marked = format!("{}1001\r\nCADCRAFT\r\n1000\r\nx\r\n{}", &text[..end], &text[end..]);
            let out = String::from_utf8(super::add_purge_preventers(marked.into_bytes(), &doc, usize::MAX))?;
            let entry = out.find("  3\r\nAcDbDynamicBlockRoundTripPurgePreventer\r\n360\r\n").ok_or("the entry is restored")?;
            let xdata = out[start..].find("1001\r\nCADCRAFT").ok_or("the xdata")? + start;
            assert!(start < entry && entry < xdata, "the entry comes before the dictionary's xdata");
            assert_eq!(out.matches(&format!("  0\r\n{NAME}\r\n")).count(), 1);
            Ok(())
        }

        /// Two keys naming one preventer restore it once; a smaller preventer after one that is
        /// too big for the limit still goes back (review on #4974).
        #[test]
        fn one_preventer_is_restored_once_under_two_keys() -> Result<(), Box<dyn std::error::Error>> {
            let (mut doc, _) = source(NAME)?;
            let ms = doc.block_records.get("*Model_Space").and_then(|b| doc.extension_dictionary_handle(b.handle)).ok_or("extension dictionary")?;
            let Some(ObjectType::Dictionary(d)) = doc.objects.get_mut(&ms) else { return Err("dictionary".into()) };
            let (_, h) = d.entries.last().cloned().ok_or("entry")?;
            d.entries.push(("AcDbDynamicBlockSecondKey".into(), h));
            let dxf = dxf_without_preventer(&doc)?;
            let out = super::add_purge_preventers(dxf, &doc, usize::MAX);
            assert_eq!(count(&out, &format!("  0\r\n{NAME}\r\n")), 1);
            Ok(())
        }

        /// A key with a caret is written escaped, as the DXF reader decodes `^ ` to `^`; the
        /// preventer's extension dictionary reference goes back when the output holds it (review on
        /// #4974).
        #[test]
        fn a_caret_key_is_escaped_and_the_extension_dictionary_reference_kept() -> Result<(), Box<dyn std::error::Error>> {
            let (mut doc, _) = source(NAME)?;
            let xd = doc.block_records.get("*Model_Space").and_then(|b| doc.extension_dictionary_handle(b.handle)).ok_or("extension dictionary")?;
            for o in doc.objects.values_mut() {
                match o {
                    ObjectType::DynamicBlock(p) => p.xdictionary_handle = Some(xd),
                    ObjectType::Dictionary(d) => d.entries.iter_mut().for_each(|(k, _)| *k = "A^ B^J".into()),
                    _ => {}
                }
            }
            let dxf = dxf_without_preventer(&doc)?;
            let out = String::from_utf8(super::add_purge_preventers(dxf, &doc, usize::MAX))?;
            assert!(out.contains("  3\r\nA^  B^ J\r\n360\r\n"), "the key's carets are escaped");
            let record = out.find(&format!("  0\r\n{NAME}\r\n")).ok_or("restored record")?;
            let tail = &out[record..];
            let group = format!("102\r\n{{ACAD_XDICTIONARY\r\n360\r\n{:X}\r\n102\r\n}}\r\n", xd.value());
            let at = tail.find(&group).ok_or("the extension dictionary reference")?;
            assert!(at < tail.find("100\r\nAcDbDynamicBlockPurgePreventer").ok_or("subclass")?, "before the subclass marker");
            Ok(())
        }

        /// A name that would break the DXF structure, or a record past the size limit, is left out.
        #[test]
        fn a_name_with_a_line_break_or_past_the_limit_is_left_out() -> Result<(), Box<dyn std::error::Error>> {
            let (doc, dxf) = source(&format!("{NAME}\r\n  0\r\nLINE"))?;
            assert_eq!(super::add_purge_preventers(dxf.clone(), &doc, usize::MAX), dxf);
            let (doc, dxf) = source(NAME)?;
            assert_eq!(super::add_purge_preventers(dxf.clone(), &doc, dxf.len()), dxf);
            Ok(())
        }
    }

    #[cfg(test)]
    mod post_tests {
        use super::*;
        use acadrust::entities::{CellRange, EntityType, Table};

        /// A linked stale map must not resurrect its old cells after cleanup and DXF writing.
        #[test]
        fn cleanup_does_not_restore_stale_cell_style_map() {
            use acadrust::objects::{CellStyleMap, DataObject, DataObjectData, NamedTableCellStyle, ObjectType};

            let mut doc = acadrust::CadDocument::new();
            table_style_row_margins(&mut doc).expect("generate built-in rows");
            let handle = *doc.objects.iter().find(|(_, object)| matches!(object, ObjectType::TableStyle(_))).expect("table style").0;
            let Some(ObjectType::TableStyle(style)) = doc.objects.get(&handle) else { panic!("table style") };
            let expected = style.modern_overrides.clone();
            assert_eq!(expected.len(), 3);

            let dictionary = doc.ensure_extension_dictionary(handle);
            let map_handle = doc.allocate_handle();
            let stale = NamedTableCellStyle { id: 101, name: "StaleCustom".into(), ..Default::default() };
            let mut map = DataObject::new(DataObjectData::CellStyleMap(CellStyleMap { cells: vec![stale] }));
            map.handle = map_handle;
            map.owner = dictionary;
            map.reactors = vec![dictionary];
            doc.objects.insert(map_handle, ObjectType::DataObject(map));
            let Some(ObjectType::Dictionary(entries)) = doc.objects.get_mut(&dictionary) else { panic!("extension dictionary") };
            entries.add_entry("ACAD_ROUNDTRIP_2008_TABLESTYLE_CELLSTYLEMAP", map_handle);
            doc.classes.update_defaults();

            drop_built_rows(&mut doc);
            let dxf = acadrust::DxfWriter::new(&doc).write_to_vec().expect("write DXF");
            let reread = acadrust::DxfReader::from_reader(std::io::Cursor::new(dxf)).expect("DXF reader").read().expect("read DXF");
            let Some(ObjectType::TableStyle(style)) = reread.objects.get(&handle) else { panic!("round-tripped table style") };
            assert_eq!(style.modern_overrides, expected, "the stale map must not replace the current rows");
        }

        /// A legacy fill with no colour cannot be rebuilt from DXF, so the rows stay (#5290).
        #[test]
        fn cleanup_keeps_rows_when_legacy_fill_has_no_colour() {
            use acadrust::objects::ObjectType;
            use acadrust::types::Color;
            for (enabled, colour, kept) in [(true, Color::None, true), (false, Color::None, false), (true, Color::from_index(30), false)] {
                let mut doc = acadrust::CadDocument::new();
                table_style_row_margins(&mut doc).expect("generate built-in rows");
                for object in doc.objects.values_mut() {
                    let ObjectType::TableStyle(style) = object else { continue };
                    style.title_row_style.fill_enabled = enabled;
                    style.title_row_style.fill_color = colour;
                    for (_, row) in style.modern_overrides.iter_mut().filter(|(_, row)| row.name == "_TITLE") {
                        row.cell_style.background_color = if enabled { colour } else { Color::None };
                    }
                }
                drop_built_rows(&mut doc);
                let mut checked = 0;
                for object in doc.objects.values() {
                    let ObjectType::TableStyle(style) = object else { continue };
                    checked += 1;
                    assert_eq!(
                        style.modern_overrides.iter().any(|(_, row)| row.name == "_TITLE"),
                        kept,
                        "fill_enabled={enabled} fill_color={colour:?}"
                    );
                }
                assert!(checked > 0);
            }
        }

        #[test]
        fn generated_rows_are_removed_but_custom_rows_are_kept() {
            use acadrust::objects::{NamedTableCellStyle, ObjectType};
            let mut doc = acadrust::CadDocument::new();
            table_style_row_margins(&mut doc).expect("generate rows");
            for object in doc.objects.values_mut() {
                let ObjectType::TableStyle(style) = object else { continue };
                if let Some((_, row)) = style.modern_overrides.iter_mut().find(|(_, row)| row.name == "_HEADER") {
                    row.cell_style.content_format.text_height += 1.0;
                }
                style.modern_overrides.push((101, NamedTableCellStyle { id: 101, name: "Custom".into(), ..Default::default() }));
            }
            drop_built_rows(&mut doc);
            let mut checked = 0;
            for object in doc.objects.values() {
                let ObjectType::TableStyle(style) = object else { continue };
                checked += 1;
                assert_eq!(style.modern_overrides.iter().map(|(_, row)| row.name.as_str()).collect::<Vec<_>>(), ["_HEADER", "Custom"]);
            }
            assert!(checked > 0);
        }

        #[test]
        fn cleanup_keeps_rows_depending_on_asymmetric_base_margins() {
            use acadrust::objects::ObjectType;
            let mut doc = acadrust::CadDocument::new();
            for object in doc.objects.values_mut() {
                let ObjectType::TableStyle(style) = object else { continue };
                let mut base = acadrust::objects::NamedTableCellStyle::default();
                base.cell_style.data_flags = 1;
                base.cell_style.margin_override_flags = 1;
                base.cell_style.horizontal_margin = style.horizontal_margin;
                base.cell_style.vertical_margin = style.vertical_margin;
                base.cell_style.right_margin = style.horizontal_margin + 0.5;
                base.cell_style.bottom_margin = style.vertical_margin;
                base.cell_style.horizontal_spacing = ROW_SPACING;
                base.cell_style.vertical_spacing = ROW_SPACING;
                style.modern_style = Some(base);
            }
            table_style_row_margins(&mut doc).expect("generate rows");
            let before: Vec<_> = doc
                .objects
                .values()
                .filter_map(|o| match o {
                    ObjectType::TableStyle(style) => Some(style.modern_overrides.clone()),
                    _ => None,
                })
                .collect();
            assert!(!before.is_empty());
            drop_built_rows(&mut doc);
            let after: Vec<_> = doc
                .objects
                .values()
                .filter_map(|o| match o {
                    ObjectType::TableStyle(style) => Some(style.modern_overrides.clone()),
                    _ => None,
                })
                .collect();
            assert_eq!(after, before);
        }

        #[test]
        fn built_row_cleanup_preserves_aliases_and_reserved_ids() {
            use acadrust::objects::{NamedTableCellStyle, ObjectType};
            let mut doc = acadrust::CadDocument::new();
            table_style_row_margins(&mut doc).expect("generate rows");
            for object in doc.objects.values_mut() {
                let ObjectType::TableStyle(style) = object else { continue };
                style.modern_overrides.push((101, NamedTableCellStyle { id: 1, name: "Custom".into(), ..Default::default() }));
                style.modern_overrides.push((102, NamedTableCellStyle { id: 102, name: "_title".into(), ..Default::default() }));
            }
            drop_built_rows(&mut doc);
            let mut checked = 0;
            for object in doc.objects.values() {
                let ObjectType::TableStyle(style) = object else { continue };
                checked += 1;
                let names: Vec<_> = style.modern_overrides.iter().map(|(_, row)| row.name.as_str()).collect();
                assert!(names.contains(&"_TITLE"));
                assert!(names.contains(&"_title"));
                assert!(names.contains(&"Custom"));
            }
            assert!(checked > 0);
        }

        fn doc_with_table(rows: usize, cols: usize, ranges: usize) -> acadrust::CadDocument {
            let mut t = Table::new(acadrust::types::Vector3::new(0.0, 0.0, 0.0), rows, cols);
            t.merged_ranges = (0..ranges).map(|_| CellRange::new(0, 0, rows - 1, cols - 1)).collect();
            let mut doc = acadrust::CadDocument::new();
            assert!(doc.add_entity(EntityType::Table(Box::new(t))).is_ok());
            doc
        }

        /// The binary DXF acadrust writes starts with the sentinel (which ends in a null) and the
        /// two-byte group code 0 before `SECTION`, three nulls after the Ctrl-Z byte, which is the
        /// pattern `add_header_vars_binary` looks for: a header variable missing from the HEADER
        /// section of the writer's real bytes is added back there, once (review on #4975).
        #[test]
        fn binary_dxf_gets_a_missing_header_variable_back() {
            let mut doc = acadrust::CadDocument::new();
            doc.header.fillet_radius = 2.5;
            let mut written = Vec::new();
            acadrust::DxfWriter::new_binary(&doc).write_to_writer(&mut written).unwrap();
            assert!(written.starts_with(b"AutoCAD Binary DXF\r\n\x1a\0\0\0SECTION\0\x02\0HEADER\0"), "the writer's own start");
            // The variable as the writer writes it: group 9, name, code 40, a double.
            let mut var = vec![9u8, 0];
            var.extend_from_slice(b"$FILLETRAD\0");
            var.extend_from_slice(&40u16.to_le_bytes());
            var.extend_from_slice(&2.5f64.to_le_bytes());
            let at = written.windows(var.len()).position(|w| w == var.as_slice()).expect("the writer writes $FILLETRAD");
            let mut without = written.clone();
            without.drain(at..at + var.len());
            assert!(!without.windows(var.len()).any(|w| w == var.as_slice()));
            let add = |dxf: Vec<u8>, limit: usize| {
                let mut out = CappedWriter { buf: dxf, limit, exceeded: false };
                add_header_vars_binary(&mut out, &doc.header).map(|()| out.buf).map_err(|_| out.exceeded)
            };
            assert_eq!(add(without.clone(), written.len() - 1), Err(true), "one byte over the limit");
            let back = add(without, written.len()).expect("the limit itself fits");
            assert_eq!(back.windows(var.len()).filter(|w| *w == var.as_slice()).count(), 1, "added back once");
            let endsec = back.windows(9).position(|w| w == b"\0\0ENDSEC\0".as_slice()).unwrap();
            let added = back.windows(var.len()).position(|w| w == var.as_slice()).unwrap();
            assert!(added < endsec, "inside the HEADER section");
            assert_eq!(back.len(), written.len(), "the same bytes, the variable at the section's end");
            // Nothing is added again, to the writer's own output either.
            assert_eq!(add(back.clone(), back.len()), Ok(back));
            assert_eq!(add(written.clone(), written.len()), Ok(written));
        }

        /// A header variable missing from the text form is added back there, and counts toward the
        /// limit on the text.
        #[test]
        fn text_dxf_gets_a_missing_header_variable_back_within_the_limit() {
            let mut doc = acadrust::CadDocument::new();
            doc.header.fillet_radius = 2.5;
            let mut written = Vec::new();
            acadrust::DxfWriter::new(&doc).write_to_writer(&mut written).unwrap();
            let var = b"  9\r\n$FILLETRAD\r\n 40\r\n2.5\r\n";
            let name = b"  9\r\n$FILLETRAD\r\n";
            let at = written.windows(name.len()).position(|w| w == name).expect("the writer writes $FILLETRAD");
            // The variable is four lines: its group code and name, then the value's.
            let len = written[at..].split_inclusive(|b| *b == b'\n').take(4).map(<[u8]>::len).sum::<usize>();
            let mut without = written;
            without.drain(at..at + len);
            let whole = without.len() + var.len();
            let add = |limit: usize| {
                let mut out = CappedWriter { buf: without.clone(), limit, exceeded: false };
                add_header_vars(&mut out, &doc.header).map(|()| out.buf).map_err(|_| out.exceeded)
            };
            assert_eq!(add(whole - 1), Err(true), "one byte over the limit");
            let back = add(whole).expect("the limit itself fits");
            assert_eq!(back.len(), whole);
            let added = back.windows(var.len()).position(|w| w == var).expect("added back");
            let endsec = back.windows(8).position(|w| w == b"ENDSEC\r\n").unwrap();
            assert!(added < endsec, "inside the HEADER section");
        }

        /// Overlapping whole-table ranges can't make the merge pass visit more than its budget (#1934).
        #[test]
        fn merge_work_is_bounded_by_the_cell_budget() {
            let mut doc = doc_with_table(10, 10, 50);
            assert_eq!(table_merges_within(&mut doc, 250), 200, "two whole-table ranges fit, the rest are skipped");
            let mut doc = doc_with_table(10, 10, 1);
            assert_eq!(table_merges_within(&mut doc, usize::MAX), 100);
        }

        /// A style that carries some row cell styles already (a DXF's partial CELLSTYLEMAP) gets
        /// the missing rows, and the ones it has keep their values: a margin of its own is not
        /// replaced (review on #2921).
        #[test]
        fn partial_row_cell_styles_get_the_missing_rows() {
            use acadrust::objects::{NamedTableCellStyle, ObjectType};
            let mut doc = acadrust::CadDocument::new();
            doc.version = acadrust::DxfVersion::AC1032;
            let mut styles = 0;
            for o in doc.objects.values_mut() {
                let ObjectType::TableStyle(s) = o else { continue };
                s.horizontal_margin = 1.0;
                s.vertical_margin = 0.25;
                // A _DATA row of its own, seeded here rather than taken from the default style,
                // under a key lower than the rows that go before it.
                let mut data = NamedTableCellStyle { id: 3, name: "_DATA".into(), ..NamedTableCellStyle::default() };
                data.cell_style.horizontal_margin = 9.0;
                s.modern_overrides = vec![(0, data)];
                let custom = NamedTableCellStyle { id: 101, name: "Highlight".into(), ..NamedTableCellStyle::default() };
                s.modern_overrides.push((101, custom));
                styles += 1;
            }
            assert!(styles > 0, "the drawing has no table style");
            table_style_row_margins(&mut doc).expect("row ids");
            for o in doc.objects.values() {
                let ObjectType::TableStyle(s) = o else { continue };
                let rows: Vec<_> = s.modern_overrides.iter().map(|(k, row)| (*k, row.name.as_str())).collect();
                assert_eq!(rows, [(1, "_TITLE"), (2, "_HEADER"), (0, "_DATA"), (101, "Highlight")], "rows in order, custom one kept");
                for (_, row) in &s.modern_overrides {
                    let c = &row.cell_style;
                    let margins = (c.margin_override_flags, c.horizontal_margin, c.vertical_margin, c.right_margin, c.bottom_margin);
                    match row.name.as_str() {
                        "_TITLE" | "_HEADER" => assert_eq!(margins, (1, 1.0, 0.25, 1.0, 0.25), "{} gets the style's margins", row.name),
                        "_DATA" => assert_eq!(c.horizontal_margin, 9.0, "the _DATA row keeps its value"),
                        _ => {}
                    }
                }
            }
        }

        /// A drawing none of whose styles needs a row keeps its table entries' handles as they
        /// are: the writer gives them their own later, in its own order (review on #2921).
        #[test]
        fn a_drawing_needing_no_rows_keeps_its_unnumbered_entries() {
            use acadrust::objects::ObjectType;
            let layer_handle = |doc: &acadrust::CadDocument| doc.layers.get("NoHandle").map(|l| l.handle);
            for no_styles in [true, false] {
                let mut doc = acadrust::CadDocument::new();
                doc.version = acadrust::DxfVersion::AC1032;
                if no_styles {
                    doc.objects.retain(|_, o| !matches!(o, ObjectType::TableStyle(_)));
                } else {
                    table_style_row_margins(&mut doc).expect("row ids");
                }
                assert!(doc.layers.add(acadrust::tables::Layer::new("NoHandle")).is_ok());
                assert!(layer_handle(&doc).is_some_and(|h| h.is_null()));
                table_style_row_margins(&mut doc).expect("row ids");
                assert!(layer_handle(&doc).is_some_and(|h| h.is_null()), "no_styles {no_styles}: the layer was numbered");
            }
            // A style that does need rows numbers only the text style its row names, not the
            // layer (the writer numbers that one in its own order).
            let mut doc = acadrust::CadDocument::new();
            doc.version = acadrust::DxfVersion::AC1032;
            assert!(doc.layers.add(acadrust::tables::Layer::new("NoHandle")).is_ok());
            table_style_row_margins(&mut doc).expect("row ids");
            assert!(layer_handle(&doc).is_some_and(|h| h.is_null()), "the layer was numbered");
        }

        /// With no free cell style id the conversion is an error, not a row silently left out.
        #[test]
        fn no_free_cell_style_id_is_an_error() {
            use acadrust::objects::{NamedTableCellStyle, ObjectType};
            let mut doc = acadrust::CadDocument::new();
            doc.version = acadrust::DxfVersion::AC1032;
            for o in doc.objects.values_mut() {
                let ObjectType::TableStyle(s) = o else { continue };
                let held = NamedTableCellStyle { id: 1, name: "Highlight".into(), ..NamedTableCellStyle::default() };
                s.modern_overrides = vec![(101, held)];
            }
            assert!(table_style_row_margins_up_to(&mut doc, 100).is_err());
            assert!(table_style_row_margins_up_to(&mut doc, 102).is_ok());
        }

        /// The DWG reader keeps only 64 cell styles per table style, so a style with no room for
        /// every missing row is left exactly as it is (no error, nothing added or dropped) and the
        /// drawing still converts; one with room gets its rows. The decoded cell styles (ids and
        /// names) are those expected, not only as many.
        #[test]
        fn a_style_with_no_room_for_its_rows_is_left_as_it_is() {
            use acadrust::objects::{NamedTableCellStyle, ObjectType};
            // `names` as the style's cell styles, ids as given.
            let doc_with = |names: &[(i32, String)]| {
                let mut doc = acadrust::CadDocument::new();
                doc.version = acadrust::DxfVersion::AC1032;
                for o in doc.objects.values_mut() {
                    let ObjectType::TableStyle(s) = o else { continue };
                    s.modern_overrides = names
                        .iter()
                        .map(|(id, name)| (*id, NamedTableCellStyle { id: *id, name: name.clone(), ..NamedTableCellStyle::default() }))
                        .collect();
                }
                doc
            };
            // Every table style's cell styles as (id, name), sorted by id.
            let styles = |doc: &acadrust::CadDocument| -> Vec<Vec<(i32, String)>> {
                let mut all: Vec<Vec<(i32, String)>> = doc
                    .objects
                    .values()
                    .filter_map(|o| if let ObjectType::TableStyle(s) = o { Some(s) } else { None })
                    .map(|s| {
                        let mut v: Vec<(i32, String)> = s.modern_overrides.iter().map(|(_, o)| (o.id, o.name.clone())).collect();
                        v.sort();
                        v
                    })
                    .collect();
                all.sort();
                all
            };
            // _TITLE and _HEADER, then custom styles up to `count`; no _DATA.
            let names = |count: i32| -> Vec<(i32, String)> {
                let mut v = vec![(1, "_TITLE".to_string()), (2, "_HEADER".to_string())];
                v.extend((0..count - 2).map(|i| (101 + i, format!("Custom{i}"))));
                v
            };
            for (given, gets_data) in [(names(64), false), (names(63), true)] {
                let mut doc = doc_with(&given);
                let before = styles(&doc);
                assert!(!before.is_empty(), "the drawing has a table style");
                table_style_row_margins(&mut doc).expect("converts");
                let mut expected = given.clone();
                if gets_data {
                    expected.push((3, "_DATA".to_string()));
                }
                expected.sort();
                let after = styles(&doc);
                assert!(after.iter().all(|s| *s == expected), "{} cell styles in: {after:?}", given.len());
                if !gets_data {
                    assert_eq!(after, before, "left as it is");
                }
                // The DWG keeps the same cell styles.
                let decoded = styles(&through_dwg(&doc));
                assert!(!decoded.is_empty() && decoded.iter().all(|s| *s == expected), "{} cell styles round trip: {decoded:?}", given.len());
            }
            // Two missing rows and room for one: all or nothing.
            let mut given = names(64);
            given.remove(1);
            let mut doc = doc_with(&given);
            table_style_row_margins(&mut doc).expect("converts");
            let mut expected = given.clone();
            expected.sort();
            assert!(styles(&doc).iter().all(|s| *s == expected));
        }

        /// The DWG as the writer makes it from `doc`, read back.
        fn through_dwg(doc: &acadrust::CadDocument) -> acadrust::CadDocument {
            let dwg = acadrust::DwgWriter::write_to_vec(doc).expect("the DWG writes");
            acadrust::DwgReader::from_stream(std::io::Cursor::new(&dwg)).read().expect("the DWG reads")
        }

        /// A row whose text style names nothing is written with the Standard style, not a null
        /// handle: the writer resolves a row built as a finished cell style the same way (review
        /// on #2921, finding 1).
        #[test]
        fn a_row_with_an_unknown_text_style_is_written_with_standard() {
            use acadrust::objects::ObjectType;
            let mut doc = acadrust::CadDocument::new();
            doc.version = acadrust::DxfVersion::AC1032;
            for o in doc.objects.values_mut() {
                let ObjectType::TableStyle(s) = o else { continue };
                s.data_row_style.text_style_name = "NoSuchStyle".into();
                s.data_row_style.text_style_handle = None;
            }
            table_style_row_margins(&mut doc).expect("row ids");
            let back = through_dwg(&doc);
            let standard = back.text_styles.get("Standard").map(|t| t.handle);
            assert!(standard.is_some_and(|h| !h.is_null()));
            let mut rows = 0;
            for o in back.objects.values() {
                let ObjectType::TableStyle(s) = o else { continue };
                for (_, row) in s.modern_overrides.iter().filter(|(_, r)| r.name == "_DATA") {
                    assert_eq!(Some(row.cell_style.content_format.text_style), standard);
                    rows += 1;
                }
            }
            assert!(rows > 0);
        }

        /// A row a style carries already gets the style's margins and spacing when it has no margin
        /// override, and keeps the ones it has (review on #1960). After a DWG save and reopen the
        /// cases are told apart: `_TITLE` (no override) carries the style's margins and the base
        /// spacing, `_HEADER` (flags 2, which the writer and reader also take for margins) its own
        /// margins and spacing, `_DATA` (no cell style data at all) nothing, so it inherits the
        /// base cell style, which carries the style's margins.
        #[test]
        fn an_existing_row_gets_the_style_margins_only_where_it_has_no_override() {
            use acadrust::objects::{NamedTableCellStyle, ObjectType};
            let mut doc = acadrust::CadDocument::new();
            doc.version = acadrust::DxfVersion::AC1032;
            for o in doc.objects.values_mut() {
                let ObjectType::TableStyle(s) = o else { continue };
                s.horizontal_margin = 1.0;
                s.vertical_margin = 0.25;
                let mut title = NamedTableCellStyle { id: 1, style_type: 1, name: "_TITLE".into(), ..NamedTableCellStyle::default() };
                title.cell_style.data_flags = 1;
                assert_eq!(title.cell_style.margin_override_flags, 0);
                let mut header = NamedTableCellStyle { id: 2, style_type: 1, name: "_HEADER".into(), ..NamedTableCellStyle::default() };
                header.cell_style.data_flags = 1;
                header.cell_style.margin_override_flags = 2;
                (header.cell_style.horizontal_margin, header.cell_style.right_margin) = (9.0, 9.0);
                (header.cell_style.vertical_margin, header.cell_style.bottom_margin) = (7.0, 7.0);
                (header.cell_style.horizontal_spacing, header.cell_style.vertical_spacing) = (5.0, 4.0);
                let data = NamedTableCellStyle { id: 3, style_type: 2, name: "_DATA".into(), ..NamedTableCellStyle::default() };
                s.modern_overrides = vec![(1, title), (2, header), (3, data)];
            }
            table_style_row_margins(&mut doc).expect("row ids");
            let back = through_dwg(&doc);
            let mut styles = 0;
            for o in back.objects.values() {
                let ObjectType::TableStyle(s) = o else { continue };
                let rows: Vec<_> = s
                    .modern_overrides
                    .iter()
                    .map(|(_, r)| {
                        let c = &r.cell_style;
                        let margins = (c.margin_override_flags, c.horizontal_margin, c.vertical_margin, c.right_margin, c.bottom_margin);
                        (r.name.as_str(), margins, (c.horizontal_spacing, c.vertical_spacing))
                    })
                    .collect();
                assert_eq!(
                    rows,
                    [
                        ("_TITLE", (1, 1.0, 0.25, 1.0, 0.25), (0.18, 0.18)),
                        ("_HEADER", (2, 9.0, 7.0, 9.0, 7.0), (5.0, 4.0)),
                        ("_DATA", (0, 0.0, 0.0, 0.0, 0.0), (0.0, 0.0)),
                    ],
                    "an existing row without margins takes the style's margins and spacing, one with its own keeps them"
                );
                let base = s
                    .modern_style
                    .as_ref()
                    .map(|b| (b.cell_style.margin_override_flags, b.cell_style.horizontal_margin, b.cell_style.vertical_margin));
                assert_eq!(base, Some((1, 1.0, 0.25)), "the base cell style carries the margins the _DATA row inherits");
                styles += 1;
            }
            assert!(styles > 0);
        }

        /// With both spellings in a style only the exact one (`_TITLE`) is the row, as the DWG reader
        /// takes it: it gets the margins, and `_title` (a custom cell style to the reader) is left
        /// as it is, name and values.
        #[test]
        fn with_both_spellings_only_the_exact_row_is_filled() {
            use acadrust::objects::{NamedTableCellStyle, ObjectType};
            let mut doc = acadrust::CadDocument::new();
            doc.version = acadrust::DxfVersion::AC1032;
            for o in doc.objects.values_mut() {
                let ObjectType::TableStyle(s) = o else { continue };
                s.horizontal_margin = 1.0;
                s.vertical_margin = 0.25;
                s.modern_overrides = [(5, "_title"), (1, "_TITLE")]
                    .map(|(k, n)| {
                        let mut row = NamedTableCellStyle { id: k, name: n.into(), ..NamedTableCellStyle::default() };
                        row.cell_style.data_flags = 1;
                        (k, row)
                    })
                    .into();
            }
            table_style_row_margins(&mut doc).expect("row ids");
            let mut styles = 0;
            for o in doc.objects.values() {
                let ObjectType::TableStyle(s) = o else { continue };
                let rows: Vec<_> = s.modern_overrides.iter().map(|(_, r)| (r.name.as_str(), r.cell_style.margin_override_flags != 0)).collect();
                assert_eq!(rows, [("_title", false), ("_TITLE", true), ("_HEADER", true), ("_DATA", true)]);
                let filled: Vec<_> = s.modern_overrides.iter().filter(|(_, r)| r.cell_style.margin_override_flags != 0).collect();
                assert!(
                    filled.iter().all(|(_, r)| r.cell_style.horizontal_margin == s.horizontal_margin),
                    "the filled rows carry the style's margins"
                );
                styles += 1;
            }
            assert!(styles > 0);
        }

        /// The margins and spacing of a cell style, to compare as relations.
        fn margins_of(c: &acadrust::objects::TableCellStyleData) -> Margins {
            Margins {
                vertical: c.vertical_margin,
                horizontal: c.horizontal_margin,
                bottom: c.bottom_margin,
                right: c.right_margin,
                horizontal_spacing: c.horizontal_spacing,
                vertical_spacing: c.vertical_spacing,
            }
        }

        /// A style whose base cell style (`modern_style`) is as given, with a `_TITLE` row that has
        /// cell style data but no margin override.
        fn style_with_base(base: acadrust::objects::NamedTableCellStyle) -> acadrust::CadDocument {
            use acadrust::objects::{NamedTableCellStyle, ObjectType};
            let mut doc = acadrust::CadDocument::new();
            doc.version = acadrust::DxfVersion::AC1032;
            for o in doc.objects.values_mut() {
                let ObjectType::TableStyle(s) = o else { continue };
                s.horizontal_margin = 1.0;
                s.vertical_margin = 0.25;
                s.modern_style = Some(base.clone());
                let mut title = NamedTableCellStyle { id: 1, style_type: 1, name: "_TITLE".into(), ..NamedTableCellStyle::default() };
                title.cell_style.data_flags = 1;
                s.modern_overrides = vec![(1, title)];
            }
            doc
        }

        /// A style read from a DWG has a base cell style of its own, which the writer emits as it
        /// is: the rows filled and added here carry its margins and spacing, not the style's own
        /// margin fields or the default 0.18, so rows and base agree.
        #[test]
        fn filled_and_added_rows_equal_the_base_cell_style_the_writer_emits() {
            use acadrust::objects::{NamedTableCellStyle, ObjectType};
            let mut base = NamedTableCellStyle { id: 4, style_type: 5, name: "Table".into(), ..NamedTableCellStyle::default() };
            base.cell_style.data_flags = 1;
            base.cell_style.margin_override_flags = 1;
            base.cell_style.vertical_margin = 0.5;
            base.cell_style.horizontal_margin = 0.7;
            base.cell_style.bottom_margin = 0.6;
            base.cell_style.right_margin = 0.8;
            (base.cell_style.horizontal_spacing, base.cell_style.vertical_spacing) = (0.45, 0.35);
            let mut doc = style_with_base(base);
            table_style_row_margins(&mut doc).expect("row ids");
            let mut rows = 0;
            for o in doc.objects.values() {
                let ObjectType::TableStyle(s) = o else { continue };
                let Some(base) = s.modern_style.as_ref() else { continue };
                assert!(margins_of(&base.cell_style) != default_base(s), "the base differs from the style's own fields");
                for (_, r) in &s.modern_overrides {
                    assert_eq!(margins_of(&r.cell_style), margins_of(&base.cell_style), "{} takes the base's margins and spacing", r.name);
                    assert!(r.cell_style.margin_override_flags != 0);
                    rows += 1;
                }
            }
            assert_eq!(rows, 3, "the existing row and the two added ones");
        }

        /// A base cell style that carries no margins (no cell style data, or no margin override) is
        /// emitted by the writer without any, so there is nothing to copy: the existing row is left
        /// as it is and the added rows get what they got before, the style's margins and 0.18.
        #[test]
        fn a_base_without_margins_leaves_existing_rows_unfilled() {
            use acadrust::objects::{NamedTableCellStyle, ObjectType};
            for (data_flags, margin_flags) in [(1, 0), (0, 1)] {
                let mut base = NamedTableCellStyle { id: 4, style_type: 5, name: "Table".into(), ..NamedTableCellStyle::default() };
                base.cell_style.data_flags = data_flags;
                base.cell_style.margin_override_flags = margin_flags;
                let mut doc = style_with_base(base);
                table_style_row_margins(&mut doc).expect("row ids");
                let mut styles = 0;
                for o in doc.objects.values() {
                    let ObjectType::TableStyle(s) = o else { continue };
                    let rows: Vec<_> = s.modern_overrides.iter().map(|(_, r)| r).collect();
                    assert_eq!(rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["_TITLE", "_HEADER", "_DATA"]);
                    assert_eq!(rows[0].cell_style.margin_override_flags, 0, "{data_flags}/{margin_flags}: the existing row stays unfilled");
                    for r in &rows[1..] {
                        assert_eq!(margins_of(&r.cell_style), default_base(s), "{data_flags}/{margin_flags}: {} gets the style's margins", r.name);
                    }
                    styles += 1;
                }
                assert!(styles > 0);
            }
        }

        /// With all three rows present and the first `_TITLE` carrying margins, the style still
        /// needs work when a second `_TITLE` has none: every row of the name is looked at.
        #[test]
        fn a_second_exact_row_without_margins_is_found_and_filled() {
            use acadrust::objects::{NamedTableCellStyle, ObjectType};
            let mut doc = acadrust::CadDocument::new();
            doc.version = acadrust::DxfVersion::AC1032;
            for o in doc.objects.values_mut() {
                let ObjectType::TableStyle(s) = o else { continue };
                s.horizontal_margin = 1.0;
                s.vertical_margin = 0.25;
                s.modern_overrides = [(1, "_TITLE", true), (2, "_HEADER", true), (3, "_DATA", true), (7, "_TITLE", false)]
                    .map(|(id, n, margins)| {
                        let mut row = NamedTableCellStyle { id, name: n.into(), ..NamedTableCellStyle::default() };
                        row.cell_style.data_flags = 1;
                        row.cell_style.margin_override_flags = i16::from(margins);
                        (id, row)
                    })
                    .into();
                assert!(!gets_rows(s), "every row is there");
                assert!(rows_need_work(s));
            }
            table_style_row_margins(&mut doc).expect("row ids");
            let mut styles = 0;
            for o in doc.objects.values() {
                let ObjectType::TableStyle(s) = o else { continue };
                let second = s.modern_overrides.iter().find(|(k, _)| *k == 7).map(|(_, r)| r);
                assert!(second.is_some_and(|r| r.cell_style.margin_override_flags != 0 && r.cell_style.horizontal_margin == s.horizontal_margin));
                assert!(!rows_need_work(s));
                styles += 1;
            }
            assert!(styles > 0);
        }

        /// A style holding the exact spelling twice: the reader applies each in turn, so the last one
        /// decides, and every one of them gets the margins.
        #[test]
        fn every_row_of_the_exact_spelling_is_filled() {
            use acadrust::objects::{NamedTableCellStyle, ObjectType};
            let mut doc = acadrust::CadDocument::new();
            doc.version = acadrust::DxfVersion::AC1032;
            for o in doc.objects.values_mut() {
                let ObjectType::TableStyle(s) = o else { continue };
                s.horizontal_margin = 1.0;
                s.vertical_margin = 0.25;
                s.modern_overrides = [(1, 1), (7, 7)]
                    .map(|(k, id)| {
                        let mut row = NamedTableCellStyle { id, name: "_TITLE".into(), ..NamedTableCellStyle::default() };
                        row.cell_style.data_flags = 1;
                        (k, row)
                    })
                    .into();
            }
            table_style_row_margins(&mut doc).expect("row ids");
            let mut styles = 0;
            for o in doc.objects.values() {
                let ObjectType::TableStyle(s) = o else { continue };
                let titles: Vec<_> = s.modern_overrides.iter().filter(|(_, r)| r.name == "_TITLE").collect();
                assert_eq!(titles.len(), 2);
                assert!(titles.iter().all(|(_, r)| r.cell_style.margin_override_flags != 0 && r.cell_style.horizontal_margin == s.horizontal_margin));
                styles += 1;
            }
            assert!(styles > 0);
        }

        /// A built-in row in another case (`_title`) is written under the spelling the DWG reader
        /// knows, with its id and formatting, so its formatting survives a reopen; a style holding
        /// both spellings keeps both as they are.
        #[test]
        fn a_title_row_in_lower_case_keeps_its_formatting_through_a_dwg() {
            use acadrust::objects::{NamedTableCellStyle, ObjectType};
            let mut doc = acadrust::CadDocument::new();
            doc.version = acadrust::DxfVersion::AC1032;
            for o in doc.objects.values_mut() {
                let ObjectType::TableStyle(s) = o else { continue };
                let mut title = NamedTableCellStyle { id: 5, style_type: 1, name: "_title".into(), ..NamedTableCellStyle::default() };
                title.cell_style.data_flags = 1;
                title.cell_style.content_format.text_height = 2.5;
                s.modern_overrides = vec![(5, title)];
            }
            table_style_row_margins(&mut doc).expect("row ids");
            let back = through_dwg(&doc);
            let mut styles = 0;
            for o in back.objects.values() {
                let ObjectType::TableStyle(s) = o else { continue };
                let title: Vec<_> = s.modern_overrides.iter().filter(|(_, r)| r.name.eq_ignore_ascii_case("_TITLE")).collect();
                assert_eq!(title.len(), 1);
                assert_eq!((title[0].1.name.as_str(), title[0].1.id, title[0].1.cell_style.content_format.text_height), ("_TITLE", 5, 2.5));
                assert_eq!(s.title_row_style.text_height, 2.5, "the reader applies the title height");
                styles += 1;
            }
            assert!(styles > 0);
            // Both spellings are left alone.
            for o in doc.objects.values_mut() {
                let ObjectType::TableStyle(s) = o else { continue };
                s.modern_overrides = [(5, "_title"), (1, "_TITLE")]
                    .map(|(k, n)| (k, NamedTableCellStyle { id: k, name: n.into(), ..NamedTableCellStyle::default() }))
                    .into();
            }
            table_style_row_margins(&mut doc).expect("row ids");
            for o in doc.objects.values() {
                let ObjectType::TableStyle(s) = o else { continue };
                let names: Vec<_> = s.modern_overrides.iter().map(|(_, r)| r.name.as_str()).collect();
                assert_eq!(names, ["_title", "_TITLE", "_HEADER", "_DATA"]);
            }
        }

        /// `(key, id, name)` of each cell style a table style ends with when it starts with `start`.
        fn rows_after(start: &[(i32, i32, &str)]) -> Vec<Vec<(i32, i32, String)>> {
            use acadrust::objects::{NamedTableCellStyle, ObjectType};
            let mut doc = acadrust::CadDocument::new();
            doc.version = acadrust::DxfVersion::AC1032;
            for o in doc.objects.values_mut() {
                let ObjectType::TableStyle(s) = o else { continue };
                s.horizontal_margin = 1.0;
                s.modern_overrides =
                    start.iter().map(|&(k, id, name)| (k, NamedTableCellStyle { id, name: name.into(), ..NamedTableCellStyle::default() })).collect();
            }
            table_style_row_margins(&mut doc).expect("row ids");
            let mut out = Vec::new();
            for o in doc.objects.values() {
                let ObjectType::TableStyle(s) = o else { continue };
                for (_, row) in s.modern_overrides.iter().filter(|(_, r)| !start.iter().any(|&(_, _, n)| n.eq_ignore_ascii_case(&r.name))) {
                    assert_eq!((row.cell_style.margin_override_flags, row.cell_style.horizontal_margin), (1, 1.0), "{} has the margins", row.name);
                }
                out.push(s.modern_overrides.iter().map(|(k, row)| (*k, row.id, row.name.clone())).collect());
            }
            assert!(!out.is_empty(), "the drawing has no table style");
            out
        }

        fn owned(rows: &[(i32, i32, &str)]) -> Vec<(i32, i32, String)> {
            rows.iter().map(|&(k, id, n)| (k, id, n.to_string())).collect()
        }

        /// A row whose id another cell style holds already (as key or as id) is still added, with
        /// its margins, under a free id: no two styles share one, and no row goes without.
        #[test]
        fn a_row_takes_a_free_id_when_another_cell_style_holds_its_own() {
            for rows in rows_after(&[(101, 1, "Highlight"), (2, 102, "Note")]) {
                let want = [(103, 103, "_TITLE"), (104, 104, "_HEADER"), (3, 3, "_DATA"), (101, 1, "Highlight"), (2, 102, "Note")];
                assert_eq!(rows, owned(&want));
            }
            // An id at the top of the range leaves a free one all the same.
            for rows in rows_after(&[(1, i32::MAX, "Huge")]) {
                assert_eq!(rows, owned(&[(101, 101, "_TITLE"), (2, 2, "_HEADER"), (3, 3, "_DATA"), (1, i32::MAX, "Huge")]));
            }
            // Keys and ids together can fill more than len + 1 numbers above 100.
            for rows in rows_after(&[(1, 101, "A"), (102, 103, "B")]) {
                let want = [(104, 104, "_TITLE"), (2, 2, "_HEADER"), (3, 3, "_DATA"), (1, 101, "A"), (102, 103, "B")];
                assert_eq!(rows, owned(&want));
            }
            // Every row needs a free id, and each one added takes a number from the next search.
            for rows in rows_after(&[(1, 101, "A"), (2, 102, "B"), (3, 103, "C"), (104, 105, "D")]) {
                let want =
                    [(106, 106, "_TITLE"), (107, 107, "_HEADER"), (108, 108, "_DATA"), (1, 101, "A"), (2, 102, "B"), (3, 103, "C"), (104, 105, "D")];
                assert_eq!(rows, owned(&want));
            }
        }

        /// A row present under another case is the row (cell style names ignore case), and added
        /// rows go after the rows before them, whatever the keys: _TITLE, _HEADER, _DATA stay in order.
        #[test]
        fn rows_are_found_in_any_case_and_added_in_row_order() {
            for rows in rows_after(&[(5, 5, "_title")]) {
                assert_eq!(rows, owned(&[(5, 5, "_TITLE"), (2, 2, "_HEADER"), (3, 3, "_DATA")]));
            }
            for rows in rows_after(&[(101, 101, "Custom"), (2, 2, "_HEADER")]) {
                assert_eq!(rows, owned(&[(1, 1, "_TITLE"), (101, 101, "Custom"), (2, 2, "_HEADER"), (3, 3, "_DATA")]));
            }
        }

        /// Before 2010 a DWG has no row cell styles: the style is left as it is.
        #[test]
        fn pre_2010_table_styles_get_no_row_cell_styles() {
            for version in [acadrust::DxfVersion::AC1018, acadrust::DxfVersion::AC1021] {
                let mut doc = acadrust::CadDocument::new();
                doc.version = version;
                table_style_row_margins(&mut doc).expect("row ids");
                for o in doc.objects.values() {
                    let acadrust::objects::ObjectType::TableStyle(s) = o else { continue };
                    assert!(s.modern_overrides.is_empty(), "{version:?}");
                }
            }
        }

        /// A row whose text style was read without a handle (R12, HANDLING 0) still finds it by
        /// name, as the writer would after giving it a handle, rather than falling to Standard.
        #[test]
        fn a_row_finds_a_text_style_read_without_a_handle() {
            let mut doc = acadrust::CadDocument::new();
            doc.version = acadrust::DxfVersion::AC1032;
            let romans = acadrust::tables::TextStyle::new("ROMANS");
            assert!(romans.handle.is_null());
            assert!(doc.text_styles.add(romans).is_ok());
            for o in doc.objects.values_mut() {
                let acadrust::objects::ObjectType::TableStyle(s) = o else { continue };
                s.data_row_style.text_style_name = "ROMANS".into();
                s.data_row_style.text_style_handle = None;
            }
            table_style_row_margins(&mut doc).expect("row ids");
            let romans = doc.text_styles.get("ROMANS").map(|ts| ts.handle);
            assert!(romans.is_some_and(|h| !h.is_null()), "ROMANS has a handle now");
            let mut rows = 0;
            for o in doc.objects.values() {
                let acadrust::objects::ObjectType::TableStyle(s) = o else { continue };
                for (_, row) in s.modern_overrides.iter().filter(|(_, r)| r.name == "_DATA") {
                    assert_eq!(Some(row.cell_style.content_format.text_style), romans);
                    rows += 1;
                }
            }
            assert!(rows > 0);
        }

        /// A height marked only in the style's override flags (as newer files store it) is kept,
        /// and the same height with no flag at all is cleared (review on #2588). Tested on the
        /// read document because acadrust's DWG writer doesn't write the override flags.
        #[test]
        fn a_style_override_flag_keeps_the_cell_height() {
            use acadrust::entities::table::{CellStyle, CellStylePropertyFlags};
            let height = |override_flags: i32| {
                let mut doc = doc_with_table(1, 1, 0);
                for e in doc.entities_mut() {
                    if let EntityType::Table(t) = e {
                        for cell in t.rows.iter_mut().flat_map(|r| r.cells.iter_mut()) {
                            let mut s = CellStyle::new();
                            s.text_height = 0.5;
                            s.override_flags = override_flags;
                            cell.style = Some(s);
                        }
                    }
                }
                table_cell_heights(&mut doc);
                doc.entities().find_map(|e| match e {
                    EntityType::Table(t) => t.rows.first()?.cells.first()?.style.as_ref().map(|s| s.text_height),
                    _ => None,
                })
            };
            assert_eq!(height(CellStylePropertyFlags::TEXT_HEIGHT.bits() as i32), Some(0.5));
            assert_eq!(height(0), Some(0.0));
        }

        /// A cell's height reaches the DXF from its content, its style or its row, whatever other
        /// overrides the cell has, and a cell with no height of its own writes none (#4579).
        #[test]
        fn cell_heights_reach_the_dxf() {
            use acadrust::entities::table::{CellContent, CellStyle, CellStylePropertyFlags, TableCell};
            const HEIGHT: i32 = CellStylePropertyFlags::TEXT_HEIGHT.bits() as i32;
            let style = |text_height: f64, override_flags: i32| CellStyle { text_height, override_flags, ..CellStyle::new() };
            // The heights (group 140) above zero written for a one-cell table.
            let written = |row: Option<CellStyle>, cell: Option<CellStyle>, content: Option<f64>| {
                let mut doc = doc_with_table(1, 1, 0);
                for e in doc.entities_mut() {
                    let EntityType::Table(t) = e else { continue };
                    for r in &mut t.rows {
                        r.style = row.clone();
                        for c in &mut r.cells {
                            let contents = content.map(|h| CellContent { text_height: h, format_override_flags: HEIGHT, ..CellContent::new() });
                            *c = TableCell { style: cell.clone(), contents: contents.into_iter().collect(), ..TableCell::new() };
                        }
                    }
                }
                table_cell_heights(&mut doc);
                let dxf = acadrust::DxfWriter::new(&doc).write_to_vec().unwrap();
                let text = String::from_utf8(dxf).unwrap();
                let lines: Vec<&str> = text.lines().map(str::trim).collect();
                let pairs = lines.as_chunks::<2>().0.iter().map(|p| (p[0], p[1]));
                pairs
                    .skip_while(|p| *p != ("0", "ACAD_TABLE"))
                    .skip(1)
                    .take_while(|p| p.0 != "0")
                    .filter(|p| p.0 == "140")
                    .map(|p| p.1.parse::<f64>().unwrap())
                    .filter(|h| *h > 0.0)
                    .collect::<Vec<_>>()
            };
            const OTHER: i32 = 1; // an override that is not the height
            let cases = [
                ("content", None, Some(style(0.18, OTHER)), Some(0.5), vec![0.5]),
                ("cell style", None, Some(style(0.5, HEIGHT)), None, vec![0.5]),
                ("row", Some(style(0.5, HEIGHT)), None, None, vec![0.5]),
                ("row, styled cell", Some(style(0.5, HEIGHT)), Some(style(0.18, OTHER)), None, vec![0.5]),
                ("cell over row", Some(style(0.5, HEIGHT)), Some(style(0.7, HEIGHT)), None, vec![0.7]),
                ("content over row", Some(style(0.5, HEIGHT)), None, Some(0.7), vec![0.7]),
                ("no override", Some(style(0.5, OTHER)), Some(style(0.18, OTHER)), None, vec![]),
                (
                    "older layout, where the same bit is a border colour",
                    None,
                    Some(CellStyle { legacy_override_bits: true, ..style(0.18, HEIGHT) }),
                    None,
                    vec![],
                ),
            ];
            let wrong: Vec<_> = cases
                .into_iter()
                .map(|(name, row, cell, content, want)| (name, written(row, cell, content), want))
                .filter(|(_, got, want)| got != want)
                .collect();
            assert!(wrong.is_empty(), "(case, written, expected): {wrong:?}");
        }

        /// A panic in the post-read fix-ups is an error, not a crash (#1934).
        #[test]
        fn a_panic_in_post_processing_is_an_error() {
            #[allow(clippy::panic)]
            let r = guarded(AssertUnwindSafe(|| -> usize { panic!("boom") }));
            assert!(r.is_err());
            assert_eq!(guarded(|| 3), Ok(3));
        }
    }

    #[cfg(test)]
    mod application_object_tests {
        use super::*;
        use acadrust::CadDocument;
        use acadrust::classes::DxfClass;
        use acadrust::objects::{ObjectType, ProxyObjectReference, ProxyPayload, ProxyReferenceKind, RegisteredClassObject};
        use acadrust::types::{DxfVersion, Handle};

        /// An object of another application's class that acadrust keeps only as its record (a
        /// vertical product's dimension data, say) is carried as that class's proxy object, with its
        /// data bits, references, owner and extension dictionary, through DXF and back to DWG, twice.
        #[test]
        fn undecoded_application_object_is_kept_as_its_proxy() {
            for version in [DxfVersion::AC1027, DxfVersion::AC1032] {
                let mut source = CadDocument::new();
                source.version = version;
                source.classes.add_or_update(DxfClass::new("TESTCONTAINER", "xyzDbTestContainer"));
                let handle = Handle::from(0x2Bu64);
                let target = Handle::from(0x2Cu64);
                let payload = ProxyPayload::from_bits(&[0x5A, 0x3C, 0xC0], 18);
                // A null pointer between two references: it keeps its place, the one after it is not lost.
                let references = vec![
                    ProxyObjectReference { handle: target, kind: ProxyReferenceKind::HardPointer },
                    ProxyObjectReference { handle: Handle::from(0u64), kind: ProxyReferenceKind::SoftPointer },
                    ProxyObjectReference { handle: Handle::from(0x0Cu64), kind: ProxyReferenceKind::HardPointer },
                ];
                source.objects.insert(
                    handle,
                    ObjectType::RegisteredClass(RegisteredClassObject {
                        handle,
                        owner: Handle::from(0x0Cu64),
                        dxf_name: "TESTCONTAINER".into(),
                        cpp_class_name: "xyzDbTestContainer".into(),
                        payload: payload.clone(),
                        object_ids: references.clone(),
                        ..Default::default()
                    }),
                );
                let mut dwg = acadrust::DwgWriter::write_to_vec(&source).unwrap();
                // acadrust has no model of it: read back, it is only its record.
                let decoded = acadrust::DwgReader::from_stream(Cursor::new(dwg.clone())).read().unwrap();
                assert!(matches!(decoded.objects.get(&handle), Some(ObjectType::Unknown { .. })), "{:?}", decoded.objects.get(&handle));
                for generation in 0..2 {
                    let (dxf, notes) = dwg_to_dxf_noted(&dwg, Limits::DEFAULT).unwrap();
                    assert!(notes.is_empty(), "{version:?} {generation}: {notes:?}");
                    // The DXF has the object, by its handle, as a proxy record.
                    let text = String::from_utf8_lossy(&dxf);
                    let lines: Vec<&str> = text.lines().map(str::trim).collect();
                    let record = lines.windows(4).any(|w| w == ["0", "ACAD_PROXY_OBJECT", "5", "2B"]);
                    assert!(record, "{version:?} {generation}: no proxy record for the object");
                    dwg = dxf_to_dwg_as(&dxf, "AC1032").unwrap();
                    let doc = acadrust::DwgReader::from_stream(Cursor::new(dwg.clone())).read().unwrap();
                    let Some(ObjectType::ProxyObject(proxy)) = doc.objects.get(&handle) else { panic!("{version:?} {generation}: proxy object") };
                    assert_eq!(proxy.payload.bit_count, payload.bit_count);
                    assert_eq!(proxy.payload.data(), payload.data());
                    assert_eq!(proxy.object_ids, references);
                    let class = doc.classes.iter().find(|c| i32::from(c.class_number) == proxy.class_id).unwrap();
                    assert_eq!(class.dxf_name, "TESTCONTAINER");
                    assert!(!class.is_an_entity);
                }
            }
        }

        /// The database's own classes are not turned into another application's proxies; what is
        /// left without a DXF form is said, not dropped silently.
        #[test]
        fn database_objects_without_a_form_are_reported() {
            let mut doc = CadDocument::new();
            doc.classes.add_or_update(DxfClass::new("BLOCKPROPERTIESTABLE", "AcDbBlockPropertiesTable"));
            let handle = Handle::from(0x40u64);
            doc.objects.insert(
                handle,
                ObjectType::Unknown {
                    type_name: "BLOCKPROPERTIESTABLE".into(),
                    handle,
                    owner: Handle::from(0x0Cu64),
                    raw_dxf_codes: None,
                    raw_dwg_data: Some(vec![0; 8]),
                    raw_dwg_handle_bits: 0,
                    raw_dwg_version: Some(DxfVersion::AC1032),
                },
            );
            let notes = application_objects(&mut doc);
            assert!(matches!(doc.objects.get(&handle), Some(ObjectType::Unknown { .. })));
            assert_eq!(
                notes,
                [
                    "DWG: 1 objects of types this bridge can't preserve were left out (BLOCKPROPERTIESTABLE × 1); saving over the original file would lose them"
                ]
            );
        }

        /// A record that doesn't split stays as it was and is named, never guessed at.
        #[test]
        fn invalid_object_records_are_rejected() {
            for handle_bits in [-1, 1000] {
                let raw = acadrust::entities::RawRecord { data: vec![0; 8], handle_bits, version: DxfVersion::AC1032 };
                assert!(object_record(&raw, 42).is_err());
            }
            let mut doc = CadDocument::new();
            doc.classes.add_or_update(DxfClass::new("TESTCONTAINER", "xyzDbTestContainer"));
            let handle = Handle::from(0x41u64);
            doc.objects.insert(
                handle,
                ObjectType::Unknown {
                    type_name: "TESTCONTAINER".into(),
                    handle,
                    owner: Handle::from(0x0Cu64),
                    raw_dxf_codes: None,
                    raw_dwg_data: Some(vec![0xFF; 4]),
                    raw_dwg_handle_bits: 1000,
                    raw_dwg_version: Some(DxfVersion::AC1032),
                },
            );
            let notes = application_objects(&mut doc);
            assert!(matches!(doc.objects.get(&handle), Some(ObjectType::Unknown { .. })));
            assert!(notes.iter().any(|n| n.contains("(TESTCONTAINER × 1)")), "{notes:?}");
        }
    }
}

#[cfg(not(no_dwg_bridge))]
pub use native::{
    dwg_to_dxf, dwg_to_dxf_noted, dwg_to_dxf_noted_options, dwg_to_dxf_with, dxf_to_dwg, dxf_to_dwg_as, dxf_to_dwg_kept_as, dxf_to_dwg_kept_noted,
    dxf_to_dwg_noted, dxf_to_dwg_noted_options, dxf_to_dwg_noted_with,
};

/// What saving as DWG left out: how many records of each DXF type (upper case) the DWG writer
/// can't write.
pub type Unwritten = std::collections::BTreeMap<String, usize>;

// Test-only: the stage ("post_process" or "convert") whose guard the current test checks. The
// stage then panics on entry, so a test through the public API shows whether it is guarded.
#[cfg(all(test, not(no_dwg_bridge)))]
thread_local! {
    static PANIC_IN: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}

/// Panics when a test asked for `stage` to fail (see [`PANIC_IN`]); does nothing otherwise.
#[cfg(not(no_dwg_bridge))]
#[allow(clippy::panic)]
fn fail_in_test(stage: &str) {
    #[cfg(not(test))]
    let _ = stage;
    #[cfg(test)]
    assert!(PANIC_IN.with(std::cell::Cell::get) != Some(stage), "test-forced panic in {stage}");
}

/// The error for a DWG version this writer can't create.
#[cfg_attr(no_dwg_bridge, allow(dead_code))]
fn unsupported(version: &str) -> String {
    let list: Vec<&str> = VERSIONS.iter().map(|(_, year)| *year).collect();
    format!("DWG version `{version}` can't be written (this bridge writes {})", list.join(", "))
}

/// Which build has no DWG bridge, for the stubs' errors.
#[cfg(no_dwg_bridge)]
const NO_BRIDGE_BUILD: &str = if cfg!(target_arch = "wasm32") { "web" } else { "FreeBSD aarch64" };

/// There's no worker without a bridge.
#[cfg(no_dwg_bridge)]
pub const WORKER_ARG: &str = "--dwg-worker";
#[cfg(no_dwg_bridge)]
pub fn serve_if_asked() -> Option<i32> {
    None
}
#[cfg(no_dwg_bridge)]
pub fn use_own_worker() {}
#[cfg(no_dwg_bridge)]
pub fn allow_in_process() {}
#[cfg(no_dwg_bridge)]
pub fn decode(bytes: &[u8], limits: Limits) -> Result<(Vec<u8>, Vec<String>), String> {
    dwg_to_dxf_noted(bytes, limits)
}
#[cfg(no_dwg_bridge)]
pub fn decode_options(bytes: &[u8], options: LimitOptions) -> Result<(Vec<u8>, Vec<String>), String> {
    dwg_to_dxf_noted_options(bytes, options)
}
/// This build has no DWG bridge, so this is always an error; `source` and `out` are left alone.
#[cfg(no_dwg_bridge)]
pub fn decode_to<S: std::io::Read + std::io::Seek + Send>(
    _source: S,
    _limits: StreamLimits,
    _out: &mut impl std::io::Write,
    _watch: impl FnMut(StreamProgress) -> std::ops::ControlFlow<()>,
) -> Result<Vec<String>, StreamError> {
    Err(StreamError::Failed(format!("DWG files can't be opened in the {NO_BRIDGE_BUILD} build yet; save as DXF")))
}
#[cfg(no_dwg_bridge)]
pub fn encode_as(dxf: &[u8], version: &str) -> Result<Vec<u8>, String> {
    dxf_to_dwg_as(dxf, version)
}
#[cfg(no_dwg_bridge)]
pub fn encode_noted(dxf: &[u8], version: &str) -> Result<(Vec<u8>, Unwritten), String> {
    dxf_to_dwg_noted(dxf, version)
}
#[cfg(no_dwg_bridge)]
pub fn encode_kept_noted(dxf: &[u8], version: &str, kept: Option<&str>) -> Result<(Vec<u8>, Unwritten), String> {
    match kept {
        Some(kept) => dxf_to_dwg_kept_noted(dxf, version, kept),
        None => dxf_to_dwg_noted(dxf, version),
    }
}
#[cfg(no_dwg_bridge)]
pub fn encode_kept_noted_with(dxf: &[u8], version: &str, kept: Option<&str>, limits: Limits) -> Result<(Vec<u8>, Unwritten), String> {
    dxf_to_dwg_noted_with(dxf, version, kept, limits)
}
#[cfg(no_dwg_bridge)]
pub fn encode_kept_noted_options(dxf: &[u8], version: &str, kept: Option<&str>, options: LimitOptions) -> Result<(Vec<u8>, Unwritten), String> {
    dxf_to_dwg_noted_options(dxf, version, kept, options)
}

#[cfg(no_dwg_bridge)]
pub fn dwg_to_dxf(_bytes: &[u8]) -> Result<Vec<u8>, String> {
    Err(format!("DWG files can't be opened in the {NO_BRIDGE_BUILD} build yet; save as DXF"))
}
#[cfg(no_dwg_bridge)]
pub fn dwg_to_dxf_noted(_bytes: &[u8], _limits: Limits) -> Result<(Vec<u8>, Vec<String>), String> {
    Err(format!("DWG files can't be opened in the {NO_BRIDGE_BUILD} build yet; save as DXF"))
}
#[cfg(no_dwg_bridge)]
pub fn dwg_to_dxf_noted_options(_bytes: &[u8], _options: LimitOptions) -> Result<(Vec<u8>, Vec<String>), String> {
    Err(format!("DWG files can't be opened in the {NO_BRIDGE_BUILD} build yet; save as DXF"))
}
#[cfg(no_dwg_bridge)]
pub fn dwg_to_dxf_with(_bytes: &[u8], _limits: Limits) -> Result<Vec<u8>, String> {
    Err(format!("DWG files can't be opened in the {NO_BRIDGE_BUILD} build yet; save as DXF"))
}
#[cfg(no_dwg_bridge)]
pub fn dxf_to_dwg(_dxf: &[u8]) -> Result<Vec<u8>, String> {
    Err(format!("DWG files can't be written in the {NO_BRIDGE_BUILD} build yet; save as DXF"))
}
#[cfg(no_dwg_bridge)]
pub fn dxf_to_dwg_as(_dxf: &[u8], _version: &str) -> Result<Vec<u8>, String> {
    Err(format!("DWG files can't be written in the {NO_BRIDGE_BUILD} build yet; save as DXF"))
}
#[cfg(no_dwg_bridge)]
pub fn dxf_to_dwg_noted(_dxf: &[u8], _version: &str) -> Result<(Vec<u8>, Unwritten), String> {
    Err(format!("DWG files can't be written in the {NO_BRIDGE_BUILD} build yet; save as DXF"))
}
#[cfg(no_dwg_bridge)]
pub fn dxf_to_dwg_kept_as(_dxf: &[u8], _version: &str, _kept: &str) -> Result<Vec<u8>, String> {
    Err(format!("DWG files can't be written in the {NO_BRIDGE_BUILD} build yet; save as DXF"))
}
#[cfg(no_dwg_bridge)]
pub fn dxf_to_dwg_kept_noted(_dxf: &[u8], _version: &str, _kept: &str) -> Result<(Vec<u8>, Unwritten), String> {
    Err(format!("DWG files can't be written in the {NO_BRIDGE_BUILD} build yet; save as DXF"))
}
#[cfg(no_dwg_bridge)]
pub fn dxf_to_dwg_noted_with(_dxf: &[u8], _version: &str, _kept: Option<&str>, _limits: Limits) -> Result<(Vec<u8>, Unwritten), String> {
    Err(format!("DWG files can't be written in the {NO_BRIDGE_BUILD} build yet; save as DXF"))
}
#[cfg(no_dwg_bridge)]
pub fn dxf_to_dwg_noted_options(_dxf: &[u8], _version: &str, _kept: Option<&str>, _options: LimitOptions) -> Result<(Vec<u8>, Unwritten), String> {
    Err(format!("DWG files can't be written in the {NO_BRIDGE_BUILD} build yet; save as DXF"))
}

#[cfg(test)]
mod tests {
    #[cfg(not(no_dwg_bridge))]
    use std::fmt::Write as _;

    use super::*;

    /// The DXF of an empty drawing, enough for the bridge to make a small DWG.
    #[cfg(not(no_dwg_bridge))]
    const MINIMAL_DXF: &str = "  0\nSECTION\n  2\nHEADER\n  9\n$ACADVER\n  1\nAC1032\n  0\nENDSEC\n  0\nEOF\n";

    /// A `read` of synthetic `/proc` and cgroup files: the text of `path` in `files`, or not found.
    #[cfg(target_os = "linux")]
    fn synthetic<K, V>(files: &std::collections::HashMap<K, V>, path: &std::path::Path) -> std::io::Result<String>
    where
        K: std::borrow::Borrow<str> + std::hash::Hash + Eq,
        V: AsRef<str>,
    {
        path.to_str().and_then(|p| files.get(p)).map(|t| t.as_ref().to_string()).ok_or_else(|| std::io::ErrorKind::NotFound.into())
    }

    /// Makes `stage` panic on the current thread until dropped.
    #[cfg(not(no_dwg_bridge))]
    struct PanicIn;

    #[cfg(not(no_dwg_bridge))]
    impl PanicIn {
        fn at(stage: &'static str) -> Self {
            PANIC_IN.with(|p| p.set(Some(stage)));
            Self
        }
    }

    #[cfg(not(no_dwg_bridge))]
    impl Drop for PanicIn {
        fn drop(&mut self) {
            PANIC_IN.with(|p| p.set(None));
        }
    }

    /// A DXF with a LINE at `handle`, in an otherwise minimal drawing.
    #[cfg(not(no_dwg_bridge))]
    fn line_at(handle: u64) -> String {
        format!(
            "  0\nSECTION\n  2\nHEADER\n  9\n$ACADVER\n  1\nAC1032\n  0\nENDSEC\n  0\nSECTION\n  2\nENTITIES\n  0\nLINE\n  5\n{handle:X}\n  8\n0\n 10\n0\n 20\n0\n 30\n0\n 11\n1\n 21\n1\n 31\n0\n  0\nENDSEC\n  0\nEOF\n"
        )
    }

    /// A record at the top of the handle range is refused by name, in release builds too, where
    /// acadrust's allocator used to wrap and the save renumbered handles (cadcraft#4018). A debug
    /// build failed before the fix only through an overflow panic, so the message is checked.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn a_drawing_without_handle_room_is_refused_by_name() {
        let err = dxf_to_dwg(line_at(u64::MAX).as_bytes()).unwrap_err();
        assert!(err.contains("handles are too close"), "{err}");

        // A file whose highest handle passes the scan, followed by more records without handles
        // than the room left, makes the reader's own allocator wrap. A debug build fails through
        // the reader's overflow panic instead, so the message is only checked in release.
        let mut dxf = line_at(u64::MAX - 0x1800);
        let bare = "  0\nLINE\n  8\n0\n 10\n0\n 20\n0\n 30\n0\n 11\n1\n 21\n1\n 31\n0\n";
        let at = dxf.find("  0\nENDSEC\n  0\nEOF").unwrap();
        dxf.insert_str(at, &bare.repeat(0x2000));
        let err = dxf_to_dwg(dxf.as_bytes()).unwrap_err();
        assert!(cfg!(debug_assertions) || err.contains("handles are too close"), "{err}");
    }

    /// The handle check reads as many group codes as the options allow. A DXF with more is refused
    /// by name and not converted unchecked.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn a_dxf_over_the_group_code_budget_is_not_converted_unchecked() {
        let dxf = line_at(0x100);
        let tags = craft_dxf::parse(dxf.as_bytes()).unwrap();
        let budget = tags.len();
        let convert = |dxf: &[u8], max_tags: usize| {
            let options = LimitOptions { max_tags, ..LimitOptions::fixed(Limits::DEFAULT) };
            dxf_to_dwg_noted_options(dxf, "AC1032", None, options)
        };
        assert!(convert(dxf.as_bytes(), budget).is_ok(), "the budget itself fits");
        let err = convert(dxf.as_bytes(), budget - 1).unwrap_err();
        assert!(err.contains("DXF group codes"), "{err}");
        let err = convert(line_at(u64::MAX).as_bytes(), budget).unwrap_err();
        assert!(err.contains("handles are too close"), "{err}");

        let binary = craft_dxf::write_binary(&tags, true).unwrap();
        assert!(convert(&binary, budget).is_ok(), "the binary DXF fits at the budget");
        let err = convert(&binary, budget - 1).unwrap_err();
        assert!(err.contains("DXF group codes"), "{err}");
    }

    /// The first handle check can't read past a group code spelled with an escape. The reader gets an
    /// older DXF with its escapes decoded and can, so the handles are checked again after that.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn handles_are_checked_after_escaped_group_codes_are_decoded() {
        let convert = |handle: u64| {
            let dxf = line_at(handle).replacen("AC1032", "AC1015", 1).replacen("  8\n0\n", "\\U+0038\n0\n", 1);
            assert!(craft_dxf::parse(dxf.as_bytes()).is_err(), "the escape is no group code before it is decoded");
            dxf_to_dwg_kept_noted(dxf.as_bytes(), "AC1032", "AC1032")
        };
        let err = convert(u64::MAX).unwrap_err();
        assert!(err.contains("handles are too close"), "{err}");
        let (dwg, _) = convert(0xABC).unwrap();
        let back = String::from_utf8(dwg_to_dxf(&dwg).unwrap()).unwrap();
        assert!(back.lines().any(|l| l.trim() == "ABC"), "the reader takes the decoded group code");
    }

    /// Below the headroom a large handle still saves and keeps its value.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn a_large_handle_with_room_keeps_its_value() {
        let handle = u64::MAX - 2 * native::HANDLE_HEADROOM;
        let dwg = dxf_to_dwg(line_at(handle).as_bytes()).unwrap();
        let back = String::from_utf8(dwg_to_dxf(&dwg).unwrap()).unwrap();
        assert!(back.lines().any(|l| l.trim() == format!("{handle:X}")), "handle {handle:X} is not in the reopened DXF");
    }

    /// The public read reports a panic in the post-read fix-ups as an error: this fails if the
    /// `guarded` call around `post_process` is taken out (#2402).
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn reading_a_dwg_survives_a_panic_in_post_processing() {
        let dwg = dxf_to_dwg(MINIMAL_DXF.as_bytes()).unwrap();
        assert!(dwg_to_dxf(&dwg).is_ok(), "the DWG reads without the forced panic");
        let _panic = PanicIn::at("post_process");
        let err = dwg_to_dxf(&dwg).unwrap_err();
        assert!(err.contains("the DWG post-processing failed on this file"), "{err}");
    }

    /// The DXF to DWG conversion reports a panic in its fix-ups as an error, not a crash (#2402).
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn converting_to_dwg_survives_a_panic_in_the_fix_ups() {
        let _panic = PanicIn::at("convert");
        let err = dxf_to_dwg(MINIMAL_DXF.as_bytes()).unwrap_err();
        assert!(err.contains("the DXF to DWG conversion failed on this file"), "{err}");
    }

    /// A 2018 (AC1032) DWG gets the drawing variables dictionary too: ZWCAD 2025's AUDIT reports
    /// one without it as an error.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn an_ac1032_dwg_gets_the_variable_dictionary() {
        let dwg = dxf_to_dwg_as(MINIMAL_DXF.as_bytes(), "AC1032").unwrap();
        assert!(dwg.starts_with(b"AC1032"));
        // acadrust's reader starts every document with an empty dictionary, so the dictionary being
        // there proves nothing: its variables and their values do (review on #4971).
        let back = acadrust::DwgReader::from_stream(std::io::Cursor::new(&dwg)).read().unwrap();
        for (name, value) in [
            ("CMLEADERSTYLE", "Standard"),
            ("CTABLESTYLE", "Standard"),
            ("CANNOSCALE", "1:1"),
            ("DIMASSOC", "2"),
            ("HIDETEXT", "1"),
            ("LAYEREVAL", "0"),
            ("LAYERNOTIFY", "0"),
        ] {
            assert_eq!(back.drawing_variable(name), Some(value), "{name}");
        }
    }

    /// A multileader style written to a 2004 (AC1018) DWG carries the `ACAD_MLEADERVER` xdata
    /// that AutoCAD and ZWCAD write before 2010; without it ZWCAD's AUDIT drops the style and
    /// clears `CMLEADERSTYLE` (#2875). A DXF style has none.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn mleader_styles_carry_their_record_version() {
        let dwg = dxf_to_dwg_as(MINIMAL_DXF.as_bytes(), "AC1018").unwrap();
        let doc = acadrust::DwgReader::from_stream(std::io::Cursor::new(&dwg)).read().unwrap();
        let mut styles = 0;
        for (h, o) in &doc.objects {
            let acadrust::objects::ObjectType::MultiLeaderStyle(s) = o else { continue };
            let record = doc.object_xdata.get(h).and_then(|x| x.get_record("ACAD_MLEADERVER"));
            assert_eq!(record.map(|r| r.values.clone()), Some(vec![acadrust::xdata::XDataValue::Integer16(2)]), "{}", s.name);
            styles += 1;
        }
        assert!(styles > 0);
    }

    /// Styles that already carry the xdata still get its APPID when the document lacks it.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn mleader_version_app_registered_for_styles_with_the_xdata() {
        let mut doc = acadrust::CadDocument::new();
        doc.version = acadrust::DxfVersion::AC1018;
        native::mleader_style_versions(&mut doc);
        doc.app_ids.remove(native::MLEADER_VERSION_APP);
        native::mleader_style_versions(&mut doc);
        assert!(doc.app_ids.contains(native::MLEADER_VERSION_APP));
    }

    /// Every table style row in the DWG points at a text style: the default AC1018 writer
    /// writes a missing handle as null, which ZWCAD's AUDIT reports as invalid (#2871).
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn table_style_rows_get_a_text_style() {
        // The DWG reader fills a null handle in again, so the check is on the document written.
        // A DXF TABLESTYLE names its text style (group 7) without a handle, as CADCraft writes it.
        let read = |dxf: Vec<u8>| acadrust::DxfReader::from_reader(std::io::Cursor::new(dxf)).unwrap().read().unwrap();
        let mut doc = read(acadrust::DxfWriter::new(&read(MINIMAL_DXF.into())).write_to_vec().unwrap());
        native::table_style_text_styles(&mut doc);
        let styles: Vec<_> = doc.text_styles.iter().map(|ts| ts.handle).collect();
        let mut rows = 0;
        for o in doc.objects.values() {
            let acadrust::objects::ObjectType::TableStyle(s) = o else { continue };
            for row in [&s.data_row_style, &s.header_row_style, &s.title_row_style] {
                assert!(row.text_style_handle.is_some_and(|h| styles.contains(&h)), "{}: {:?}", s.name, row.text_style_handle);
                rows += 1;
            }
        }
        assert!(rows > 0);
    }

    /// A row's text style name matches a style's whatever its case, non-ASCII letters included.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn table_style_rows_match_text_style_names_in_any_case() {
        let mut doc = acadrust::CadDocument::new();
        let mut style = acadrust::tables::TextStyle::new(char::from(0xc4u8).to_string());
        style.handle = doc.allocate_handle();
        let wanted = style.handle;
        doc.text_styles.add(style).unwrap();
        for o in doc.objects.values_mut() {
            let acadrust::objects::ObjectType::TableStyle(s) = o else { continue };
            s.data_row_style.text_style_name = char::from(0xe4u8).to_string();
            s.data_row_style.text_style_handle = None;
        }
        native::table_style_text_styles(&mut doc);
        let rows: Vec<_> = doc
            .objects
            .values()
            .filter_map(|o| if let acadrust::objects::ObjectType::TableStyle(s) = o { Some(s.data_row_style.text_style_handle) } else { None })
            .collect();
        assert!(!rows.is_empty() && rows.iter().all(|h| *h == Some(wanted)), "{rows:?}");
    }

    /// The DXF limit grows with the free memory between the fixed default and the cap, and a
    /// 32-bit build keeps the default. Only the limits for the machine carry what they know of
    /// the memory.
    #[test]
    fn the_dxf_limit_follows_the_free_memory_between_the_default_and_the_cap() {
        let wide = cfg!(target_pointer_width = "64");
        let default = LimitOptions::fixed(Limits::DEFAULT);
        let (less, more) = (LimitOptions::for_memory(32 << 30), LimitOptions::for_memory(64 << 30));
        if wide {
            assert!(default.max_dxf_bytes() < less.max_dxf_bytes() && less.max_dxf_bytes() < more.max_dxf_bytes());
        } else {
            assert_eq!((less, more), (default, default), "32-bit: the memory is clamped to the default's 16 GB");
        }
        assert_eq!(LimitOptions::for_memory(2 << 30), default, "less free memory keeps the default");
        assert_eq!(LimitOptions::for_memory(0), default);
        assert_eq!(more.max_dwg_bytes(), Limits::DEFAULT.max_dwg_bytes, "the DWG limit stays");
        let cap = LimitOptions::for_memory(u64::MAX);
        assert_eq!(cap, LimitOptions::for_memory(1 << 40), "however much is free, no more than the cap");
        if wide {
            assert_eq!(cap.max_dxf_bytes() as u64, Limits::MAX_DXF_BYTES);
        } else {
            assert_eq!(cap, default, "32-bit: the cap is the default");
        }
        assert_eq!(LimitOptions::for_memory_in(64 << 30, 32), default, "a 32-bit build keeps the default");
        assert!(LimitOptions::for_machine().memory() != FreeMemory::Fixed && LimitOptions::for_saving().memory() != FreeMemory::Fixed);
        assert!(default.memory() == FreeMemory::Fixed && more.memory() == FreeMemory::Fixed);
        let following = |memory| LimitOptions::following(memory, Work::Open);
        assert_eq!(following(FreeMemory::Set(64 << 30)), LimitOptions { memory: FreeMemory::Set(64 << 30), ..more });
        assert_eq!(following(FreeMemory::Set(1 << 40)).limits(), cap.limits(), "the cap holds for opening");
        assert_eq!(following(FreeMemory::NotRead), LimitOptions { memory: FreeMemory::NotRead, ..default }, "not read: the default");
    }

    #[test]
    fn the_memory_variable_is_a_positive_number_of_gigabytes() {
        assert_eq!(memory_gb(" 12 "), Some(12 << 30));
        assert!(memory_gb("0.5") < memory_gb("1"));
        for bad in ["", "0", "-1", "x", "inf", "NaN", "1e10", "1e-300"] {
            assert_eq!(memory_gb(bad), None, "{bad:?}");
        }
    }

    /// Saving counts the memory the process holds as free too: the drawing being saved is part of
    /// it, and the 16 bytes per byte of DXF count the whole process. A 2 GB rendition opened with
    /// 48 GB free leaves about 24 GB free; saving it gets the limit it opened under, not half. A
    /// set variable is taken as it is, as on opening.
    #[test]
    fn saving_counts_the_memory_the_process_holds() {
        use FreeMemory::{Budget, NotRead, Set};
        let opened = LimitOptions::for_memory(48 << 30);
        assert_eq!(saving_memory(None, Some(24 << 30), Some(24 << 30)), Budget(48 << 30), "a save budget, not free memory");
        let saving = |memory| LimitOptions::following(memory, Work::Save);
        assert_eq!(saving(Budget(48 << 30)).max_dxf_bytes(), opened.max_dxf_bytes());
        assert_eq!(saving(Budget(48 << 30)).memory(), Budget(48 << 30));
        assert_eq!(saving(NotRead).limits(), Limits::DEFAULT);
        assert_eq!(limits_within(1 << 40, most_memory(Work::Save, 32)), Limits::DEFAULT, "a 32-bit build keeps the default");
        let free_only = LimitOptions::for_memory(24 << 30).max_dxf_bytes();
        if cfg!(target_pointer_width = "64") {
            assert!(free_only < opened.max_dxf_bytes(), "the free memory alone gives less");
        } else {
            assert_eq!(free_only, opened.max_dxf_bytes(), "a 32-bit build keeps the default");
        }
        assert_eq!(saving_memory(Some(32 << 30), Some(24 << 30), Some(24 << 30)), Set(32 << 30), "set: as it is");
        assert_eq!(saving_memory(None, Some(24 << 30), None), Budget(24 << 30), "what the process holds unknown: the free memory");
        assert_eq!(saving_memory(None, None, Some(24 << 30)), NotRead, "free memory unknown: the default, as on opening");
        assert_eq!(saving_memory(None, Some(u64::MAX), Some(1 << 30)), Budget(u64::MAX), "no overflow");
    }

    /// Of 10 GB held, 4 are pages of mapped files, which the host's free memory counts and the room of
    /// a cgroup does not.
    #[test]
    fn saving_counts_mapped_files_once() {
        const GB: u64 = 1 << 30;
        let budget = |room: Option<u64>| {
            let (free, held) = tighter_sum(24 * GB, room, Some(10 * GB), Some(6 * GB));
            saving_memory(None, free, held)
        };
        assert_eq!(budget(None), FreeMemory::Budget(30 * GB), "no group limit");
        assert_eq!(budget(Some(8 * GB)), FreeMemory::Budget(18 * GB), "the group leaves less");
        assert_eq!(budget(Some(22 * GB)), FreeMemory::Budget(30 * GB), "less room than the host has free, but not less in all");
        assert_eq!(tighter_sum(24 * GB, None, Some(10 * GB), None), (Some(24 * GB), None), "the overlap is not known: only what is free");
    }

    /// A DXF to save may be as large as the memory holds, past the most a rendition may take.
    #[cfg(target_pointer_width = "64")]
    #[test]
    fn saving_has_no_cap_besides_the_memory() {
        for memory in [FreeMemory::Budget(1 << 40), FreeMemory::Set(1 << 40)] {
            let options = LimitOptions::following(memory, Work::Save);
            assert_eq!(options.max_dxf_bytes() as u64, (1 << 40) / Limits::MEMORY_PER_DXF_BYTE);
            assert!(options.max_dxf_bytes() as u64 > Limits::MAX_DXF_BYTES);
            assert!(options.max_tags() > LimitOptions::for_memory(u64::MAX).max_tags() || configured_tags().is_some());
        }
    }

    /// `MemAvailable` and `VmRSS` come from `/proc` texts, and a cgroup limit on this process's
    /// group or any group above it bounds the free memory: inside a container `/proc/meminfo`
    /// shows the host's.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_free_memory_is_read_from_proc_and_bounded_by_the_cgroup() {
        use std::collections::HashMap;
        use std::path::Path;

        use proc_memory::{Room, cgroup_room, kb_field};

        let meminfo = "MemTotal:       131072000 kB\nMemFree:          1 kB\nMemAvailable:   104857600 kB\n";
        assert_eq!(kb_field(meminfo, "MemAvailable"), Some(100 << 30));
        assert_eq!(kb_field("MemTotal:       131072000 kB\n", "MemAvailable"), None);
        assert_eq!(kb_field("MemAvailable:   lots\n", "MemAvailable"), None);
        assert_eq!(kb_field("Name:\tcraft\nVmRSSx:\t1 kB\nVmRSS:\t    2048 kB\n", "VmRSS"), Some(2 << 20));

        let mount = Path::new("/sys/fs/cgroup");
        let dir = Path::new("/sys/fs/cgroup/app.slice/run-1.scope");
        // The scope has no limit and its slice leaves 2 GB; the root group has no memory.max.
        let mut files: HashMap<&str, &str> = [
            ("/sys/fs/cgroup/app.slice/run-1.scope/memory.max", "max\n"),
            ("/sys/fs/cgroup/app.slice/run-1.scope/memory.current", "1073741824\n"),
            ("/sys/fs/cgroup/app.slice/memory.max", "10737418240\n"),
            ("/sys/fs/cgroup/app.slice/memory.current", "8589934592\n"),
        ]
        .into();
        let room = |files: &HashMap<&str, &str>| cgroup_room(dir, mount, true, |p| synthetic(files, p));
        assert_eq!(room(&files), Room::Left(2 << 30));
        // The file cache is not credited back: a large inactive_file in memory.stat adds no room,
        // so the room is the same with and without it.
        let mut with_cache = files.clone();
        with_cache.insert("/sys/fs/cgroup/app.slice/memory.stat", "anon 1073741824\nfile 7516192768\ninactive_file 6442450944\n");
        assert_eq!(room(&with_cache), Room::Left(2 << 30), "a large inactive_file does not increase room");
        // A limited group whose usage can't be read has no room that can be established, rather
        // than the whole of its limit: a missing usage file is not an empty group.
        let mut unread = files.clone();
        unread.insert("/sys/fs/cgroup/app.slice/run-1.scope/memory.max", "4294967296\n");
        unread.remove("/sys/fs/cgroup/app.slice/run-1.scope/memory.current");
        assert_eq!(room(&unread), Room::Unknown, "a finite limit with unreadable usage");
        files.insert("/sys/fs/cgroup/other.slice/memory.max", "max\n");
        let read = |p: &Path| synthetic(&files, p);
        assert_eq!(cgroup_room(Path::new("/sys/fs/cgroup/other.slice"), mount, true, read), Room::Unlimited, "no limit anywhere");
        // A root group that does have a memory.max (the root of a cgroup namespace, which is
        // another group on the host) is counted like any other.
        let over: HashMap<&str, &str> = [("/sys/fs/cgroup/memory.max", "100"), ("/sys/fs/cgroup/memory.current", "200")].into();
        assert_eq!(cgroup_room(mount, mount, true, |p| synthetic(&over, p)), Room::Left(0), "over its limit");
    }

    /// A non-root group whose limit can't be read leaves the room unknown rather than unlimited: a
    /// missing `memory.max` counts as no limit only at the root group or where the group's
    /// `cgroup.controllers` shows it has no memory controller, one that is there but can't be read
    /// never does, and a `memory.max` that is neither `max` nor a number is unknown too.
    #[cfg(target_os = "linux")]
    #[test]
    fn an_unreadable_group_limit_leaves_the_room_unknown() {
        use std::collections::HashMap;
        use std::io;
        use std::path::Path;

        use proc_memory::{Room, cgroup_room};

        let mount = Path::new("/sys/fs/cgroup");
        let dir = Path::new("/sys/fs/cgroup/app.slice/run-1.scope");
        // The slice leaves 2 GB, the scope has no limit of its own, and the root has no memory.max.
        let base: HashMap<&str, &str> = [
            ("/sys/fs/cgroup/app.slice/run-1.scope/memory.max", "max\n"),
            ("/sys/fs/cgroup/app.slice/memory.max", "10737418240\n"),
            ("/sys/fs/cgroup/app.slice/memory.current", "8589934592\n"),
        ]
        .into();
        let room = |files: &HashMap<&str, &str>, whole: bool| cgroup_room(dir, mount, whole, |p| synthetic(files, p));
        assert_eq!(room(&base, true), Room::Left(2 << 30), "the root group without memory.max");

        // The scope's memory.max is gone: unknown, unless the scope has no memory controller.
        let mut gone = base.clone();
        gone.remove("/sys/fs/cgroup/app.slice/run-1.scope/memory.max");
        assert_eq!(room(&gone, true), Room::Unknown, "no memory.max and no cgroup.controllers");
        gone.insert("/sys/fs/cgroup/app.slice/run-1.scope/cgroup.controllers", "cpu memory pids\n");
        assert_eq!(room(&gone, true), Room::Unknown, "the memory controller is on, but memory.max can't be read");
        gone.insert("/sys/fs/cgroup/app.slice/run-1.scope/cgroup.controllers", "cpu pids\n");
        assert_eq!(room(&gone, true), Room::Left(2 << 30), "no memory controller: no limit of its own");
        gone.insert("/sys/fs/cgroup/app.slice/run-1.scope/cgroup.controllers", "");
        assert_eq!(room(&gone, true), Room::Left(2 << 30), "no controller at all");
        // A memory.max that is there but can't be read is a limit that can't be read, whatever
        // cgroup.controllers says.
        let mut denied = base.clone();
        denied.insert("/sys/fs/cgroup/app.slice/run-1.scope/cgroup.controllers", "cpu pids\n");
        let scope_max = Path::new("/sys/fs/cgroup/app.slice/run-1.scope/memory.max");
        let room_denied =
            cgroup_room(dir, mount, true, |p| if p == scope_max { Err(io::ErrorKind::PermissionDenied.into()) } else { synthetic(&denied, p) });
        assert_eq!(room_denied, Room::Unknown, "an unreadable memory.max");

        // A memory.max that is neither `max` nor a number is no limit that can be used.
        let mut garbled = base.clone();
        garbled.insert("/sys/fs/cgroup/app.slice/run-1.scope/memory.max", "lots\n");
        assert_eq!(room(&garbled, true), Room::Unknown, "an unparsable memory.max");

        // The mount point of a subtree mount is a group like any other, not the root: without a
        // memory.max it is unknown, while the root of the whole hierarchy has none to read.
        let unlimited: HashMap<&str, &str> =
            [("/sys/fs/cgroup/app.slice/run-1.scope/memory.max", "max\n"), ("/sys/fs/cgroup/app.slice/memory.max", "max\n")].into();
        assert_eq!(room(&unlimited, true), Room::Unlimited, "the root group without memory.max");
        assert_eq!(room(&unlimited, false), Room::Unknown, "a subtree mount point without memory.max");
    }

    /// The process's cgroup v2 group is placed under the cgroup2 mount that holds it: the
    /// conventional mount, a subtree mount, an escaped mount point and a mount that holds another
    /// group come out as the kernel lays them out. A group no cgroup2 mount holds is unresolved,
    /// and only the process with no cgroup v2 membership keeps the no-group answer.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_process_group_is_placed_in_the_mounted_cgroup2_hierarchy() {
        use std::collections::HashMap;
        use std::path::{Path, PathBuf};

        use proc_memory::{Location, Room, cgroup_room, locate};

        let placed = |dir: &str, mount: &str, whole: bool| Location::Mounted { dir: PathBuf::from(dir), mount: PathBuf::from(mount), whole };
        let conventional = "25 21 0:24 / /sys/fs/cgroup rw,nosuid shared:8 - cgroup2 cgroup2 rw,nsdelegate\n\
                            26 25 0:22 / /sys/fs/cgroup/memory rw shared:9 - cgroup memory rw,memory\n";
        assert_eq!(locate("0::/app.slice/run-1.scope\n", conventional), placed("/sys/fs/cgroup/app.slice/run-1.scope", "/sys/fs/cgroup", true));
        assert_eq!(locate("12:memory:/old\n", conventional), Location::NoV2, "cgroup v1 only: no membership to place");
        // A subtree mount holds only the groups below its root, and the root itself is its point.
        let subtree = "40 25 0:30 /app.slice /mnt/app rw,relatime - cgroup2 cgroup2 rw\n";
        assert_eq!(locate("0::/app.slice/run-1.scope\n", subtree), placed("/mnt/app/run-1.scope", "/mnt/app", false));
        assert_eq!(locate("0::/app.slice\n", subtree), placed("/mnt/app", "/mnt/app", false));
        // The escaped space in a mount point is read as one, so the directory has the space.
        let escaped = "41 25 0:31 / /mnt/my\\040cgroup rw - cgroup2 cgroup2 rw\n";
        assert_eq!(locate("0::/app.slice\n", escaped), placed("/mnt/my cgroup/app.slice", "/mnt/my cgroup", true));
        // A cgroup2 mount that doesn't hold the group is passed over for the one that does.
        let several = format!("40 25 0:30 /other /mnt/other rw - cgroup2 cgroup2 rw\n{conventional}");
        assert_eq!(locate("0::/app.slice\n", &several), placed("/sys/fs/cgroup/app.slice", "/sys/fs/cgroup", true));
        // Where a subtree mount and the whole hierarchy both hold the group, the whole one is used
        // whichever comes first, so the groups above the subtree's root are walked too.
        let subtree_first = format!("{subtree}{conventional}");
        let subtree_last = format!("{conventional}{subtree}");
        for mountinfo in [&subtree_first, &subtree_last] {
            assert_eq!(
                locate("0::/app.slice/run-1.scope\n", mountinfo),
                placed("/sys/fs/cgroup/app.slice/run-1.scope", "/sys/fs/cgroup", true),
                "{mountinfo}"
            );
        }
        // Of two subtree mounts, the one with the shorter root.
        let nested = "40 25 0:30 /a/b /mnt/b rw - cgroup2 cgroup2 rw\n41 25 0:30 /a /mnt/a rw - cgroup2 cgroup2 rw\n";
        assert_eq!(locate("0::/a/b/c\n", nested), placed("/mnt/a/b/c", "/mnt/a", false));
        // A group the mounts can't hold is unresolved: no mount, a group outside a subtree's root,
        // or only a cgroup v1 mount.
        assert_eq!(locate("0::/app.slice\n", ""), Location::Unresolved, "no cgroup2 mount");
        assert_eq!(locate("0::/other\n", subtree), Location::Unresolved, "outside the subtree mount's root");
        assert_eq!(locate("0::/x\n", "26 25 0:22 / /sys/fs/cgroup/memory rw - cgroup memory rw,memory\n"), Location::Unresolved);
        // The walk stops at the mount point: a limit above it is not in this hierarchy, so it is
        // not read or counted.
        let above: HashMap<&str, &str> = [
            ("/mnt/app/run-1.scope/memory.max", "max"),
            ("/mnt/app/run-1.scope/memory.current", "1073741824"),
            ("/mnt/app/memory.max", "max"),
            ("/mnt/memory.max", "1048576"),
            ("/mnt/memory.current", "0"),
        ]
        .into();
        let room = cgroup_room(Path::new("/mnt/app/run-1.scope"), Path::new("/mnt/app"), false, |p| synthetic(&above, p));
        assert_eq!(room, Room::Unlimited, "the group above the mount point is not seen");
    }

    /// The free memory from synthetic `/proc` and cgroup files: a limit above a subtree mount's root
    /// bounds it whichever order the mounts are listed in, and a membership, mount or group limit
    /// that can't be read leaves it unknown instead of the host's `MemAvailable`. Only a process
    /// with no cgroup v2 membership, or with no limit in its readable groups, gets the host's.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_free_memory_is_unknown_where_the_cgroup_limits_cant_be_read() {
        use std::collections::HashMap;

        use proc_memory::free_in;

        let conventional = "25 21 0:24 / /sys/fs/cgroup rw,nosuid shared:8 - cgroup2 cgroup2 rw,nsdelegate\n";
        let subtree = "40 25 0:30 /user.slice/app.slice /mnt/app rw,relatime - cgroup2 cgroup2 rw\n";
        let subtree_first = format!("{subtree}{conventional}");
        let subtree_last = format!("{conventional}{subtree}");
        // The host has 100 GB available; user.slice, above the subtree mount's root, leaves 1 GB.
        let files = |mountinfo: &str| -> HashMap<String, String> {
            [
                ("/proc/meminfo", "MemAvailable:   104857600 kB\n"),
                ("/proc/self/cgroup", "0::/user.slice/app.slice/run-1.scope\n"),
                ("/proc/self/mountinfo", mountinfo),
                ("/sys/fs/cgroup/user.slice/app.slice/run-1.scope/memory.max", "max\n"),
                ("/sys/fs/cgroup/user.slice/app.slice/memory.max", "max\n"),
                ("/sys/fs/cgroup/user.slice/memory.max", "4294967296\n"),
                ("/sys/fs/cgroup/user.slice/memory.current", "3221225472\n"),
                ("/mnt/app/run-1.scope/memory.max", "max\n"),
                ("/mnt/app/memory.max", "max\n"),
            ]
            .into_iter()
            .map(|(p, t)| (p.to_string(), t.to_string()))
            .collect()
        };
        let free = |files: &HashMap<String, String>| free_in(|p| synthetic(files, p));
        for mountinfo in [&subtree_first, &subtree_last] {
            assert_eq!(free(&files(mountinfo)), Some(1 << 30), "the limit above the subtree's root counts: {mountinfo}");
        }
        assert_eq!(free(&files(subtree)), Some(100 << 30), "only the subtree mount: the groups above it aren't seen");

        // An unreadable membership is not the absence of one.
        let mut unread = files(&subtree_first);
        unread.remove("/proc/self/cgroup");
        assert_eq!(free(&unread), None, "unreadable /proc/self/cgroup");
        // Only cgroup v1: no group bounds the process here.
        let mut v1 = files(&subtree_first);
        v1.insert("/proc/self/cgroup".into(), "4:memory:/user.slice\n".into());
        assert_eq!(free(&v1), Some(100 << 30), "no cgroup v2 membership");
        // A cgroup v2 membership with no mountinfo to place it in is unresolved.
        let mut no_mounts = files(&subtree_first);
        no_mounts.remove("/proc/self/mountinfo");
        assert_eq!(free(&no_mounts), None, "unreadable /proc/self/mountinfo");
        // A non-root group's memory.max that can't be read, with its memory controller on.
        let mut gone = files(&subtree_first);
        gone.remove("/sys/fs/cgroup/user.slice/app.slice/memory.max");
        gone.insert("/sys/fs/cgroup/user.slice/app.slice/cgroup.controllers".into(), "cpu memory pids\n".into());
        assert_eq!(free(&gone), None, "a non-root group's limit can't be read");
        gone.insert("/sys/fs/cgroup/user.slice/app.slice/cgroup.controllers".into(), "cpu pids\n".into());
        assert_eq!(free(&gone), Some(1 << 30), "a group without the memory controller has no limit of its own");
    }

    /// The top of a whole cgroup2 mount is the root group only outside a cgroup namespace: inside
    /// one it is the namespace's root, another group on the host, with a limit of its own. So a
    /// `memory.max` there bounds the free memory, one that is there but can't be read leaves it
    /// unknown, and only one that isn't there is the root group's absence of a limit.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_namespace_root_limit_bounds_the_free_memory_and_an_unreadable_one_leaves_it_unknown() {
        use std::collections::HashMap;
        use std::io;
        use std::path::Path;

        use proc_memory::free_in;

        // The host has 100 GB available; the namespace's root, the top of the mount, leaves 1 GB.
        let mut files: HashMap<&str, &str> = [
            ("/proc/meminfo", "MemAvailable:   104857600 kB\n"),
            ("/proc/self/cgroup", "0::/app.scope\n"),
            ("/proc/self/mountinfo", "25 21 0:24 / /sys/fs/cgroup rw,nosuid shared:8 - cgroup2 cgroup2 rw,nsdelegate\n"),
            ("/sys/fs/cgroup/app.scope/memory.max", "max\n"),
            ("/sys/fs/cgroup/memory.max", "4294967296\n"),
            ("/sys/fs/cgroup/memory.current", "3221225472\n"),
        ]
        .into();
        let free = |files: &HashMap<&str, &str>, unreadable: Option<&str>| {
            free_in(|p| if Some(p) == unreadable.map(Path::new) { Err(io::ErrorKind::PermissionDenied.into()) } else { synthetic(files, p) })
        };
        assert_eq!(free(&files, None), Some(1 << 30), "the namespace root's finite limit");
        assert_eq!(free(&files, Some("/sys/fs/cgroup/memory.max")), None, "the namespace root's limit can't be read");
        assert_eq!(free(&files, Some("/sys/fs/cgroup/memory.current")), None, "the namespace root's usage can't be read");
        // The root group of the whole hierarchy has no memory.max: no limit, so the host's.
        files.remove("/sys/fs/cgroup/memory.max");
        files.remove("/sys/fs/cgroup/memory.current");
        assert_eq!(free(&files, None), Some(100 << 30), "the root group, without memory.max");
    }

    /// Both directions take the limit they are given. An exceeded limit that came from the free
    /// memory says so and names the variable; a fixed one, or the cap, still says the file is
    /// probably damaged.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn an_exceeded_limit_says_whether_memory_ran_short() {
        let dxf = MINIMAL_DXF.as_bytes();
        let fixed = LimitOptions::fixed(Limits { max_dxf_bytes: dxf.len() - 1, ..Limits::DEFAULT });
        let err = dxf_to_dwg_noted_options(dxf, "AC1032", None, fixed).unwrap_err();
        assert!(err.contains("larger than the") && !err.contains(MEMORY_ENV), "{err}");
        // A 32-bit build's limit is always the default, so it never shows the note.
        let shown = cfg!(target_pointer_width = "64");
        let err = dxf_to_dwg_noted_options(dxf, "AC1032", None, LimitOptions { memory: FreeMemory::Read(32 << 30), ..fixed }).unwrap_err();
        assert_eq!(err.contains("of free memory allows"), shown, "{err}");
        assert_eq!(err.contains(MEMORY_ENV), shown, "{err}");
        let at_limit = LimitOptions::fixed(Limits { max_dxf_bytes: dxf.len(), ..Limits::DEFAULT });
        assert!(dxf_to_dwg_noted_options(dxf, "AC1032", None, at_limit).is_ok(), "at the limit");

        // Smaller than the text and the binary rendition, so the binary retry is refused too.
        let dwg = dxf_to_dwg(dxf).unwrap();
        let small = LimitOptions::fixed(Limits { max_dxf_bytes: 64, ..Limits::DEFAULT });
        let err = dwg_to_dxf_noted_options(&dwg, small).unwrap_err();
        assert!(err.contains("probably damaged") && !err.contains(MEMORY_ENV), "{err}");
        let err = dwg_to_dxf_noted_options(&dwg, LimitOptions { memory: FreeMemory::NotRead, ..small }).unwrap_err();
        if shown {
            assert!(err.contains("as binary DXF too; free memory isn't read") && err.contains(MEMORY_ENV) && !err.contains("damaged"), "{err}");
        } else {
            assert!(err.contains("probably damaged") && !err.contains(MEMORY_ENV), "{err}");
        }
        let at_cap = LimitOptions { memory: FreeMemory::Read(u64::MAX), ..small };
        assert!(dwg_to_dxf_noted_options(&dwg, at_cap).unwrap_err().contains("probably damaged"), "at the cap the size is what's wrong");
    }

    /// With no valid operator budget, the derived budget is the reader's default at or below the
    /// default DXF byte limit, and never below it, whatever the byte limit is.
    #[test]
    fn the_derived_tag_budget_is_the_default_up_to_the_default_byte_limit() {
        let default = Limits::DEFAULT.max_dxf_bytes;
        assert_eq!(tag_budget(default, None), READER_DEFAULT_TAGS, "the default byte limit keeps the default budget");
        assert_eq!(tag_budget(default - 1, None), READER_DEFAULT_TAGS, "below the default byte limit");
        assert_eq!(tag_budget(0, None), READER_DEFAULT_TAGS, "an empty limit keeps it too");
    }

    /// Above the default byte limit the derived budget grows in proportion, and it never shrinks as
    /// the byte limit grows.
    #[test]
    fn the_derived_tag_budget_grows_in_proportion_above_the_default_byte_limit() {
        let default = Limits::DEFAULT.max_dxf_bytes;
        assert!(tag_budget(2 * default, None) > READER_DEFAULT_TAGS, "a larger byte limit gets more tags");
        assert_eq!(tag_budget(2 * default, None), 2 * tag_budget(default, None), "twice the bytes, twice the tags");
        assert!(tag_budget(2 * default + 1, None) >= tag_budget(2 * default, None), "never shrinks as the limit grows");
    }

    /// At the largest DXF limit ([`Limits::MAX_DXF_BYTES`]) the derived budget is the default scaled by
    /// the same ratio, where the platform can hold that limit at all.
    #[test]
    fn the_cap_sized_byte_limit_scales_the_default_budget() {
        if let Ok(cap) = usize::try_from(Limits::MAX_DXF_BYTES) {
            let ratio = cap / Limits::DEFAULT.max_dxf_bytes;
            assert_eq!(tag_budget(cap, None), READER_DEFAULT_TAGS * ratio, "the cap's budget is the default times the ratio");
            assert!(tag_budget(cap, None) > tag_budget(Limits::DEFAULT.max_dxf_bytes, None));
        }
    }

    /// A valid lower operator budget is a real cap: it is used at any byte limit, and it does not
    /// raise to the derived figure the larger byte limit would give.
    #[test]
    fn a_lower_operator_budget_is_a_real_cap() {
        let lower = READER_DEFAULT_TAGS / 4;
        let large = 2 * Limits::DEFAULT.max_dxf_bytes;
        assert_eq!(tag_budget(Limits::DEFAULT.max_dxf_bytes, Some(lower)), lower, "at the default byte limit");
        assert_eq!(tag_budget(large, Some(lower)), lower, "at a larger byte limit");
        assert!(lower < tag_budget(large, None), "the derived budget for that limit would be higher");
    }

    /// A valid higher operator budget is kept as it is at every byte limit.
    #[test]
    fn a_higher_operator_budget_is_kept() {
        let higher = 2 * READER_DEFAULT_TAGS;
        for bytes in [0, Limits::DEFAULT.max_dxf_bytes, 2 * Limits::DEFAULT.max_dxf_bytes] {
            assert_eq!(tag_budget(bytes, Some(higher)), higher, "{bytes} bytes");
        }
    }

    /// An operator who sets `CADCRAFT_MAX_DXF_TAGS` to the default figure has configured it: at a larger
    /// byte limit that figure stays, where the unconfigured budget scales.
    #[test]
    fn an_explicitly_configured_default_budget_is_not_scaled() {
        let large = 2 * Limits::DEFAULT.max_dxf_bytes;
        assert_eq!(tag_budget(large, Some(READER_DEFAULT_TAGS)), READER_DEFAULT_TAGS, "configured: kept");
        assert!(tag_budget(large, None) > READER_DEFAULT_TAGS, "unconfigured: scales");
    }

    /// A hand-built byte limit at the top of `usize` saturates the derived budget without overflow or
    /// panic, and the budget still never shrinks as the limit grows.
    #[test]
    fn a_huge_byte_limit_saturates_without_overflow() {
        let huge = tag_budget(usize::MAX, None);
        assert!(huge >= tag_budget(2 * Limits::DEFAULT.max_dxf_bytes, None), "still grows with the limit");
        assert!(tag_budget(usize::MAX - 1, None) <= huge, "never shrinks at the top");
        assert_eq!(tag_budget(usize::MAX, Some(7)), 7, "an operator budget is kept at any byte limit");
    }

    /// The options carry the budget of their byte limit: the operator's valid budget when there is one,
    /// else the derived budget. With none set, the default options keep `craft_dxf::MAX_TAGS`.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn the_options_tag_budget_follows_their_byte_limit() {
        let configured = craft_dxf::configured_max_tags();
        let default = LimitOptions::fixed(Limits::DEFAULT);
        assert_eq!(default.max_tags(), tag_budget(Limits::DEFAULT.max_dxf_bytes, configured), "the default byte limit's budget");
        if configured.is_none() {
            assert_eq!(default.max_tags(), craft_dxf::MAX_TAGS, "no valid operator budget: the default is unchanged");
        }
        let cap = LimitOptions::for_memory(u64::MAX);
        assert_eq!(cap.max_tags(), tag_budget(cap.max_dxf_bytes(), configured), "the cap's budget follows its byte limit");
        if configured.is_none() && cfg!(target_pointer_width = "64") {
            assert!(cap.max_tags() > default.max_tags(), "more bytes, more tags");
        }
    }

    /// `Limits` has the two fields it had before memory limits, so a struct literal of exactly those
    /// fields still builds, and it passes through the entry points that take a `Limits`, as a fixed
    /// limit: an exceeded limit says the file is probably damaged, not that memory ran short.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn limits_with_the_two_original_fields_still_pass_through_the_entry_points() {
        let limits = Limits { max_dwg_bytes: 4, max_dxf_bytes: 1 << 30 };
        let err = dwg_to_dxf_with(b"AC1032 longer than four bytes", limits).unwrap_err();
        assert!(err.contains("larger than the") && !err.contains(MEMORY_ENV), "{err}");
        let dxf = MINIMAL_DXF.as_bytes();
        let limits = Limits { max_dwg_bytes: 512 << 20, max_dxf_bytes: dxf.len() - 1 };
        let err = dxf_to_dwg_noted_with(dxf, "AC1032", None, limits).unwrap_err();
        assert!(err.contains("larger than the") && !err.contains(MEMORY_ENV), "{err}");
    }

    /// The note says what was known of the memory: read, set with the variable, under the least
    /// any limit assumes, or not read. None for a fixed limit, at the cap, or in a 32-bit build,
    /// whose limit is always the default.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn the_memory_note_says_what_was_known() {
        use FreeMemory::{Budget, Fixed, NotRead, Read, Set};
        use native::{memory_note, memory_note_in};
        // Only a save has a budget.
        let work = |memory| if matches!(memory, Budget(_)) { Work::Save } else { Work::Open };
        let note = |memory| memory_note_in(memory, work(memory), 64).unwrap_or_default();
        assert!(note(Read(32 << 30)).starts_with("that is as much as the 32.0 GB of free memory allows"), "{}", note(Read(32 << 30)));
        assert!(note(Set(32 << 30)).starts_with(&format!("that is as much as the 32.0 GB set in {MEMORY_ENV} allows")), "{}", note(Set(32 << 30)));
        assert!(note(Read(4 << 30)).starts_with("only 4.0 GB of memory is free, less than the 16.0 GB"), "{}", note(Read(4 << 30)));
        assert!(note(Set(4 << 30)).starts_with(&format!("{MEMORY_ENV} sets 4.0 GB, less than the 16.0 GB")), "{}", note(Set(4 << 30)));
        assert!(note(NotRead).starts_with("free memory isn't read on this system, so this limit assumes 16.0 GB"), "{}", note(NotRead));
        assert!(note(Budget(32 << 30)).starts_with("that is as much as the 32.0 GB a save may take"), "{}", note(Budget(32 << 30)));
        assert!(
            note(Budget(4 << 30)).starts_with("a save may take only 4.0 GB (the free memory plus what this process holds), less than the 16.0 GB"),
            "{}",
            note(Budget(4 << 30))
        );
        for none in [Fixed, Read(128 << 30), Set(u64::MAX), Budget(u64::MAX)] {
            assert_eq!(memory_note_in(none, work(none), 64), None, "{none:?}");
        }
        for memory in [NotRead, Read(4 << 30), Read(32 << 30), Set(32 << 30), Budget(32 << 30)] {
            assert_eq!(memory_note_in(memory, work(memory), 32), None, "32-bit: {memory:?}");
        }
        // Only opening names the figure past which more memory doesn't help.
        for memory in [NotRead, Set(4 << 30), Set(32 << 30)] {
            assert!(note(memory).ends_with(" (up to 128.0 GB)"), "{}", note(memory));
            let saving = memory_note_in(memory, Work::Save, 64).unwrap_or_default();
            assert!(!saving.is_empty() && !saving.contains("up to"), "{saving}");
        }
        if cfg!(target_pointer_width = "64") {
            let saving = LimitOptions::following(Budget(1 << 40), Work::Save);
            assert!(memory_note(saving, Work::Save).unwrap_or_default().starts_with("that is as much as the 1024.0 GB a save may take"));
            let opening = LimitOptions::following(Read(1 << 40), Work::Open);
            assert_eq!(memory_note(opening, Work::Save), None, "a save that stops at the cap of opening");
            for memory in [Set(128 << 30), Budget((128 << 30) + 1)] {
                let at_cap = LimitOptions::following(memory, Work::Save);
                assert!(memory_note(at_cap, Work::Save).is_some(), "a save whose memory gives the same limit as the cap: {memory:?}");
            }
        }
    }

    /// On macOS and Windows the limits follow the memory that is read. On Linux a cgroup can leave it
    /// unknown, and the tests of the synthetic `/proc` files cover the reading.
    #[test]
    #[cfg(any(target_os = "macos", windows))]
    fn the_limits_follow_the_free_memory_of_this_system() {
        if set_memory().is_some() {
            return;
        }
        assert!(matches!(LimitOptions::for_machine().memory(), FreeMemory::Read(_)));
        assert!(matches!(LimitOptions::for_saving().memory(), FreeMemory::Budget(budget) if budget > 0));
    }

    #[test]
    fn detects_magic() {
        assert!(is_dwg(b"AC1032\0\0\0\0"));
        assert!(!is_dwg(b"  0\r\nSECTION"));
        assert_eq!(version(b"AC1018xxxx").as_deref(), Some("AC1018"));
    }

    /// A DXF with ROMANS as `$TEXTSTYLE` gives a DWG whose current text style is ROMANS, not
    /// Standard: the DXF names the style, and the handle read with it was Standard's (#1650).
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn current_text_style_reaches_the_dwg() {
        let header = "  0\nSECTION\n  2\nHEADER\n  9\n$ACADVER\n  1\nAC1032\n  9\n$TEXTSTYLE\n  7\nROMANS\n  0\nENDSEC\n";
        let style = "  0\nSTYLE\n  5\n1F0\n100\nAcDbSymbolTableRecord\n100\nAcDbTextStyleTableRecord\n  2\nROMANS\n 70\n0\n";
        let style = format!("{style} 40\n0\n 41\n1\n 50\n0\n 71\n0\n 42\n2.5\n  3\nromans.shx\n  4\n\n");
        let dxf = format!("{header}  0\nSECTION\n  2\nTABLES\n  0\nTABLE\n  2\nSTYLE\n 70\n1\n{style}  0\nENDTAB\n  0\nENDSEC\n  0\nEOF\n");
        let dwg = dxf_to_dwg(dxf.as_bytes()).unwrap();
        let doc = acadrust::DwgReader::from_stream(std::io::Cursor::new(&dwg)).read().unwrap();
        let romans = doc.text_styles.iter().find(|ts| ts.name == "ROMANS").map(|ts| ts.handle);
        assert!(romans.is_some(), "ROMANS is missing from the DWG");
        assert_eq!(Some(doc.header.current_text_style_handle), romans);
    }

    /// What a table style gives one of its rows, written out by hand for
    /// `table_style_row_cell_styles_keep_the_style`: the six edges as (grid mask, hidden in the
    /// source, line weight, colour index) in the order top, horizontal inside, bottom, left,
    /// vertical inside, right; the fill (enabled, colour index), text style, alignment, height and
    /// text colour index; and what the DWG row carries besides.
    #[cfg(not(no_dwg_bridge))]
    struct StyleRow {
        name: &'static str,
        edges: [(i32, bool, i16, i16); 6],
        fill: (bool, i16),
        text_style: &'static str,
        alignment: acadrust::objects::CellAlignment,
        height: f64,
        text_colour: i16,
        merge_flags: i32,
        style_type: i32,
    }

    /// The three rows' values; every edge differs from every other, in the rows and between them.
    #[cfg(not(no_dwg_bridge))]
    fn style_rows() -> [StyleRow; 3] {
        use acadrust::objects::CellAlignment;
        [
            StyleRow {
                name: "_TITLE",
                edges: [(1, false, 5, 11), (2, true, 9, 12), (4, false, 13, 13), (8, true, 15, 14), (16, false, 18, 15), (32, true, 20, 16)],
                fill: (true, 30),
                text_style: "Standard",
                alignment: CellAlignment::TopCenter,
                height: 0.5,
                text_colour: 1,
                merge_flags: 0x8000,
                style_type: 1,
            },
            StyleRow {
                name: "_HEADER",
                edges: [(1, true, 25, 21), (2, false, 30, 22), (4, true, 35, 23), (8, false, 40, 24), (16, true, 50, 25), (32, false, 53, 26)],
                fill: (false, 40),
                text_style: "ROMANS",
                alignment: CellAlignment::MiddleRight,
                height: 0.3,
                text_colour: 3,
                merge_flags: 0,
                style_type: 1,
            },
            StyleRow {
                name: "_DATA",
                edges: [(1, false, 60, 31), (2, true, 70, 32), (4, true, 80, 33), (8, false, 90, 34), (16, true, 100, 35), (32, false, 106, 36)],
                fill: (true, 50),
                text_style: "Standard",
                alignment: CellAlignment::BottomLeft,
                height: 0.2,
                text_colour: 5,
                merge_flags: 0,
                style_type: 2,
            },
        ]
    }

    /// Gives a table style the margins and the three rows' values.
    #[cfg(not(no_dwg_bridge))]
    fn give_style_rows(s: &mut acadrust::objects::TableStyle, rows: &[StyleRow]) {
        use acadrust::types::{Color, LineWeight};
        // Different margins each way, so a swapped pair shows.
        s.horizontal_margin = 1.0;
        s.vertical_margin = 0.25;
        for r in rows {
            let row = match r.name {
                "_TITLE" => &mut s.title_row_style,
                "_HEADER" => &mut s.header_row_style,
                _ => &mut s.data_row_style,
            };
            for &(mask, hidden, weight, colour) in &r.edges {
                let b = match mask {
                    1 => &mut row.top_border,
                    2 => &mut row.horizontal_inside_border,
                    4 => &mut row.bottom_border,
                    8 => &mut row.left_border,
                    16 => &mut row.vertical_inside_border,
                    _ => &mut row.right_border,
                };
                b.is_invisible = hidden;
                b.line_weight = LineWeight::Value(weight);
                b.color = Color::from_index(colour);
            }
            row.fill_enabled = r.fill.0;
            row.fill_color = Color::from_index(r.fill.1);
            row.text_style_name = r.text_style.to_string();
            row.text_style_handle = None;
            row.alignment = r.alignment;
            row.text_height = r.height;
            row.text_color = Color::from_index(r.text_colour);
        }
    }

    /// Asserts a DWG table style row has what `want` says; `tag` names it in a failure.
    #[cfg(not(no_dwg_bridge))]
    fn assert_style_row(
        tag: &str,
        row: &acadrust::objects::NamedTableCellStyle,
        want: &StyleRow,
        text_styles: &acadrust::tables::Table<acadrust::tables::TextStyle>,
    ) {
        use acadrust::objects::TableBorderType;
        use acadrust::types::{Color, LineWeight};
        let c = &row.cell_style;
        assert_eq!(
            (c.margin_override_flags, c.horizontal_margin, c.vertical_margin, c.right_margin, c.bottom_margin),
            (1, 1.0, 0.25, 1.0, 0.25),
            "{tag}: margins"
        );
        assert_eq!(c.merge_flags, want.merge_flags, "{tag}: merge flags");
        assert_eq!(row.style_type, want.style_type, "{tag}: style type");
        // The grid flag is set for a hidden edge: the reverse of `is_invisible`. A DXF table style
        // holds no border type or double spacing, so those stay the default.
        assert_eq!(c.borders.len(), 6, "{tag}: borders");
        for (got, &(mask, hidden, weight, colour)) in c.borders.iter().zip(&want.edges) {
            assert_eq!(got.index_mask, mask, "{tag}: border order");
            let b = &got.border;
            assert_eq!(b.is_invisible, !hidden, "{tag}: border {mask} visibility");
            assert_eq!(b.border_type, TableBorderType::Single, "{tag}: border {mask} type");
            assert_eq!(b.line_weight, LineWeight::Value(weight), "{tag}: border {mask} weight");
            assert_eq!(b.color, Color::from_index(colour), "{tag}: border {mask} colour");
            assert_eq!(b.double_line_spacing, 0.0, "{tag}: border {mask} spacing");
        }
        let fill = if want.fill.0 { Color::from_index(want.fill.1) } else { Color::None };
        assert_eq!(c.background_color, fill, "{tag}: fill");
        let f = &c.content_format;
        assert_eq!(f.cell_alignment, want.alignment as i32, "{tag}: alignment");
        assert_eq!(f.text_height, want.height, "{tag}: text height");
        assert_eq!(f.content_color, Color::from_index(want.text_colour), "{tag}: text colour");
        // Handles are the DWG's own: compare the style they name.
        let got = text_styles.iter().find(|t| t.handle == f.text_style).map(|t| t.name.as_str());
        assert_eq!(got.map(str::to_ascii_lowercase), Some(want.text_style.to_ascii_lowercase()), "{tag}: text style");
    }

    /// A 2010+ DWG's table style row cell styles carry the style's margins, as the reference app
    /// writes them: without them it reads the margins as 0.06 where the drawing has 1.0 (#2920).
    /// DWG 2004 has no row cell styles and keeps the margins in the style itself. The rows also
    /// keep the attributes the style gives them: borders, fill, text style, alignment, height and
    /// colour. The style is given a value of its own for each of them, differing between the six
    /// edges and between the rows, and the expected values are written out by hand, so a swapped
    /// edge, a swapped row or a broken lookup fails.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn table_style_row_cell_styles_keep_the_style() {
        use acadrust::objects::ObjectType;
        // A drawing with a ROMANS text style, for one row to use.
        let style = "  0\nSTYLE\n  5\n1F0\n100\nAcDbSymbolTableRecord\n100\nAcDbTextStyleTableRecord\n  2\nROMANS\n 70\n0\n";
        let style = format!("{style} 40\n0\n 41\n1\n 50\n0\n 71\n0\n 42\n2.5\n  3\nromans.shx\n  4\n\n");
        let head = "  0\nSECTION\n  2\nHEADER\n  9\n$ACADVER\n  1\nAC1032\n  0\nENDSEC\n";
        let dxf = format!("{head}  0\nSECTION\n  2\nTABLES\n  0\nTABLE\n  2\nSTYLE\n 70\n1\n{style}  0\nENDTAB\n  0\nENDSEC\n  0\nEOF\n");
        let rows = style_rows();
        // Parsed once; the DWG is made from the DXF it is written to at each version.
        let mut doc = acadrust::DxfReader::from_reader(std::io::Cursor::new(dxf.into_bytes())).unwrap().read().unwrap();
        let mut styles = 0;
        for o in doc.objects.values_mut() {
            let ObjectType::TableStyle(s) = o else { continue };
            give_style_rows(s, &rows);
            styles += 1;
        }
        assert!(styles > 0, "the drawing has no table style");
        let dxf = acadrust::DxfWriter::new(&doc).write_to_vec().unwrap();
        for version in ["AC1024", "AC1027", "AC1032"] {
            let dwg = dxf_to_dwg_as(&dxf, version).unwrap();
            let back = acadrust::DwgReader::from_stream(std::io::Cursor::new(&dwg)).read().unwrap();
            let mut checked = 0;
            for o in back.objects.values() {
                let ObjectType::TableStyle(s) = o else { continue };
                assert_eq!((s.horizontal_margin, s.vertical_margin), (1.0, 0.25), "{version} {}", s.name);
                let names: Vec<_> = s.modern_overrides.iter().map(|(_, r)| r.name.as_str()).collect();
                assert_eq!(names, ["_TITLE", "_HEADER", "_DATA"], "{version} {}: rows", s.name);
                for (_, row) in &s.modern_overrides {
                    let want = rows.iter().find(|r| r.name == row.name).expect("a row of the three");
                    assert_style_row(&format!("{version} {} {}", s.name, row.name), row, want, &back.text_styles);
                    checked += 1;
                }
            }
            assert_eq!(checked, 3 * styles, "{version}: rows checked");
        }
    }

    /// Built-in rows with values or ordering not represented by legacy row groups keep their map.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn built_in_rows_keep_nonlegacy_values_and_order() {
        use acadrust::objects::{NamedTableCellStyle, ObjectType, TableBorderType};
        use acadrust::types::Color;

        #[derive(Clone, Copy, Debug)]
        enum Case {
            Control,
            NoBorderColor,
            DoubleBorder,
            NoTitleColor,
            DuplicateTitle,
            DistinctDuplicateTitle,
            OutOfOrder,
        }

        let head = "  0\nSECTION\n  2\nHEADER\n  9\n$ACADVER\n  1\nAC1032\n  0\nENDSEC\n  0\nEOF\n";
        let mut doc = acadrust::DxfReader::from_reader(std::io::Cursor::new(head.as_bytes().to_vec())).unwrap().read().unwrap();
        for object in doc.objects.values_mut() {
            if let ObjectType::TableStyle(style) = object {
                give_style_rows(style, &style_rows());
            }
        }
        let dxf = acadrust::DxfWriter::new(&doc).write_to_vec().unwrap();
        let read = |dwg: &[u8]| acadrust::DwgReader::from_stream(std::io::Cursor::new(dwg)).read().unwrap();
        let rows = |doc: &acadrust::CadDocument| -> Vec<Vec<(i32, NamedTableCellStyle)>> {
            doc.objects
                .values()
                .filter_map(|object| match object {
                    ObjectType::TableStyle(style) => Some(style.modern_overrides.clone()),
                    _ => None,
                })
                .collect()
        };
        for version in ["AC1024", "AC1027", "AC1032"] {
            let seed = read(&dxf_to_dwg_as(&dxf, version).unwrap());
            for case in [
                Case::Control,
                Case::NoBorderColor,
                Case::DoubleBorder,
                Case::NoTitleColor,
                Case::DuplicateTitle,
                Case::DistinctDuplicateTitle,
                Case::OutOfOrder,
            ] {
                let mut source = seed.clone();
                for object in source.objects.values_mut() {
                    let ObjectType::TableStyle(style) = object else { continue };
                    match case {
                        Case::Control => {}
                        Case::NoBorderColor => {
                            let title = &mut style.modern_overrides.iter_mut().find(|(_, row)| row.name == "_TITLE").unwrap().1;
                            title.cell_style.borders[0].border.color = Color::None;
                        }
                        Case::DoubleBorder => {
                            let header = &mut style.modern_overrides.iter_mut().find(|(_, row)| row.name == "_HEADER").unwrap().1;
                            header.cell_style.borders[0].border.border_type = TableBorderType::Double;
                            header.cell_style.borders[0].border.double_line_spacing = 0.125;
                        }
                        Case::NoTitleColor => {
                            style
                                .modern_overrides
                                .iter_mut()
                                .find(|(_, row)| row.name == "_TITLE")
                                .unwrap()
                                .1
                                .cell_style
                                .content_format
                                .content_color = Color::None;
                        }
                        Case::DuplicateTitle | Case::DistinctDuplicateTitle => {
                            let mut title = style.modern_overrides.iter().find(|(_, row)| row.name == "_TITLE").unwrap().1.clone();
                            title.id = 101;
                            if matches!(case, Case::DistinctDuplicateTitle) {
                                title.cell_style.content_format.content_color = Color::from_index(6);
                            }
                            style.modern_overrides.push((101, title));
                        }
                        Case::OutOfOrder => style.modern_overrides.swap(0, 1),
                    }
                }
                let dwg = acadrust::DwgWriter::write_to_vec(&source).unwrap();
                let before = rows(&read(&dwg));
                assert_eq!(before.len(), 1, "{version} {case:?}: source style");
                match case {
                    Case::DoubleBorder => {
                        let header = before[0].iter().find(|(_, row)| row.name == "_HEADER").unwrap();
                        assert_eq!(header.1.cell_style.borders[0].border.border_type, TableBorderType::Double);
                        assert_eq!(header.1.cell_style.borders[0].border.double_line_spacing, 0.125);
                    }
                    Case::NoTitleColor => {
                        let title = before[0].iter().find(|(_, row)| row.name == "_TITLE").unwrap();
                        assert_eq!(title.1.cell_style.content_format.content_color, Color::None);
                    }
                    Case::NoBorderColor => {
                        let title = before[0].iter().find(|(_, row)| row.name == "_TITLE").unwrap();
                        assert_eq!(title.1.cell_style.borders[0].border.color, Color::None);
                    }
                    Case::DuplicateTitle | Case::DistinctDuplicateTitle => {
                        assert_eq!(before[0].iter().filter(|(_, row)| row.name == "_TITLE").count(), 2);
                    }
                    Case::OutOfOrder => assert_eq!(before[0][0].1.name, "_HEADER"),
                    Case::Control => {}
                }
                let out = dwg_to_dxf(&dwg).unwrap();
                let mid = acadrust::DxfReader::from_reader(std::io::Cursor::new(out.clone())).unwrap().read().unwrap();
                let mid_rows = rows(&mid);
                assert_eq!(mid_rows.len(), 1, "{version} {case:?}: DXF style");
                if matches!(case, Case::Control | Case::NoBorderColor) {
                    assert!(mid_rows[0].is_empty(), "{version} {case:?}: control has no row map");
                    assert_eq!(
                        String::from_utf8_lossy(&out).matches("CELLSTYLEMAP").count(),
                        String::from_utf8_lossy(&dxf).matches("CELLSTYLEMAP").count(),
                        "{version} {case:?}: control adds no cell style map"
                    );
                } else {
                    assert_eq!(mid_rows, before, "{version} {case:?}: DXF retains row map");
                }
                let after = rows(&read(&dxf_to_dwg_as(&out, version).unwrap()));
                assert_eq!(after, before, "{version} {case:?}: row values and order after round trip");
            }
        }
    }

    /// Built-in title and header rows retain their margins when the data row has its own (#5290).
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn own_data_margins_survive_dwg_to_dxf_to_dwg() {
        use acadrust::objects::{NamedTableCellStyle, ObjectType};
        let rows = style_rows();
        let head = "  0\nSECTION\n  2\nHEADER\n  9\n$ACADVER\n  1\nAC1032\n  0\nENDSEC\n  0\nEOF\n";
        let mut doc = acadrust::DxfReader::from_reader(std::io::Cursor::new(head.as_bytes().to_vec())).unwrap().read().unwrap();
        for o in doc.objects.values_mut() {
            let ObjectType::TableStyle(s) = o else { continue };
            give_style_rows(s, &rows);
        }
        let dxf = acadrust::DxfWriter::new(&doc).write_to_vec().unwrap();
        let read = |dwg: &[u8]| acadrust::DwgReader::from_stream(std::io::Cursor::new(dwg)).read().unwrap();
        let cells = |doc: &acadrust::CadDocument| -> Vec<Vec<(i32, NamedTableCellStyle)>> {
            doc.objects.values().filter_map(|o| if let ObjectType::TableStyle(s) = o { Some(s.modern_overrides.clone()) } else { None }).collect()
        };
        for version in ["AC1024", "AC1027", "AC1032"] {
            let mut source = read(&dxf_to_dwg_as(&dxf, version).unwrap());
            for o in source.objects.values_mut() {
                let ObjectType::TableStyle(s) = o else { continue };
                for (_, row) in s.modern_overrides.iter_mut().filter(|(_, row)| row.name == "_DATA") {
                    row.cell_style.horizontal_margin += 0.5;
                    row.cell_style.right_margin += 0.5;
                }
            }
            let dwg = acadrust::DwgWriter::write_to_vec(&source).unwrap();
            let before = cells(&read(&dwg));
            assert!(!before.is_empty(), "the drawing has no table style");
            for style in &before {
                for (name, margin) in [("_TITLE", 1.0), ("_HEADER", 1.0), ("_DATA", 1.5)] {
                    let row = style.iter().find(|(_, row)| row.name == name).expect("missing built-in row");
                    assert_eq!((row.1.cell_style.horizontal_margin, row.1.cell_style.right_margin), (margin, margin), "{name} in source DWG");
                }
            }
            let out = dwg_to_dxf(&dwg).unwrap();
            let after = cells(&read(&dxf_to_dwg_as(&out, version).unwrap()));
            assert_eq!(after, before, "{version}: cell styles back in the DWG");
        }
    }

    /// A 2010+ DWG written from a DXF whose table styles carry the rows' values, and the DXF it
    /// reads back as: the style's margins and the rows' values survive both ways, and the rows
    /// added for the DWG (which a DWG 2010+ keeps in the style, not as a CELLSTYLEMAP) don't add
    /// cell style entries to the DXF (review on #2921).
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn table_style_survives_dxf_to_dwg_to_dxf() {
        use acadrust::objects::ObjectType;
        let rows = style_rows();
        let head = "  0\nSECTION\n  2\nHEADER\n  9\n$ACADVER\n  1\nAC1032\n  0\nENDSEC\n  0\nEOF\n";
        let mut doc = acadrust::DxfReader::from_reader(std::io::Cursor::new(head.as_bytes().to_vec())).unwrap().read().unwrap();
        let mut styles = 0;
        for o in doc.objects.values_mut() {
            let ObjectType::TableStyle(s) = o else { continue };
            give_style_rows(s, &rows);
            styles += 1;
        }
        assert!(styles > 0, "the drawing has no table style");
        let dxf = acadrust::DxfWriter::new(&doc).write_to_vec().unwrap();
        let has_map = |doc: &acadrust::CadDocument| {
            doc.objects.values().any(
                |object| matches!(object, ObjectType::DataObject(data) if matches!(data.data, acadrust::objects::DataObjectData::CellStyleMap(_))),
            )
        };
        let source = acadrust::DxfReader::from_reader(std::io::Cursor::new(dxf.clone())).unwrap().read().unwrap();
        assert!(!has_map(&source), "source DXF has no map object");
        let dwg = dxf_to_dwg_as(&dxf, "AC1032").unwrap();
        // The DWG itself carries the three rows with the style's margins as an override: without
        // them the reference app reads the margins as 0.06 (#2920).
        let in_dwg = acadrust::DwgReader::from_stream(std::io::Cursor::new(&dwg)).read().unwrap();
        let mut in_dwg_styles = 0;
        for o in in_dwg.objects.values() {
            let ObjectType::TableStyle(s) = o else { continue };
            let got: Vec<_> = s
                .modern_overrides
                .iter()
                .map(|(_, r)| {
                    let c = &r.cell_style;
                    (r.name.as_str(), c.margin_override_flags, c.horizontal_margin, c.vertical_margin)
                })
                .collect();
            assert_eq!(got, [("_TITLE", 1, 1.0, 0.25), ("_HEADER", 1, 1.0, 0.25), ("_DATA", 1, 1.0, 0.25)], "{}: rows in the DWG", s.name);
            in_dwg_styles += 1;
        }
        assert_eq!(in_dwg_styles, styles);
        let out = dwg_to_dxf(&dwg).unwrap();
        let text = String::from_utf8_lossy(&out);
        assert_eq!(text.matches("CELLSTYLEMAP").count(), String::from_utf8_lossy(&dxf).matches("CELLSTYLEMAP").count(), "cell style maps");
        for name in ["_TITLE", "_HEADER", "_DATA"] {
            assert_eq!(text.matches(name).count(), String::from_utf8_lossy(&dxf).matches(name).count(), "{name} entries");
        }
        // Read back, the style has the margins and the rows' values, as before.
        let back = acadrust::DxfReader::from_reader(std::io::Cursor::new(out)).unwrap().read().unwrap();
        assert!(!has_map(&back), "round-tripped DXF has no map object");
        let mut checked = 0;
        for o in back.objects.values() {
            let ObjectType::TableStyle(s) = o else { continue };
            assert_eq!((s.horizontal_margin, s.vertical_margin), (1.0, 0.25), "{}", s.name);
            for r in &rows {
                let row = match r.name {
                    "_TITLE" => &s.title_row_style,
                    "_HEADER" => &s.header_row_style,
                    _ => &s.data_row_style,
                };
                let got: Vec<_> = [
                    &row.top_border,
                    &row.horizontal_inside_border,
                    &row.bottom_border,
                    &row.left_border,
                    &row.vertical_inside_border,
                    &row.right_border,
                ]
                .iter()
                .map(|b| b.is_invisible)
                .collect();
                let want: Vec<_> = r.edges.iter().map(|e| e.1).collect();
                assert_eq!(got, want, "{} {}: edges hidden", s.name, r.name);
                assert_eq!(row.text_height, r.height, "{} {}: height", s.name, r.name);
            }
            checked += 1;
        }
        assert_eq!(checked, styles);
    }

    /// The true colors of a multiline style's fill and lines survive a DWG 2004 and a DWG 2018,
    /// and a line with a color index keeps it.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn multiline_style_true_colors_survive_dxf_to_dwg_to_dxf() {
        use acadrust::objects::{MLineStyleElement, ObjectType};
        use acadrust::types::Color as Cad;
        use craft_dxf::model::{Color, Document, objects::MLineStyle};
        let mut doc = acadrust::CadDocument::new();
        doc.version = acadrust::types::DxfVersion::AC1032;
        let mut styles = 0;
        for o in doc.objects.values_mut() {
            let ObjectType::MLineStyle(s) = o else { continue };
            s.fill_color = Cad::Rgb { r: 0x12, g: 0x34, b: 0x56 };
            s.elements =
                vec![MLineStyleElement::with_color(0.5, Cad::Rgb { r: 255, g: 128, b: 0 }), MLineStyleElement::with_color(-0.5, Cad::Index(3))];
            styles += 1;
        }
        assert_eq!(styles, 1, "the new drawing has one multiline style");
        let dxf = acadrust::DxfWriter::new(&doc).write_to_vec().unwrap();
        for version in ["AC1018", "AC1032"] {
            let dwg = dxf_to_dwg_as(&dxf, version).unwrap();
            assert_eq!(super::version(&dwg).as_deref(), Some(version), "the DWG's own version");
            let out = dwg_to_dxf(&dwg).unwrap();
            let tags = craft_dxf::parse(&out).unwrap();
            let read: Vec<MLineStyle> = Document::read(&tags).objects_of("MLINESTYLE").filter_map(MLineStyle::read).collect();
            assert_eq!(read.len(), 1, "{version}: styles");
            let colors: Vec<Color> = read[0].elements.iter().map(|e| e.color).collect();
            assert_eq!(read[0].fill, Color::Rgb([0x12, 0x34, 0x56]), "{version}: the fill");
            assert_eq!(colors, [Color::Rgb([255, 128, 0]), Color::Index(3)], "{version}: the elements");
        }
    }

    /// A drawing whose ASCII DXF is over the limit is read through binary DXF, and its table
    /// styles keep CADCraft's custom cell style strings there too, split into groups of at most
    /// 255 bytes without the ASCII caret escapes. When the strings take the binary DXF over the
    /// limit, the conversion is the size error.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn table_style_xdata_survives_the_binary_dxf_fallback() {
        use acadrust::objects::ObjectType;
        let head = "  0\nSECTION\n  2\nHEADER\n  9\n$ACADVER\n  1\nAC1032\n  0\nENDSEC\n  0\nEOF\n";
        let mut doc = acadrust::DxfReader::from_reader(std::io::Cursor::new(head.as_bytes().to_vec())).unwrap().read().unwrap();
        // The DWG keeps the strings as the DXF it was made from wrote them, `\U+` escapes
        // included: CADCraft writes a literal backslash before `U+` or `M+` as `\U+005C`, and a
        // character outside a pre-2007 code page as `\U+XXXX` (a surrogate pair above U+FFFF).
        // The first escape, or the pair's second half, is placed across the first group's
        // 255-byte mark. Each string is (as in the DWG, as read).
        let strings: Vec<(String, String)> = (0..10)
            .map(|i| {
                let tail = "é".repeat(500);
                if i % 2 == 0 {
                    let a = "a".repeat(251);
                    (format!("{i}{a}\\U+005CU+0041\\U+005CM+{tail}"), format!("{i}{a}\\U+0041\\M+{tail}"))
                } else {
                    let a = "a".repeat(247);
                    (format!("{i}{a}\\U+D83D\\U+DE00{tail}"), format!("{i}{a}\u{1F600}{tail}"))
                }
            })
            .collect();
        let read: String = strings.iter().map(|(_, r)| r.as_str()).collect();
        // The xdata's application is registered, as in the DXF CADCraft writes.
        let mut app = acadrust::tables::AppId::new("CADCRAFT");
        app.handle = doc.allocate_handle();
        let _ = doc.app_ids.add(app);
        let mut styles = 0;
        for o in doc.objects.values_mut() {
            let ObjectType::TableStyle(s) = o else { continue };
            let mut codes = vec![(1001, "CADCRAFT".to_string())];
            codes.extend(strings.iter().map(|(s, _)| (1000, s.clone())));
            s.raw_dxf_codes = Some(codes);
            styles += 1;
        }
        assert!(styles > 0, "the drawing has no table style");
        // Read back as CADCraft reads it, each table style has the strings.
        let check = |dxf: &[u8], form: &str| {
            let tags = craft_dxf::parse(dxf).unwrap();
            let text = |t: &craft_dxf::Tag| match &t.value {
                craft_dxf::Value::Str(s) => s.clone(),
                v => format!("{v:?}"),
            };
            let mut checked = 0;
            for (at, _) in tags.iter().enumerate().filter(|(_, t)| t.code == 1001 && text(t) == "CADCRAFT") {
                let joined: String = tags.iter().skip(at + 1).take_while(|t| t.code == 1000).map(text).collect();
                assert_eq!(joined, read, "{form}");
                checked += 1;
            }
            assert_eq!(checked, styles, "{form}");
        };
        // acadrust decodes the escapes in a DXF before R2007 and in the strings of a DWG before
        // R2007 when it reads them, and leaves them in a DXF (ASCII or binary) or a DWG of R2007 or
        // later: each DWG version is made from each kind of DXF.
        // acadrust writes binary DXF as R2007 or later; craft_dxf writes the pre-R2007 one.
        let kinds = [
            (acadrust::DxfVersion::AC1018, false, "AC1018"),
            (acadrust::DxfVersion::AC1018, true, "binary AC1018"),
            (acadrust::DxfVersion::AC1032, false, "AC1032"),
            (acadrust::DxfVersion::AC1032, true, "binary AC1032"),
        ];
        for ((dxf_version, binary_dxf, from), version) in kinds.into_iter().flat_map(|d| ["AC1018", "AC1032"].map(|v| (d, v))) {
            doc.version = dxf_version;
            doc.header.code_page = "ANSI_1252".into();
            let dxf = match (binary_dxf, dxf_version < acadrust::DxfVersion::AC1021) {
                (false, _) => acadrust::DxfWriter::new(&doc).write_to_vec().unwrap(),
                (true, false) => acadrust::DxfWriter::new_binary(&doc).write_to_vec().unwrap(),
                (true, true) => {
                    let ascii = acadrust::DxfWriter::new(&doc).write_to_vec().unwrap();
                    craft_dxf::write_binary_in(&craft_dxf::parse(&ascii).unwrap(), "ANSI_1252").unwrap()
                }
            };
            let dwg = dxf_to_dwg_as(&dxf, version).unwrap();
            let version = format!("{from} DXF to {version}");
            let (ascii, _) = dwg_to_dxf_noted(&dwg, Limits::DEFAULT).unwrap();
            check(&ascii, &format!("{version} ASCII"));
            let limits = Limits { max_dxf_bytes: ascii.len() - 1, ..Limits::DEFAULT };
            let (binary, notes) = dwg_to_dxf_noted(&dwg, limits).unwrap();
            assert!(notes.iter().any(|n| n.contains("read through binary DXF")), "{version}: {notes:?}");
            check(&binary, &format!("{version} binary"));
            // The strings take about 10 000 bytes of the binary DXF: without them it would fit.
            let limits = Limits { max_dxf_bytes: binary.len() - 5000, ..Limits::DEFAULT };
            let err = dwg_to_dxf_noted(&dwg, limits).err().unwrap_or_default();
            assert!(err.contains("(the limit)"), "{version}: {err:?}");
        }
    }

    /// An older DXF saved as a newer kept version has its table styles' CADCraft strings decoded
    /// once, a line feed escape included: they read back as from a DWG of the DXF's own version,
    /// with the line feed and the character, and an escaped backslash stays a backslash.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn table_style_xdata_of_an_older_dxf_kept_newer_decodes_line_feeds_once() {
        use acadrust::objects::ObjectType;
        let head = "  0\nSECTION\n  2\nHEADER\n  9\n$ACADVER\n  1\nAC1032\n  0\nENDSEC\n  0\nEOF\n";
        let mut doc = acadrust::DxfReader::from_reader(std::io::Cursor::new(head.as_bytes().to_vec())).unwrap().read().unwrap();
        let mut app = acadrust::tables::AppId::new("CADCRAFT");
        app.handle = doc.allocate_handle();
        let _ = doc.app_ids.add(app);
        let mut styles = 0;
        for o in doc.objects.values_mut() {
            let ObjectType::TableStyle(s) = o else { continue };
            let codes = [(1001, "CADCRAFT"), (1000, "one\\U+000Atwo \\U+00E7|"), (1000, "\\U+005CU+0041")];
            s.raw_dxf_codes = Some(codes.iter().map(|&(c, v)| (c, v.to_string())).collect());
            styles += 1;
        }
        assert!(styles > 0, "the drawing has no table style");
        doc.version = acadrust::DxfVersion::AC1018;
        doc.header.code_page = "ANSI_1252".into();
        let dxf = acadrust::DxfWriter::new(&doc).write_to_vec().unwrap();
        assert!(dxf.windows(12).any(|w| w == b"one\\U+000Atw"), "{}", String::from_utf8_lossy(&dxf));
        let text = |t: &craft_dxf::Tag| match &t.value {
            craft_dxf::Value::Str(s) => s.clone(),
            v => format!("{v:?}"),
        };
        // Kept as 2007 or later, the strings read back as they do from the DXF's own version.
        for (dwg, form) in
            [(dxf_to_dwg_kept_noted(&dxf, "AC1032", "AC1032").map(|(d, _)| d), "kept AC1032"), (dxf_to_dwg_as(&dxf, "AC1018"), "AC1018")]
        {
            let (ascii, _) = dwg_to_dxf_noted(&dwg.unwrap(), Limits::DEFAULT).unwrap();
            let tags = craft_dxf::parse(&ascii).unwrap();
            let mut checked = 0;
            for (at, _) in tags.iter().enumerate().filter(|(_, t)| t.code == 1001 && text(t) == "CADCRAFT") {
                let joined: String = tags.iter().skip(at + 1).take_while(|t| t.code == 1000).map(text).collect();
                // The ASCII DXF writes the line feed as `^J`.
                assert_eq!(joined, "one^Jtwo ç|\\U+0041", "{form}");
                checked += 1;
            }
            assert_eq!(checked, styles, "{form}");
        }
    }

    #[test]
    fn garbage_is_an_error_not_a_crash() {
        assert!(dwg_to_dxf(b"AC1032 this is not a dwg file at all").is_err());
        assert!(dwg_to_dxf(b"").is_err());
    }

    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn dxf_to_dwg_rejects_garbage_without_crashing() {
        // The DXF→DWG path runs the third-party reader inside catch_unwind and reports failures
        // rather than crashing (and rejects oversized input before decoding).
        assert!(dxf_to_dwg(b"not a dxf file").is_err());
        assert!(dxf_to_dwg(b"").is_err());
    }

    /// A DXF with one DIMENSION per (text, group 70, subclass, points) row.
    #[cfg(not(no_dwg_bridge))]
    type DimensionSpec<'a> = (&'a str, i64, &'a str, &'a [(i32, [f64; 2])]);

    #[cfg(not(no_dwg_bridge))]
    fn dims_dxf(dims: &[DimensionSpec<'_>]) -> String {
        let mut s = String::from("  0\nSECTION\n  2\nHEADER\n  9\n$ACADVER\n  1\nAC1032\n  0\nENDSEC\n  0\nSECTION\n  2\nENTITIES\n");
        for (text, flags, sub, pts) in dims {
            s += "  0\nDIMENSION\n  8\n0\n100\nAcDbEntity\n100\nAcDbDimension\n 10\n0\n 20\n0\n 30\n0\n";
            let _ = write!(s, " 11\n50\n 21\n-20\n 31\n0\n 70\n{flags}\n  1\n{text}\n  3\nStandard\n100\n{sub}\n");
            for (code, [x, y]) in *pts {
                let _ = write!(s, "{code:>3}\n{x}\n{:>3}\n{y}\n{:>3}\n0\n", code + 10, code + 20);
            }
        }
        s + "  0\nENDSEC\n  0\nEOF\n"
    }

    /// DWG stores DXF group 70's bit 128 inverted, in bit 0 of the dimension flags byte (set:
    /// the text is at its default position), and bit 32 in bit 1 (ODA DWG specification, common
    /// dimension data). The bytes are read back raw, so a reader that inverts bit 0 the same way
    /// as the writer can't hide a wrong byte.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn dimension_text_position_flags_reach_the_dwg_as_autocad_reads_them() {
        let linear: &[(i32, [f64; 2])] = &[(13, [0.0, 0.0]), (14, [100.0, 0.0])];
        let radius: &[(i32, [f64; 2])] = &[(15, [10.0, 0.0])];
        let angular: &[(i32, [f64; 2])] = &[(13, [0.0, 0.0]), (14, [10.0, 0.0]), (15, [0.0, 0.0]), (16, [0.0, 10.0])];
        let kinds = [
            (0, "AcDbAlignedDimension", linear),
            (1, "AcDbAlignedDimension", linear),
            (4, "AcDbRadialDimension", radius),
            (2, "AcDb2LineAngularDimension", angular),
        ];
        let mut dims = Vec::new();
        for (ty, sub, pts) in kinds {
            dims.push(("HOME", ty | 32, sub, pts));
            dims.push(("MOVED", ty | 32 | 128, sub, pts));
        }
        let dwg = dxf_to_dwg(dims_dxf(&dims).as_bytes()).unwrap();
        let doc = acadrust::DwgReader::from_stream(std::io::Cursor::new(&dwg)).read().unwrap();
        let mut seen = Vec::new();
        for e in doc.entities() {
            let acadrust::entities::EntityType::Dimension(d) = e else { continue };
            let (text, byte) = (d.base().text_override().unwrap_or_default(), d.base().dwg_flags_byte);
            seen.push((text.to_string(), byte & 0x03));
            assert_eq!(byte & 0x02, 0x02, "{text} {:?}: bit 32 of group 70 is lost (flags byte {byte:#04x})", d.base().dimension_type);
            let default_pos = text == "HOME";
            assert_eq!(byte & 0x01 != 0, default_pos, "{text} {:?}: flags byte {byte:#04x}", d.base().dimension_type);
        }
        for text in ["HOME", "MOVED"] {
            assert_eq!(seen.iter().filter(|(t, _)| t == text).count(), 4, "{seen:?}");
        }

        // And CADCraft reads its own DWG back as it wrote it: 128 only on the moved texts.
        let dxf = String::from_utf8(dwg_to_dxf(&dwg).unwrap()).unwrap();
        let lines: Vec<&str> = dxf.lines().map(str::trim).collect();
        let mut flags = Vec::new();
        for rec in lines.chunks(2).collect::<Vec<_>>().split(|p| p.first() == Some(&"0")) {
            let value = |code: &str| rec.iter().find(|p| p.first() == Some(&code)).and_then(|p| p.get(1).copied());
            if let (Some(text @ ("HOME" | "MOVED")), Some(v)) = (value("1"), value("70")) {
                flags.push((text, v.parse::<i64>().unwrap_or(-1) & 128));
            }
        }
        assert_eq!(flags.len(), 8, "{flags:?}");
        assert!(flags.iter().all(|(l, f)| (*f == 128) == (*l == "MOVED")), "{flags:?}");
    }

    /// The handles a DXF text refers to or gives its records (groups 5, 105 and 330–369).
    #[cfg(not(no_dwg_bridge))]
    fn dxf_handles(dxf: &str) -> std::collections::HashSet<u64> {
        let lines: Vec<&str> = dxf.lines().collect();
        lines
            .chunks(2)
            .filter_map(|p| match p {
                [c, v] if matches!(c.trim().parse::<i32>(), Ok(5 | 105 | 330..=369)) => u64::from_str_radix(v.trim(), 16).ok(),
                _ => None,
            })
            .collect()
    }

    /// Issue #1482: a DWG that once came from `MicroStation` can carry hundreds of thousands of DGN
    /// line style components no definition uses (a real 83 MB site plan: 888,483 of 889,053, a
    /// 1.2 GB DXF rendition over the limit, so it didn't open). They're left out with a note, and
    /// their dictionary entries with them; the definition and every component it reaches —
    /// through compound and point components, around a cycle — are kept.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "This integration test builds and verifies one complete DGN component graph; splitting the fixture would obscure reachability."
    )]
    fn orphaned_dgn_line_style_components_are_left_out() {
        use acadrust::objects::*;
        let mut doc = acadrust::CadDocument::new();
        let container = doc.allocate_handle();
        let nod = doc.header.named_objects_dict_handle;
        let Some(ObjectType::Dictionary(root)) = doc.objects.get_mut(&nod) else { panic!("no named object dictionary") };
        root.entries.push(("ACAD_DGNLINESTYLECOMP".into(), container));
        let pattern = || DgnLsStrokePattern {
            has_iteration_limit: false,
            is_single_segment: false,
            iteration_limit: 0,
            auto_phase: 0.0,
            phase: 0.0,
            phase_mode: DgnLsPhaseMode::Distance,
            strokes: vec![DgnLsStroke {
                is_dash: true,
                bypass_corner: false,
                can_be_scaled: true,
                invert_at_origin: false,
                invert_at_end: false,
                length: 2.5,
                start_width: 0.0,
                end_width: 0.0,
                width_mode: 0,
                cap_mode: 0,
            }],
        };
        let kind = |c: &DgnLsComponentData| match c {
            DgnLsComponentData::Symbol(_) => DgnLsComponentType::Symbol,
            DgnLsComponentData::Compound(_) => DgnLsComponentType::Compound,
            DgnLsComponentData::Stroke(_) => DgnLsComponentType::Stroke,
            DgnLsComponentData::Point(_) => DgnLsComponentType::Point,
            DgnLsComponentData::Internal(_) => DgnLsComponentType::Internal,
        };
        let compound = |of: &[acadrust::Handle]| {
            DgnLsComponentData::Compound(DgnLsCompoundComponent {
                entries: of.iter().map(|&component| DgnLsCompoundEntry { component, offset: 0.0 }).collect(),
            })
        };
        let mut entries = Vec::new();
        let mut put = |doc: &mut acadrust::CadDocument, h: acadrust::Handle, data: DgnLineStyleData| {
            entries.push((format!("{:X}", h.value()), h));
            let reactors = vec![container];
            doc.objects
                .insert(h, ObjectType::DgnLineStyle(DgnLineStyleObject { handle: h, owner: container, reactors, xdictionary_handle: None, data }));
        };
        let component = |c: DgnLsComponentData| DgnLineStyleData::Component {
            kind: kind(&c),
            description: "dash".into(),
            version: 1,
            component_uid: [7; 16],
            scale: 1.0,
            property_flags: 0,
            component: c,
            properties: vec![],
        };
        let h: Vec<acadrust::Handle> = (0..9).map(|_| doc.allocate_handle()).collect();
        let [def, root, stroke, point, back, orphan, orphan_cycle, internal, shared] = h[..] else { panic!("nine handles") };
        put(
            &mut doc,
            def,
            DgnLineStyleData::Definition {
                description: "{ dash }".into(),
                version: 1,
                style_number: 1,
                component_uid: [1; 16],
                is_continuous: false,
                unit_definition: 1.0,
                unit_scale: 1.0,
                units_type: 0,
                is_element: false,
                is_physical: false,
                is_scale_independent: false,
                is_snappable: false,
                root_component: root,
                undecoded_fields: None,
                properties: vec![],
            },
        );
        // Used: def → root → {stroke, point → shared, back → root (a cycle)}.
        put(&mut doc, root, component(compound(&[stroke, point, back])));
        put(&mut doc, stroke, component(DgnLsComponentData::Stroke(pattern())));
        put(&mut doc, point, component(DgnLsComponentData::Point(DgnLsPointComponent { stroke_component: shared, symbols: vec![] })));
        put(&mut doc, back, component(compound(&[root])));
        put(&mut doc, shared, component(DgnLsComponentData::Stroke(pattern())));
        // Orphans: an internal component, and two compounds that refer to each other and to a
        // used component (which stays).
        let pattern_internal =
            DgnLsInternalComponent { pattern: pattern(), internal_version: 0, hardware_style: 0, is_hardware_style: false, line_code: 0 };
        put(&mut doc, internal, component(DgnLsComponentData::Internal(pattern_internal)));
        put(&mut doc, orphan, component(compound(&[orphan_cycle, shared])));
        put(&mut doc, orphan_cycle, component(compound(&[orphan])));
        let mut dict = Dictionary::new();
        dict.handle = container;
        dict.owner = nod;
        dict.entries = entries;
        doc.objects.insert(container, ObjectType::Dictionary(dict));
        let dwg = acadrust::DwgWriter::write_to_vec(&doc).unwrap();

        let (dxf, notes) = dwg_to_dxf_noted(&dwg, Limits::DEFAULT).unwrap();
        let dxf = String::from_utf8(dxf).unwrap();
        let handles = dxf_handles(&dxf);
        for kept in [def, root, stroke, point, back, shared] {
            assert!(handles.contains(&kept.value()), "{:X} was left out", kept.value());
        }
        for gone in [internal, orphan, orphan_cycle] {
            assert!(!handles.contains(&gone.value()), "{:X} was kept or is still referred to", gone.value());
        }
        let lines: Vec<&str> = dxf.lines().collect();
        let ls: Vec<&str> = lines.chunks(2).filter_map(|p| p.get(1).filter(|_| p[0].trim() == "0" && p[1].starts_with("LS")).copied()).collect();
        assert_eq!(ls.iter().filter(|t| t.ends_with("COMPONENT")).count(), 5, "{ls:?}");
        assert!(ls.contains(&"LSDEFINITION") && !ls.contains(&"LSINTERNALCOMPONENT"), "{ls:?}");
        assert_eq!(notes, ["DWG: 3 DGN line style components that no line style definition uses were left out"]);
    }

    /// An R2000 DXF header (`\r\n` lines, as CADCraft writes them) with `extra` after `$ACADVER`.
    #[cfg(not(no_dwg_bridge))]
    fn r2000(extra: &[u8]) -> Vec<u8> {
        let mut dxf = b"  0\r\nSECTION\r\n  2\r\nHEADER\r\n  9\r\n$ACADVER\r\n  1\r\nAC1015\r\n  9\r\n$DWGCODEPAGE\r\n  3\r\nANSI_1252\r\n".to_vec();
        dxf.extend_from_slice(b"  0\r\nENDSEC\r\n  0\r\nSECTION\r\n  2\r\nENTITIES\r\n  0\r\nTEXT\r\n  1\r\n");
        dxf.extend_from_slice(extra);
        dxf.extend_from_slice(b"\r\n  0\r\nENDSEC\r\n  0\r\nEOF\r\n");
        dxf
    }

    /// The kept version replaces only the `$ACADVER` value; everything else stays byte for byte.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn declare_version_changes_only_acadver() {
        let dxf = r2000(b"A\\U+00E7\\U+00E3o");
        let out = native::declare_version(&dxf, acadrust::DxfVersion::AC1032).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), String::from_utf8(dxf).unwrap().replacen("AC1015", "AC1032", 1));
    }

    /// Declared as 2007 or later, `declare_version` leaves the escapes CADCraft's R2000 DXF writes
    /// alone; `decode_escapes`, which `convert` runs on it, turns them into their characters (a
    /// surrogate pair into one), and an escaped backslash (`\U+005C`) gives back a literal
    /// escape. A malformed escape stays as it is, one for a line feed gives a line feed, and
    /// acadrust drops a lone surrogate.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn declare_version_decodes_escapes_for_utf8_versions() {
        let cases: [(&[u8], &str); 8] = [
            (b"A\\U+00E7\\U+00E3o", "Ação"),
            (b"M\xe9dia \\U+03A9 \\U+6F22", "Média Ω 漢"),
            (b"\\U+D83D\\U+DE00!", "😀!"),
            (b"\\U+005CU+00E9", "\\U+00E9"),
            (b"\\U+00G9 \\U+12", "\\U+00G9 \\U+12"),
            (b"\\U+D800x", "x"),
            (b"a\\U+000Ab", "a\nb"),
            (b"a\\U+000D", "a\r"),
        ];
        for (value, want) in cases {
            let out = native::declare_version(&r2000(value), acadrust::DxfVersion::AC1032).unwrap();
            let out = std::str::from_utf8(&out).unwrap();
            let out = native::decode_escapes(out).unwrap_or_else(|| out.to_string());
            let doc = acadrust::DxfReader::from_reader(std::io::Cursor::new(out.into_bytes())).unwrap().read().unwrap();
            let text = doc.entities().find_map(|e| match e {
                acadrust::entities::EntityType::Text(t) => Some(t.value.clone()),
                _ => None,
            });
            assert_eq!(text.as_deref(), Some(want), "{}", String::from_utf8_lossy(value));
        }
        // Read as an older version the escapes stay for acadrust's code page reader.
        let legacy = native::declare_version(&r2000(b"A\\U+00E7"), acadrust::DxfVersion::AC1018).unwrap();
        assert!(legacy.windows(8).any(|w| w == b"A\\U+00E7"), "{}", String::from_utf8_lossy(&legacy));
    }

    /// The code-page escapes of each line are decoded as acadrust decodes them before 2007
    /// (a surrogate pair into one character, `\M+` too); a line feed they stand for is written as
    /// `^J`, and a carriage return that ends the line as `^M`, so no value is cut in two; text
    /// without escapes gives nothing.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn decode_escapes_decodes_each_line_once_and_keeps_line_breaks() {
        let line = "A\\U+00E7\\U+00E3o \\U+D83D\\U+DE00 \\M+182A1 \\U+005CU+0041";
        let text = format!("  1\r\n{line}\r\n  1\r\none\\U+000Atwo \\U+00E7\r\n  1\nx\\U+000Dy\\U+000D\n");
        let out = native::decode_escapes(&text).unwrap();
        let want = acadrust::io::dxf::code_page::decode_legacy_escapes(line);
        assert!(want.starts_with("Ação 😀 ") && want.ends_with(" \\U+0041"), "{want}");
        assert_eq!(out, format!("  1\r\n{want}\r\n  1\r\none^Jtwo ç\r\n  1\nx\ry^M\n"));
        assert_eq!(native::decode_escapes("  1\nplain\n"), None);
    }

    /// An older DXF saved as a newer kept version has its escapes decoded once: text reaches the
    /// DWG as the characters it escapes, and an escaped backslash stays a backslash in a class's
    /// application name, which the DWG takes from the bridge's own scan of the CLASSES. A DXF of
    /// 2007 or later is UTF-8, where acadrust reads escapes as text: they stay.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn kept_versions_decode_an_older_dxfs_escapes_once() {
        let older = "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1015\n0\nENDSEC\n0\nSECTION\n2\nCLASSES\n\
                   0\nCLASS\n1\nCUSTOM\n2\nFirst\n3\n\\U+005CU+0041pp\n90\n1025\n91\n1\n280\n1\n281\n1\n0\nENDSEC\n\
                   0\nSECTION\n2\nENTITIES\n\
                   0\nTEXT\n5\n30\n100\nAcDbEntity\n8\n0\n100\nAcDbText\n10\n0\n20\n0\n30\n0\n40\n1\n1\nA\\U+00E7\\U+00E3o\n100\nAcDbText\n\
                   0\nACAD_PROXY_ENTITY\n5\n20\n100\nAcDbEntity\n8\n0\n100\nAcDbProxyEntity\n90\n498\n91\n500\n92\n0\n93\n9\n310\nA580\n94\n0\n95\n33\n70\n0\n\
                   0\nENDSEC\n0\nEOF\n";
        let newer = older.replacen("AC1015", "AC1021", 1);
        for (dxf, want) in [(older, "Ação"), (newer.as_str(), "A\\U+00E7\\U+00E3o")] {
            let (dwg, unwritten) = dxf_to_dwg_kept_noted(dxf.as_bytes(), "AC1032", "AC1032").unwrap();
            assert!(unwritten.is_empty(), "{unwritten:?}");
            let back = acadrust::DwgReader::from_stream(std::io::Cursor::new(dwg)).read().unwrap();
            let text = back.entities().find_map(|e| match e {
                acadrust::EntityType::Text(t) => Some(t.value.clone()),
                _ => None,
            });
            assert_eq!(text.as_deref(), Some(want));
            if dxf == older {
                let class = back.classes.iter().find(|c| c.dxf_name == "CUSTOM").map(|c| c.application_name.clone());
                assert_eq!(class.as_deref(), Some("\\U+0041pp"));
            }
        }
    }

    /// A kept version not newer than the declared one, a binary DXF and a DXF without `$ACADVER`
    /// are read as they are.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn declare_version_leaves_what_it_need_not_change() {
        let dxf = r2000(b"x");
        assert_eq!(native::declare_version(&dxf, acadrust::DxfVersion::AC1015), None);
        assert_eq!(native::declare_version(&dxf, acadrust::DxfVersion::AC1009), None);
        assert_eq!(native::declare_version(b"AutoCAD Binary DXF\r\n\x1a\0", acadrust::DxfVersion::AC1032), None);
        let no_version = b"  0\r\nSECTION\r\n  2\r\nHEADER\r\n  0\r\nENDSEC\r\n  0\r\nEOF\r\n";
        assert_eq!(native::declare_version(no_version, acadrust::DxfVersion::AC1032), None);
        // A `$ACADVER` outside the HEADER section is not the file's version.
        let late = b"  0\r\nSECTION\r\n  2\r\nHEADER\r\n  0\r\nENDSEC\r\n  9\r\n$ACADVER\r\n  1\r\nAC1015\r\n";
        assert_eq!(native::declare_version(late, acadrust::DxfVersion::AC1032), None);
    }

    /// The header is read as group code and value pairs up to the first `0`/`ENDSEC`: a `$ACADVER`
    /// name whose value would come after it, or a file that never ends its HEADER, is no version
    /// to replace, and `\r\n` lines keep the value's offset right.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn declare_version_reads_the_header_in_pairs_up_to_endsec() {
        let cut = b"  0\r\nSECTION\r\n  2\r\nHEADER\r\n  9\r\n$ACADVER\r\n  0\r\nENDSEC\r\n  1\r\nAC1015\r\n";
        assert_eq!(native::declare_version(cut, acadrust::DxfVersion::AC1032), None);
        let endless = vec![b'\n'; 1 << 20];
        assert_eq!(native::declare_version(&endless, acadrust::DxfVersion::AC1032), None);
        let crlf = b"  0\r\nSECTION\r\n  2\r\nHEADER\r\n  9\r\n$ACADVER\r\n  1\r\n  AC1015\r\n  0\r\nENDSEC\r\n";
        let out = native::declare_version(crlf, acadrust::DxfVersion::AC1032).unwrap();
        assert_eq!(out, b"  0\r\nSECTION\r\n  2\r\nHEADER\r\n  9\r\n$ACADVER\r\n  1\r\n  AC1032\r\n  0\r\nENDSEC\r\n");
    }

    /// Declared as 2007 or later, a DXF is UTF-8: code page text is decoded first. Declared as an
    /// older version, the code page bytes stay as they are.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn declare_version_decodes_a_code_page_for_utf8_versions() {
        let dxf = r2000(b"A\xe7\xe3o");
        let utf8 = native::declare_version(&dxf, acadrust::DxfVersion::AC1032).unwrap();
        let text = String::from_utf8(utf8).unwrap();
        assert!(text.contains("\r\nAção\r\n") && text.contains("$ACADVER\r\n  1\r\nAC1032\r\n"), "{text}");
        let legacy = native::declare_version(&dxf, acadrust::DxfVersion::AC1018).unwrap();
        assert!(legacy.windows(4).any(|w| w == b"A\xe7\xe3o"), "the code page bytes stay");
        assert!(legacy.windows(6).any(|w| w == b"AC1018"));
        // A code page it doesn't know is read as Windows-1252, as acadrust reads an older DXF.
        let at = dxf.windows(9).position(|w| w == b"ANSI_1252").unwrap();
        let unknown = [&dxf[..at], b"NO_SUCH_CP".as_slice(), &dxf[at + 9..]].concat();
        let text = String::from_utf8(native::declare_version(&unknown, acadrust::DxfVersion::AC1032).unwrap()).unwrap();
        assert!(text.contains("\r\nAção\r\n"), "{text}");
        // Without a `$DWGCODEPAGE` there is nothing to decode it by: it is read as it is.
        let none = [&dxf[..at - 21], &dxf[at + 11..]].concat();
        assert!(!none.windows(12).any(|w| w == b"$DWGCODEPAGE"), "{}", String::from_utf8_lossy(&none));
        assert_eq!(native::declare_version(&none, acadrust::DxfVersion::AC1032), None);
    }

    /// An unknown kept version converts as [`dxf_to_dwg_as`] does.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn unknown_kept_version_converts_as_before() {
        let dxf = r2000(b"x");
        assert_eq!(dxf_to_dwg_kept_as(&dxf, "AC1032", "AC9999"), dxf_to_dwg_as(&dxf, "AC1032"));
        assert!(dxf_to_dwg_kept_as(&dxf, "AC0000", "AC1032").is_err(), "an unwritable version is still an error");
    }

    /// The CLASS names in CLASSES order; nothing for a binary DXF or one without CLASSES.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn dxf_class_names_in_classes_order() {
        let dxf = b"  0\r\nSECTION\r\n  2\r\nHEADER\r\n  0\r\nENDSEC\r\n  0\r\nSECTION\r\n  2\r\nCLASSES\r\n  0\r\nCLASS\r\n  1\r\nWIDGETA\r\n  2\r\nAcDbWidgetA\r\n  3\r\nApp\r\n  0\r\nCLASS\r\n  1\r\nWIDGETB\r\n  2\r\nAcDbWidgetB\r\n  0\r\nENDSEC\r\n  0\r\nSECTION\r\n  2\r\nENTITIES\r\n  0\r\nTEXT\r\n  1\r\nNOT_A_CLASS\r\n  0\r\nENDSEC\r\n  0\r\nEOF\r\n";
        assert_eq!(native::dxf_class_names(dxf).unwrap(), ["WIDGETA", "WIDGETB"]);
        // A CLASS record without a name keeps its place, so the classes after it keep theirs
        // (#2837 review).
        let unnamed = b"  0\r\nSECTION\r\n  2\r\nCLASSES\r\n  0\r\nCLASS\r\n  2\r\nAcDbNoName\r\n  0\r\nCLASS\r\n  1\r\nWIDGETB\r\n  0\r\nENDSEC\r\n  0\r\nEOF\r\n";
        assert_eq!(native::dxf_class_names(unnamed).unwrap(), ["", "WIDGETB"]);
        assert_eq!(native::dxf_class_names(b"  0\nSECTION\n  2\nHEADER\n  0\nENDSEC\n  0\nEOF\n"), Some(Vec::new()));
        assert_eq!(native::dxf_class_names(b"AutoCAD Binary DXF\r\n\x1a\0"), None);
    }

    /// AutoCAD's DWG scale action (BLOCKSCALEACTION) ends with a byte after its three
    /// connections that DXF doesn't carry. acadrust 0.6.4 neither read nor wrote it, so AutoCAD
    /// read past the object and refused every DWG CADCraft wrote with a dynamic block that scales
    /// ("Error Decrypting Data"); 0.6.5 added it, and 0.6.9, which this uses, still keeps it
    /// (multi-layout DWGs were fixed in 0.6.6, #1463). The byte reaches the DWG, and a scale action
    /// from DXF is written whole, with the byte AutoCAD writes (0).
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn scale_actions_keep_the_byte_autocad_reads_after_their_connections() {
        use acadrust::objects::*;
        let scale_action = |doc: &acadrust::CadDocument| {
            doc.objects.values().find_map(|o| match o {
                ObjectType::DynamicBlock(DynamicBlockObject { data: DynamicBlockData::ScaleAction(s), .. }) => Some(s.clone()),
                _ => None,
            })
        };
        let mut doc = acadrust::CadDocument::new();
        let h = doc.allocate_handle();
        let conn = |code, name: &str| BlockConnection { code, name: name.into() };
        let mut action = DynamicBlockObject::new("BLOCKSCALEACTION", "AcDbBlockScaleAction");
        action.handle = h;
        action.owner = doc.header.named_objects_dict_handle;
        let mut a = BlockBasePointAction::default();
        a.action.action.element.name = "Scale".into();
        a.action.connections = vec![conn(2, "UpdatedBaseX"), conn(2, "UpdatedBaseY")];
        a.action.dependent = true;
        a.connections = vec![conn(2, "Scale"), conn(2, "XScale"), conn(2, "YScale")];
        a.dwg_tail_byte = 7;
        action.data = DynamicBlockData::ScaleAction(a.clone());
        doc.objects.insert(h, ObjectType::DynamicBlock(action));

        let dwg = acadrust::DwgWriter::write_to_vec(&doc).unwrap();
        let back = acadrust::DwgReader::from_stream(std::io::Cursor::new(dwg)).read().unwrap();
        assert_eq!(scale_action(&back).map(|s| s.dwg_tail_byte), Some(7), "the byte isn't written");

        let mut dxf = Vec::new();
        acadrust::DxfWriter::new(&doc).write_to_writer(&mut dxf).unwrap();
        for version in ["AC1018", "AC1032"] {
            let dwg = dxf_to_dwg_as(&dxf, version).unwrap();
            let back = acadrust::DwgReader::from_stream(std::io::Cursor::new(dwg)).read().unwrap();
            let read = scale_action(&back).unwrap_or_else(|| panic!("{version}: the scale action wasn't written"));
            assert_eq!(read.connections, a.connections, "{version}");
            assert_eq!(read.action.connections, a.action.connections, "{version}");
            assert_eq!(read.dwg_tail_byte, 0, "{version}");
        }
    }

    /// Saving says what the DWG writer left out, per type: entities of types acadrust's DXF
    /// reader doesn't model (another program's custom entity) can't be written; a drawing the DWG
    /// keeps whole reports nothing.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn saving_lists_the_types_the_dwg_writer_leaves_out() {
        let line = "  0\nLINE\n  8\n0\n100\nAcDbEntity\n100\nAcDbLine\n 10\n0.0\n 20\n0.0\n 30\n0.0\n 11\n10.0\n 21\n0.0\n 31\n0.0\n";
        let widget = "  0\nACME_WIDGET\n  8\n0\n100\nAcDbEntity\n100\nAcmeWidget\n 10\n1.0\n 20\n2.0\n 30\n0.0\n";
        let dxf = |body: &str| {
            format!("  0\nSECTION\n  2\nHEADER\n  9\n$ACADVER\n  1\nAC1032\n  0\nENDSEC\n  0\nSECTION\n  2\nENTITIES\n{body}  0\nENDSEC\n  0\nEOF\n")
        };
        for version in ["AC1015", "AC1018", "AC1032"] {
            let (dwg, unwritten) = dxf_to_dwg_noted(dxf(&format!("{line}{widget}{widget}")).as_bytes(), version).unwrap();
            assert!(is_dwg(&dwg), "{version}");
            assert_eq!(unwritten, [("ACME_WIDGET".to_string(), 2)].into_iter().collect::<Unwritten>(), "{version}");
        }
        let (_, unwritten) = dxf_to_dwg_noted(dxf(line).as_bytes(), "AC1032").unwrap();
        assert!(unwritten.is_empty(), "{unwritten:?}");
    }

    /// Proxies keep the classes the DXF numbers them by in a 2018 DWG, two classes with one name
    /// included, and a proxy whose number names no class of the DXF, or that has no handle to
    /// find its number by, is left out and counted. The DXF reader renumbers proxies by class name
    /// (acadrust 0.6.9); the bridge maps the file's own numbers. An application's 91 before the
    /// proxy's own groups is not its class number.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn proxies_keep_the_classes_the_dxf_numbers_them_by() {
        let mut dxf = String::from("0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1032\n0\nENDSEC\n0\nSECTION\n2\nCLASSES\n");
        for (cpp, entity) in [("First", 1), ("Second", 1), ("Object", 0)] {
            dxf.push_str(&format!("0\nCLASS\n1\nCUSTOM\n2\n{cpp}\n3\nSynthetic\n90\n1025\n91\n1\n280\n1\n281\n{entity}\n"));
        }
        dxf.push_str("0\nENDSEC\n0\nSECTION\n2\nENTITIES\n");
        for (handle, class) in [("5\n20\n", 501), ("5\n21\n102\n{APP\n91\n7\n102\n}\n", 500), ("5\n22\n", 537), ("", 500)] {
            dxf.push_str(&format!(
                "0\nACAD_PROXY_ENTITY\n{handle}100\nAcDbEntity\n8\n0\n100\nAcDbProxyEntity\n90\n498\n91\n{class}\n92\n0\n93\n9\n310\nA580\n94\n0\n95\n33\n70\n0\n"
            ));
        }
        dxf.push_str("0\nENDSEC\n0\nSECTION\n2\nOBJECTS\n0\nDICTIONARY\n5\nC\n330\n0\n100\nAcDbDictionary\n281\n1\n3\nCUSTOM_OBJECT\n350\n30\n");
        dxf.push_str("0\nACAD_PROXY_OBJECT\n5\n30\n330\nC\n100\nAcDbProxyObject\n90\n499\n91\n502\n93\n9\n310\nA580\n94\n0\n95\n33\n70\n0\n0\nENDSEC\n0\nEOF\n");
        let (dwg, unwritten) = dxf_to_dwg_noted(dxf.as_bytes(), "AC1032").unwrap();
        assert_eq!(unwritten, [("ACAD_PROXY_ENTITY".to_string(), 2)].into_iter().collect::<Unwritten>());
        let back = acadrust::DwgReader::from_stream(std::io::Cursor::new(dwg)).read().unwrap();
        let class = |id: i32| back.classes.iter().find(|c| i32::from(c.class_number) == id).map(|c| format!("{} {}", c.dxf_name, c.cpp_class_name));
        let mut classes: Vec<(u64, Option<String>)> = back
            .entities()
            .filter_map(|e| match e {
                acadrust::EntityType::Extended(x) => match &x.data {
                    acadrust::entities::ExtendedEntityData::Proxy(p) => Some((x.common.handle.value(), class(p.class_id))),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        classes.extend(back.objects.iter().filter_map(|(h, o)| match o {
            acadrust::objects::ObjectType::ProxyObject(p) => Some((h.value(), class(p.class_id))),
            _ => None,
        }));
        classes.sort();
        let want = [(0x20, "CUSTOM Second"), (0x21, "CUSTOM First"), (0x30, "CUSTOM Object")].map(|(h, c)| (h, Some(c.to_string())));
        assert_eq!(classes, want);
    }

    /// A DWG before 2018 gets the drawing variables dictionary with the drawing's own `$DIMASSOC`
    /// and `$HIDETEXT`: acadrust (0.6.9) starts every document with an empty one, which counts as
    /// none.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn an_older_dwg_gets_the_drawing_variables() {
        let dxf = "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1015\n9\n$DIMASSOC\n70\n1\n9\n$HIDETEXT\n70\n0\n0\nENDSEC\n0\nEOF\n";
        let dwg = dxf_to_dwg_as(dxf.as_bytes(), "AC1018").unwrap();
        let back = acadrust::DwgReader::from_stream(std::io::Cursor::new(dwg)).read().unwrap();
        assert_eq!(back.drawing_variable("DIMASSOC"), Some("1"));
        assert_eq!(back.drawing_variable("HIDETEXT"), Some("0"));
        assert_eq!(back.drawing_variable("CTABLESTYLE"), Some("Standard"));
    }

    /// An R13 or R14 DWG keeps a drawing's layer, line, circle and text through a read back to DXF.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn r13_and_r14_dwg_round_trip_through_the_reader() {
        use acadrust::entities::EntityType;
        let layer = "  0\nLAYER\n  5\n1A0\n100\nAcDbSymbolTableRecord\n100\nAcDbLayerTableRecord\n  2\nWALLS\n 70\n0\n 62\n3\n  6\nCONTINUOUS\n";
        let tables = format!("  0\nSECTION\n  2\nTABLES\n  0\nTABLE\n  2\nLAYER\n 70\n1\n{layer}  0\nENDTAB\n  0\nENDSEC\n");
        let line = "  0\nLINE\n  8\nWALLS\n 10\n1.5\n 20\n2.0\n 30\n0.0\n 11\n7.25\n 21\n-3.0\n 31\n0.0\n";
        let circle = "  0\nCIRCLE\n  8\nWALLS\n 10\n4.0\n 20\n5.0\n 30\n0.0\n 40\n2.5\n";
        let text = "  0\nTEXT\n  8\n0\n 10\n1.0\n 20\n1.0\n 30\n0.0\n 40\n0.75\n  1\nDoor 12\n";
        for (code, acadver) in [("R13", "AC1012"), ("R14 as lower case", "ac1014")] {
            let dxf = format!(
                "  0\nSECTION\n  2\nHEADER\n  9\n$ACADVER\n  1\nAC1032\n  0\nENDSEC\n{tables}  0\nSECTION\n  2\nENTITIES\n{line}{circle}{text}  0\nENDSEC\n  0\nEOF\n"
            );
            let dwg = dxf_to_dwg_as(dxf.as_bytes(), acadver).unwrap_or_else(|e| panic!("{code}: {e}"));
            assert_eq!(version(&dwg).as_deref(), Some(acadver.to_ascii_uppercase().as_str()), "{code}: file version");
            let back = dwg_to_dxf(&dwg).unwrap_or_else(|e| panic!("{code}: {e}"));
            let doc = acadrust::DxfReader::from_reader(std::io::Cursor::new(back)).and_then(acadrust::DxfReader::read).unwrap();
            let walls = doc.layers.iter().find(|l| l.name == "WALLS").unwrap_or_else(|| panic!("{code}: WALLS is missing"));
            assert_eq!(walls.color, acadrust::types::Color::from_index(3), "{code}: layer colour");
            let (mut lines, mut circles, mut texts) = (0, 0, 0);
            for e in doc.entities() {
                match e {
                    EntityType::Line(l) => {
                        lines += 1;
                        assert_eq!(l.common.layer, "WALLS", "{code}: line layer");
                        assert_eq!((l.start.x, l.start.y, l.end.x, l.end.y), (1.5, 2.0, 7.25, -3.0), "{code}: line ends");
                    }
                    EntityType::Circle(c) => {
                        circles += 1;
                        assert_eq!((c.center.x, c.center.y, c.radius), (4.0, 5.0, 2.5), "{code}: circle");
                    }
                    EntityType::Text(t) => {
                        texts += 1;
                        assert_eq!((t.value.as_str(), t.height), ("Door 12", 0.75), "{code}: text");
                    }
                    _ => {}
                }
            }
            assert_eq!((lines, circles, texts), (1, 1, 1), "{code}: entities");
        }
    }

    /// An R13 DWG, which has no LWPOLYLINE, gets a 2D POLYLINE with the same shape in its place;
    /// R14 keeps the LWPOLYLINE.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn lightweight_polylines_become_2d_polylines_before_r14() {
        use acadrust::entities::EntityType;
        let lw = concat!(
            "  0\nLWPOLYLINE\n  5\n2A0\n  8\n0\n100\nAcDbEntity\n100\nAcDbPolyline\n 90\n3\n 70\n129\n 43\n0.5\n 38\n2.0\n 39\n1.25\n",
            " 10\n0.0\n 20\n0.0\n 42\n0.5\n 10\n4.0\n 20\n0.0\n 10\n4.0\n 20\n3.0\n"
        );
        let dxf =
            format!("  0\nSECTION\n  2\nHEADER\n  9\n$ACADVER\n  1\nAC1032\n  0\nENDSEC\n  0\nSECTION\n  2\nENTITIES\n{lw}  0\nENDSEC\n  0\nEOF\n");
        let read = |version: &str| {
            let dwg = dxf_to_dwg_as(dxf.as_bytes(), version).unwrap();
            assert!(dwg_to_dxf(&dwg).is_ok(), "{version}: the DWG reads back");
            acadrust::DwgReader::from_stream(std::io::Cursor::new(dwg)).read().unwrap()
        };
        let r13 = read("AC1012");
        assert!(!r13.entities().any(|e| matches!(e, EntityType::LwPolyline(_))), "R13 has no LWPOLYLINE");
        let heavy: Vec<_> = r13
            .entities()
            .filter_map(|e| match e {
                EntityType::Polyline2D(p) => Some(p),
                _ => None,
            })
            .collect();
        let [p] = heavy.as_slice() else { panic!("one 2D polyline, got {}", heavy.len()) };
        assert!(p.flags.is_closed(), "closed");
        assert_eq!(p.flags.bits() & 128, 128, "linetype generation");
        assert_eq!((p.start_width, p.end_width, p.elevation, p.thickness), (0.5, 0.5, 2.0, 1.25), "widths, elevation and thickness");
        let points: Vec<_> = p.vertices.iter().map(|v| (v.location.x, v.location.y, v.bulge)).collect();
        assert_eq!(points, [(0.0, 0.0, 0.5), (4.0, 0.0, 0.0), (4.0, 3.0, 0.0)], "vertices and bulges");
        assert!(read("AC1014").entities().any(|e| matches!(e, EntityType::LwPolyline(l) if l.vertices.len() == 3)), "R14 keeps the LWPOLYLINE");
    }

    /// A version the bridge doesn't write is an error naming the ones it does.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn unwritable_dwg_versions_are_refused() {
        for asked in ["AC1009", "AC1013", ""] {
            let err = dxf_to_dwg_as(MINIMAL_DXF.as_bytes(), asked).unwrap_err();
            assert!(err.contains("can't be written") && err.contains("R13, R14, 2000"), "{asked}: {err}");
        }
    }

    /// An OLE2FRAME, which CADCraft keeps as its DXF groups without modelling it, is written to
    /// the DWG with its data: it isn't in the list of what the writer left out.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn ole_frames_are_written_with_their_data() {
        let ole = "  0\nOLE2FRAME\n  8\n0\n100\nAcDbEntity\n100\nAcDbOle2Frame\n 70\n2\n 10\n1.0\n 20\n9.0\n 30\n0.0\n 11\n8.0\n 21\n2.0\n 31\n0.0\n 71\n2\n 72\n0\n 73\n1\n 90\n4\n310\nDEADBEEF\n  1\nOLE\n";
        let dxf =
            format!("  0\nSECTION\n  2\nHEADER\n  9\n$ACADVER\n  1\nAC1032\n  0\nENDSEC\n  0\nSECTION\n  2\nENTITIES\n{ole}  0\nENDSEC\n  0\nEOF\n");
        for version in ["AC1015", "AC1018", "AC1032"] {
            let (dwg, unwritten) = dxf_to_dwg_noted(dxf.as_bytes(), version).unwrap();
            assert!(unwritten.is_empty(), "{version} {unwritten:?}");
            let back = acadrust::DwgReader::from_stream(std::io::Cursor::new(dwg)).read().unwrap();
            let frames: Vec<Vec<u8>> = back
                .entities()
                .filter_map(|e| match e {
                    acadrust::entities::EntityType::Ole2Frame(o) => Some(o.encoded_payload()),
                    _ => None,
                })
                .collect();
            assert_eq!(frames, [vec![0xDE, 0xAD, 0xBE, 0xEF]], "{version}");
        }
    }

    /// A FIELD read from a pre-2007 DXF keeps its format (group 4) only in `Field::format`, which
    /// acadrust's DWG writer writes just for versions before 2007: saved as DWG 2007 or later the
    /// format (`dd/MM/yyyy`) was lost. A 2007+ field with its own format is written as it is.
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn field_formats_survive_saving_an_older_drawing_as_dwg_2007_or_later() {
        let formats = |dwg: Vec<u8>| -> Vec<String> {
            let back = acadrust::DwgReader::from_stream(std::io::Cursor::new(dwg)).read().unwrap();
            back.objects
                .values()
                .filter_map(|o| match o {
                    acadrust::objects::ObjectType::Field(f) => Some(f.value.format.clone()),
                    _ => None,
                })
                .collect()
        };
        for source in ["AC1015", "AC1018"] {
            let dxf = format!(
                "  0\nSECTION\n  2\nHEADER\n  9\n$ACADVER\n  1\n{source}\n  0\nENDSEC\n  0\nSECTION\n  2\nCLASSES\n  0\nCLASS\n  1\nFIELD\n  2\nAcDbField\n  3\nObjectDBX Classes\n 90\n0\n 91\n0\n  0\nENDSEC\n  0\nSECTION\n  2\nOBJECTS\n  0\nFIELD\n  5\nA1F\n330\n1F\n  1\nAcVar\n  2\n\\AcVar Date\n  4\ndd/MM/yyyy\n 90\n0\n 97\n0\n 91\n0\n 92\n0\n 94\n0\n 95\n0\n 96\n0\n300\n\n  0\nENDSEC\n  0\nEOF\n"
            );
            assert_eq!(formats(dxf_to_dwg_as(dxf.as_bytes(), "AC1032").unwrap()), ["dd/MM/yyyy"], "{source}");
        }
        let mut doc = acadrust::CadDocument::new();
        doc.classes.add_or_update(acadrust::classes::DxfClass::new("FIELD", "AcDbField"));
        let handle = doc.allocate_handle();
        let field = acadrust::objects::Field {
            handle,
            owner: doc.header.named_objects_dict_handle,
            evaluator_id: "AcVar".into(),
            code: "\\AcVar Date".into(),
            value: acadrust::entities::CellValue { format: "%lu2".into(), ..Default::default() },
            ..Default::default()
        };
        doc.objects.insert(handle, acadrust::objects::ObjectType::Field(field));
        let mut dxf = Vec::new();
        acadrust::DxfWriter::new(&doc).write_to_writer(&mut dxf).unwrap();
        assert_eq!(formats(dxf_to_dwg_as(&dxf, "AC1032").unwrap()), ["%lu2"]);
    }

    /// A FIELD record as an AC1015/AC1018 DXF writes it, its format `dd/MM/yyyy` in group 4.
    #[cfg(not(no_dwg_bridge))]
    fn legacy_field(handle: acadrust::Handle, owner: acadrust::Handle) -> String {
        format!(
            "  0\r\nFIELD\r\n  5\r\n{handle:X}\r\n330\r\n{owner:X}\r\n  1\r\nAcVar\r\n  2\r\n\\AcVar Date\r\n  4\r\ndd/MM/yyyy\r\n 90\r\n0\r\n 97\r\n0\r\n 91\r\n0\r\n 92\r\n0\r\n 94\r\n0\r\n 95\r\n0\r\n 96\r\n0\r\n300\r\n\r\n"
        )
    }

    /// The FIELD formats of a DWG by handle: `value.format` from 2007, `Field::format` before.
    #[cfg(not(no_dwg_bridge))]
    fn dwg_field_formats(dwg: Vec<u8>) -> Vec<(u64, String)> {
        let back = acadrust::DwgReader::from_stream(std::io::Cursor::new(dwg)).read().unwrap();
        let mut formats: Vec<(u64, String)> = back
            .objects
            .values()
            .filter_map(|o| match o {
                acadrust::objects::ObjectType::Field(f) => Some((f.handle.into(), f.pre2007_format().to_string())),
                _ => None,
            })
            .collect();
        formats.sort();
        formats
    }

    /// CADCraft's R2000 DXF of a drawing with fields declares AC1015 (or the drawing's AC1018)
    /// and is read as the `kept` version, for which acadrust skips group 4: an older drawing's own
    /// field lost its format (`dd/MM/yyyy`) in the DWG (#1580 review).
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn field_formats_survive_a_kept_version_newer_than_the_drawing() {
        for source in ["AC1015", "AC1018"] {
            for kept in ["AC1024", "AC1032"] {
                let owner = acadrust::Handle::new(0x1F);
                let legacy = legacy_field(acadrust::Handle::new(0xA1F), owner);
                let dxf = format!(
                    "  0\r\nSECTION\r\n  2\r\nHEADER\r\n  9\r\n$ACADVER\r\n  1\r\n{source}\r\n  0\r\nENDSEC\r\n  0\r\nSECTION\r\n  2\r\nCLASSES\r\n  0\r\nCLASS\r\n  1\r\nFIELD\r\n  2\r\nAcDbField\r\n  3\r\nObjectDBX Classes\r\n 90\r\n0\r\n 91\r\n0\r\n  0\r\nENDSEC\r\n  0\r\nSECTION\r\n  2\r\nOBJECTS\r\n{legacy}  0\r\nENDSEC\r\n  0\r\nEOF\r\n"
                );
                for version in ["AC1032", "AC1018"] {
                    let got = dwg_field_formats(dxf_to_dwg_kept_as(dxf.as_bytes(), version, kept).unwrap());
                    assert_eq!(got, [(0xA1F, "dd/MM/yyyy".to_string())], "{source} kept {kept} as {version}");
                }
            }
        }
    }

    /// The same DXF with a field carried over from a 2007+ file next to the drawing's own: the
    /// carried-over one keeps its own `value.format` (`%lu2`), the drawing's own its group 4
    /// format (`dd/MM/yyyy`).
    #[cfg(not(no_dwg_bridge))]
    #[test]
    fn field_formats_survive_a_kept_version_with_carried_over_and_own_fields() {
        for source in ["AC1015", "AC1018"] {
            for kept in ["AC1024", "AC1032"] {
                // The carried-over field as acadrust writes 2007+ DXF, the drawing's own field in
                // the old layout, under the older version.
                let mut doc = acadrust::CadDocument::new();
                doc.classes.add_or_update(acadrust::classes::DxfClass::new("FIELD", "AcDbField"));
                let (carried, own) = (doc.allocate_handle(), doc.allocate_handle());
                let field = acadrust::objects::Field {
                    handle: carried,
                    owner: doc.header.named_objects_dict_handle,
                    evaluator_id: "AcVar".into(),
                    code: "\\AcVar Date".into(),
                    value: acadrust::entities::CellValue { format: "%lu2".into(), ..Default::default() },
                    ..Default::default()
                };
                doc.objects.insert(carried, acadrust::objects::ObjectType::Field(field));
                let mut dxf = Vec::new();
                acadrust::DxfWriter::new(&doc).write_to_writer(&mut dxf).unwrap();
                let dxf = String::from_utf8(dxf).unwrap();
                let dxf = dxf.replacen("$ACADVER\r\n  1\r\nAC1032\r\n", &format!("$ACADVER\r\n  1\r\n{source}\r\n"), 1);
                let at = dxf.find("  0\r\nFIELD\r\n").unwrap();
                let dxf = format!("{}{}{}", &dxf[..at], legacy_field(own, doc.header.named_objects_dict_handle), &dxf[at..]);
                assert!(dxf.contains(&format!("$ACADVER\r\n  1\r\n{source}\r\n")));
                for version in ["AC1032", "AC1018"] {
                    let got = dwg_field_formats(dxf_to_dwg_kept_as(dxf.as_bytes(), version, kept).unwrap());
                    let mut want = vec![(carried.into(), "%lu2".to_string()), (own.into(), "dd/MM/yyyy".to_string())];
                    want.sort();
                    assert_eq!(got, want, "mixed {source} kept {kept} as {version}");
                }
            }
        }
    }
}

#[cfg(all(test, not(no_dwg_bridge)))]
mod bridge {
    use std::io::Cursor;

    use super::*;

    /// Original fixture from Autodesk's 2007/2010 DXF VISUALSTYLE fields, for BreenMac's
    /// report #3240 (CADCraft #3393). No CAD application or external drawing produced it.
    fn visualstyle_dxf(tail: &str) -> Vec<u8> {
        format!(
            "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1021\n0\nENDSEC\n\
             0\nSECTION\n2\nENTITIES\n0\nLINE\n5\n50\n100\nAcDbEntity\n8\n0\n\
             100\nAcDbLine\n10\n1\n20\n2\n30\n0\n11\n4\n21\n6\n31\n0\n0\nENDSEC\n\
             0\nSECTION\n2\nOBJECTS\n0\nDICTIONARY\n5\nC\n330\n0\n100\nAcDbDictionary\n281\n1\n3\nACAD_VISUALSTYLE\n350\nD\n\
             0\nDICTIONARY\n5\nD\n330\nC\n100\nAcDbDictionary\n281\n1\n3\nFixed\n350\nE\n\
             0\nVISUALSTYLE\n5\nE\n330\nD\n100\nAcDbVisualStyle\n2\nFixed\n70\n0\n71\n1\n72\n1\n73\n0\n\
             90\n0\n40\n0.6\n41\n0.6\n62\n7\n63\n7\n74\n1\n91\n0\n291\n0\n{tail}0\nENDSEC\n0\nEOF\n"
        )
        .into_bytes()
    }

    #[test]
    fn dwg2007_reports_fixed_visualstyle_omissions() {
        let dxf = visualstyle_dxf("");
        let original = dxf.clone();
        let source = acadrust::DxfReader::from_reader(Cursor::new(dxf.clone())).unwrap().read().unwrap();
        assert!(matches!(source.objects.get(&acadrust::Handle::new(0xE)), Some(acadrust::objects::ObjectType::VisualStyle(_))));
        assert_eq!(source.entities().filter(|e| matches!(e, acadrust::entities::EntityType::Line(_))).count(), 1);
        let (dwg, unwritten) = dxf_to_dwg_noted(&dxf, "AC1021").unwrap();
        assert!(is_dwg(&dwg));
        assert_eq!(version(&dwg).as_deref(), Some("AC1021"));
        assert_eq!(dxf, original, "conversion leaves the caller's original DXF unchanged");
        assert_eq!(
            unwritten,
            [("VISUALSTYLE".to_string(), 1)].into_iter().collect::<Unwritten>(),
            "fixed-property VISUALSTYLE omission must be reported"
        );
        let back = acadrust::DwgReader::from_stream(Cursor::new(dwg)).read().unwrap();
        assert_eq!(back.entities().filter(|e| matches!(e, acadrust::entities::EntityType::Line(_))).count(), 1);
        assert!(!matches!(back.objects.get(&acadrust::Handle::new(0xE)), Some(acadrust::objects::ObjectType::VisualStyle(_))));
    }

    #[test]
    fn fixed_visualstyle_tag_presence_survives_text_and_binary() {
        for (tail, omitted) in
            [("", true), ("176\n0\n", false), ("177\n0\n", false), ("176\n0\n177\n0\n", false), ("100\nOtherSubclass\n176\n0\n", true)]
        {
            let ascii = visualstyle_dxf(tail);
            let tags = craft_dxf::parse_with_limit(&ascii, ascii.len()).unwrap();
            let binary = craft_dxf::write_binary(&tags, true).unwrap();
            for bytes in [&ascii, &binary] {
                let doc = acadrust::DxfReader::from_reader(Cursor::new(bytes.to_vec())).unwrap().read().unwrap();
                assert!(matches!(doc.objects.get(&acadrust::Handle::new(0xE)), Some(acadrust::objects::ObjectType::VisualStyle(_))));
                let fixed = native::fixed_visualstyles(bytes, &doc).unwrap();
                assert_eq!(fixed.contains(&acadrust::Handle::new(0xE)), omitted, "tail {tail:?}, binary {}", craft_dxf::is_binary(bytes));
                let (_, report) = dxf_to_dwg_noted(bytes, "AC1021").unwrap();
                assert_eq!(report.get("VISUALSTYLE").copied().unwrap_or(0), usize::from(omitted));
            }
        }
        // Opacity is a fixed field in Autodesk's 2007 VISUALSTYLE table too, even without
        // the smaller set of fixed fields exposed directly by acadrust's typed model.
        let full = visualstyle_dxf("");
        let fixed = full.windows(b"70\n0\n".len()).position(|w| w == b"70\n0\n").unwrap();
        let mut opacity = full[..fixed].to_vec();
        opacity.extend_from_slice(b"40\n0.6\n0\nENDSEC\n0\nEOF\n");
        let tags = craft_dxf::parse_with_limit(&opacity, opacity.len()).unwrap();
        let binary = craft_dxf::write_binary(&tags, true).unwrap();
        for bytes in [&opacity, &binary] {
            let doc = acadrust::DxfReader::from_reader(Cursor::new(bytes.to_vec())).unwrap().read().unwrap();
            assert!(matches!(doc.objects.get(&acadrust::Handle::new(0xE)), Some(acadrust::objects::ObjectType::VisualStyle(_))));
            assert!(native::fixed_visualstyles(bytes, &doc).unwrap().contains(&acadrust::Handle::new(0xE)));
            let (_, report) = dxf_to_dwg_noted(bytes, "AC1021").unwrap();
            assert_eq!(report.get("VISUALSTYLE"), Some(&1), "opacity-only fixed style, binary {}", craft_dxf::is_binary(bytes));
        }
        let doc = acadrust::DxfReader::from_reader(Cursor::new(full.clone())).unwrap().read().unwrap();
        for (tail, omitted) in
            [("0\nXRECORD\n5\nF\n100\nAcDbVisualStyle\n176\n0\n", true), ("176\n0\n0\nXRECORD\n5\nF\n100\nAcDbVisualStyle\n70\n0\n", false)]
        {
            let ascii = visualstyle_dxf(tail);
            let tags = craft_dxf::parse_with_limit(&ascii, ascii.len()).unwrap();
            let binary = craft_dxf::write_binary(&tags, true).unwrap();
            for bytes in [&ascii, &binary] {
                let fixed = native::fixed_visualstyles(bytes, &doc).unwrap();
                assert_eq!(fixed.contains(&acadrust::Handle::new(0xE)), omitted, "an adjacent record cannot change the style layout");
            }
        }
        let malformed = String::from_utf8(full).unwrap().replace("0\nENDSEC\n0\nEOF\n", "broken\nvalue\n");
        assert!(native::fixed_visualstyles(malformed.as_bytes(), &doc).is_err(), "later malformed data cannot leave a partial success");
    }

    #[test]
    fn omitted_visualstyle_references_are_cleared() {
        use acadrust::entities::{EntityType, Table, Viewport};
        use acadrust::objects::{DictionaryWithDefault, Layout, ObjectType, PlotSettings, VisualStyle};
        use acadrust::tables::{VPort, View};
        use acadrust::{Handle, types::Vector3};

        let dxf = visualstyle_dxf("");
        let mut doc = acadrust::DxfReader::from_reader(Cursor::new(dxf.clone())).unwrap().read().unwrap();
        let gone = Handle::new(0xE);
        let dictionary = Handle::new(0xD);
        let kept = doc.allocate_handle();
        let mut style = VisualStyle::new();
        style.handle = kept;
        style.owner = dictionary;
        style.description = "Kept".to_string();
        doc.objects.insert(kept, ObjectType::VisualStyle(style));
        let Some(ObjectType::Dictionary(entries)) = doc.objects.get_mut(&dictionary) else { panic!("fixture style dictionary") };
        entries.add_entry("Kept", kept);
        entries.add_entry("Duplicate", gone);
        entries.add_entry("Duplicate", kept);
        entries.hard_owner_entries = ["FIXED", "Kept", "Duplicate", "already-orphan"].map(str::to_string).into();
        doc.header.acad_visualstyle_dict_handle = dictionary;
        let root = doc.header.acad_visualstyle_dict_handle;
        let mut default_dictionaries = Vec::new();
        for (name, target) in [("OmittedDefault", gone), ("RetainedDefault", kept)] {
            let mut defaults = DictionaryWithDefault::new();
            defaults.handle = doc.allocate_handle();
            defaults.owner = dictionary;
            defaults.default_handle = target;
            defaults.entries = vec![("Omitted".to_string(), gone), ("Retained".to_string(), kept)];
            let handle = defaults.handle;
            doc.objects.insert(handle, ObjectType::DictionaryWithDefault(defaults));
            let Some(ObjectType::Dictionary(entries)) = doc.objects.get_mut(&dictionary) else { panic!("style dictionary retained") };
            entries.add_entry(name, handle);
            default_dictionaries.push((handle, target));
        }
        let Some(line) = doc.entities_mut().find(|e| matches!(e, EntityType::Line(_))) else { panic!("fixture LINE") };
        line.common_mut().full_visual_style_handle = Some(gone);
        line.common_mut().face_visual_style_handle = Some(kept);
        line.common_mut().edge_visual_style_handle = Some(gone);
        let mut handles = Vec::new();
        for (name, target) in [("Dropped", gone), ("Retained", kept)] {
            let mut view = View::new(name);
            view.handle = doc.allocate_handle();
            view.visual_style_handle = target;
            doc.views.add(view).unwrap();
            let mut vport = VPort::new(name);
            vport.handle = doc.allocate_handle();
            vport.visual_style_handle = target;
            doc.vports.add(vport).unwrap();
            let mut viewport = Viewport::new();
            viewport.visual_style_handle = target;
            viewport.shade_plot_handle = target;
            viewport.common.full_visual_style_handle = Some(target);
            let viewport = doc.add_entity(EntityType::Viewport(Box::new(viewport))).unwrap();
            let mut layout = Layout::new(name);
            layout.handle = doc.allocate_handle();
            layout.visual_style_handle = target;
            let layout_handle = layout.handle;
            doc.objects.insert(layout_handle, ObjectType::Layout(layout));
            let mut settings = PlotSettings::new(name);
            settings.handle = doc.allocate_handle();
            settings.visual_style_handle = target;
            let settings_handle = settings.handle;
            doc.objects.insert(settings_handle, ObjectType::PlotSettings(settings));
            handles.push((name, target, viewport, layout_handle, settings_handle));
        }
        let mut table = Table::new(Vector3::ZERO, 1, 1);
        table.common.full_visual_style_handle = Some(gone);
        table.common.edge_visual_style_handle = Some(kept);
        let table_handle = doc.allocate_handle();
        table.common.handle = table_handle;
        doc.objects.insert(table_handle, ObjectType::TableContent(table));
        let fixed = native::fixed_visualstyles(&dxf, &doc).unwrap();
        assert_eq!(fixed, [gone].into_iter().collect());
        let report = native::drop_unwritable(&mut doc, &fixed);
        assert_eq!(report, [("VISUALSTYLE".to_string(), 1)].into_iter().collect::<Unwritten>());
        assert!(!doc.objects.contains_key(&gone));
        assert!(matches!(doc.objects.get(&kept), Some(ObjectType::VisualStyle(_))));
        assert_eq!(doc.header.acad_visualstyle_dict_handle, root, "the retained dictionary's header handle stays valid");
        let Some(ObjectType::Dictionary(entries)) = doc.objects.get(&dictionary) else { panic!("style dictionary retained") };
        assert!(!entries.entries.iter().any(|(_, h)| *h == gone));
        assert!(entries.entries.iter().any(|(name, h)| name == "Kept" && *h == kept));
        assert_eq!(entries.hard_owner_entries, ["Kept", "Duplicate", "already-orphan"]);
        for (handle, target) in default_dictionaries {
            let Some(ObjectType::DictionaryWithDefault(defaults)) = doc.objects.get(&handle) else { panic!("default dictionary retained") };
            let expected = if target == gone { Handle::NULL } else { kept };
            assert_eq!(defaults.default_handle, expected, "only an omitted default is cleared");
            assert_eq!(defaults.entries, [("Retained".to_string(), kept)], "retained entries stay reachable");
        }
        let line = doc.entities().find(|e| matches!(e, EntityType::Line(_))).unwrap();
        assert_eq!(line.common().full_visual_style_handle, None);
        assert_eq!(line.common().edge_visual_style_handle, None);
        assert_eq!(line.common().face_visual_style_handle, Some(kept));
        for (name, target, viewport, layout, settings) in handles {
            let expected = if target == gone { Handle::NULL } else { kept };
            assert_eq!(doc.views.get(name).unwrap().visual_style_handle, expected);
            assert_eq!(doc.vports.get(name).unwrap().visual_style_handle, expected);
            let Some(EntityType::Viewport(view)) = doc.get_entity(viewport) else { panic!("viewport retained") };
            assert_eq!(view.visual_style_handle, expected);
            assert_eq!(view.shade_plot_handle, expected);
            assert_eq!(view.common.full_visual_style_handle, (!expected.is_null()).then_some(kept));
            let Some(ObjectType::Layout(layout)) = doc.objects.get(&layout) else { panic!("layout retained") };
            assert_eq!(layout.visual_style_handle, expected);
            let Some(ObjectType::PlotSettings(settings)) = doc.objects.get(&settings) else { panic!("plot settings retained") };
            assert_eq!(settings.visual_style_handle, expected);
        }
        let Some(ObjectType::TableContent(table)) = doc.objects.get(&table_handle) else { panic!("table content retained") };
        assert_eq!(table.common.full_visual_style_handle, None);
        assert_eq!(table.common.edge_visual_style_handle, Some(kept));
    }

    #[test]
    fn visualstyle_controls_keep_modern_and_other_paths() {
        use acadrust::objects::ObjectType;
        let original = visualstyle_dxf("");
        let source = String::from_utf8(original.clone()).unwrap();
        for target in ["AC1018", "AC1024", "AC1032"] {
            let (dwg, report) = dxf_to_dwg_noted(&original, target).unwrap();
            assert_eq!(version(&dwg).as_deref(), Some(target));
            assert!(report.is_empty(), "{target}: {report:?}");
        }
        let default = dxf_to_dwg(&original).unwrap();
        assert_eq!(version(&default).as_deref(), Some("AC1021"));
        let (_, report) = dxf_to_dwg_kept_noted(source.replace("AC1021", "AC1015").as_bytes(), "AC1021", "AC1032").unwrap();
        assert_eq!(report.get("VISUALSTYLE"), Some(&1), "final target, not kept/source version, selects the omission");
        let newer = source.replace("AC1021", "AC1032").into_bytes();
        let (dwg, report) = dxf_to_dwg_noted(&newer, "AC1032").unwrap();
        assert!(report.is_empty());
        let dxf = dwg_to_dxf(&dwg).unwrap();
        let back = acadrust::DxfReader::from_reader(Cursor::new(dxf)).unwrap().read().unwrap();
        assert!(
            back.objects.values().any(|o| matches!(o, ObjectType::VisualStyle(s) if s.description == "Fixed")),
            "the DXF read path retains the style"
        );
        let mut no_style = acadrust::CadDocument::new();
        no_style.objects.retain(|_, object| !matches!(object, ObjectType::VisualStyle(_)));
        assert!(!no_style.objects.values().any(|object| matches!(object, ObjectType::VisualStyle(_))));
        no_style.version = acadrust::DxfVersion::AC1021;
        assert!(native::fixed_visualstyles(b"not DXF", &no_style).unwrap().is_empty(), "no style needs no extra parse");
        let mut doc = acadrust::DxfReader::from_reader(Cursor::new(original.clone())).unwrap().read().unwrap();
        assert!(native::fixed_visualstyles(b"not DXF", &doc).is_err(), "inspection failure cannot silently write a known candidate");
        doc.version = acadrust::DxfVersion::AC1032;
        assert!(native::fixed_visualstyles(b"not DXF", &doc).unwrap().is_empty(), "other targets need no extra parse");
        let empty = original.windows(b"70\n0\n".len()).position(|w| w == b"70\n0\n").unwrap();
        let mut empty_subclass = original.clone();
        empty_subclass.splice(empty.., b"0\nENDSEC\n0\nEOF\n".iter().copied());
        let doc = acadrust::DxfReader::from_reader(Cursor::new(empty_subclass.clone())).unwrap().read().unwrap();
        assert!(matches!(doc.objects.get(&acadrust::Handle::new(0xE)), Some(ObjectType::VisualStyle(_))));
        assert!(native::fixed_visualstyles(&empty_subclass, &doc).unwrap().is_empty(), "no fixed fields is not fixed-layout evidence");
        assert_eq!(original, visualstyle_dxf(""));
    }
}
