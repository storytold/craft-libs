//! Exceptions that nothing handles, on Windows.
//!
//! The filter runs on the crashed thread, which can hold the heap's lock or have a few kilobytes of stack left. So it
//! only notes what happened and wakes a thread that [`install`] started, which opens the log and writes. When that thread
//! needs a lock the crashed one holds, the filter stops waiting after [`WAIT_MS`], and the crash goes on.

use std::ffi::c_void;
use std::io;
use std::os::windows::ffi::OsStrExt as _;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicPtr, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_APPEND_DATA, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_ALWAYS, WriteFile,
};
use windows_sys::Win32::System::Diagnostics::Debug::{
    EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS, LPTOP_LEVEL_EXCEPTION_FILTER, SetUnhandledExceptionFilter,
};
use windows_sys::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW, GetModuleHandleExW,
};
use windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows_sys::Win32::System::Threading::{CreateEventW, GetCurrentThreadId, INFINITE, ResetEvent, SetEvent, WaitForSingleObject};

use crate::entry::Text;
use crate::slot::{Slot, value_or_wait};

/// How long a crashed thread waits for the entry.
const WAIT_MS: u32 = 2_000;
/// The most characters of a path Windows takes.
const MAX_PATH_UNITS: usize = 32_768;
/// The stack of the writing thread.
const WRITER_STACK: usize = 128 * 1024;
/// The 100 ns steps from 1601, where a `FILETIME` starts, to 1970, and those of a second.
const UNIX_EPOCH_TICKS: u64 = 116_444_736_000_000_000;
const TICKS_PER_SEC: u64 = 10_000_000;

const ACCESS_VIOLATION: u32 = 0xC000_0005;
const IN_PAGE_ERROR: u32 = 0xC000_0006;

/// What the writing thread needs, made by [`install`].
struct Prepared {
    head: Box<[u8]>,
    /// The log folder with a separator after it.
    dir: Box<[u16]>,
    /// The thread that called [`install`].
    main: u32,
}

/// The latest [`Prepared`]. None is ever freed: the writing thread can be reading it.
static PREPARED: AtomicPtr<Prepared> = AtomicPtr::new(null_mut());
/// The filter that was there before.
static BEFORE: OnceLock<LPTOP_LEVEL_EXCEPTION_FILTER> = OnceLock::new();
/// The event that [`install`] sets once [`BEFORE`] is there.
static SAVED: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
/// Taken by the thread that notes its crash.
static SLOT: Slot = Slot::new();
/// The event that wakes the writing thread, and the one that it sets when it is done.
static CRASHED: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static WRITTEN: AtomicPtr<c_void> = AtomicPtr::new(null_mut());

/// The crash, as the filter noted it.
static CODE: AtomicU32 = AtomicU32::new(0);
static THREAD: AtomicU32 = AtomicU32::new(0);
static AT: AtomicU64 = AtomicU64::new(0);
/// For a memory access: 0 a read, 1 a write, 8 running code; and the address. [`NO_ACCESS`] for every other exception.
static ACCESS: AtomicU64 = AtomicU64::new(NO_ACCESS);
static ADDRESS: AtomicU64 = AtomicU64::new(0);
const NO_ACCESS: u64 = u64::MAX;

pub(crate) fn install(head: Box<[u8]>, dir: &Path) -> io::Result<()> {
    static INSTALLED: Mutex<bool> = Mutex::new(false);
    std::fs::create_dir_all(dir)?;
    // The canonical form has the prefix that long paths need. Some network and memory drives don't give one.
    let dir = std::fs::canonicalize(dir).or_else(|_| std::path::absolute(dir))?;
    if !dir.is_dir() {
        return Err(io::ErrorKind::NotADirectory.into());
    }
    let dir = dir.as_os_str().encode_wide().chain([u16::from(b'\\')]).collect();
    let mut installed = INSTALLED.lock().unwrap_or_else(PoisonError::into_inner);
    // SAFETY: `GetCurrentThreadId` has no preconditions.
    let main = unsafe { GetCurrentThreadId() };
    PREPARED.store(Box::leak(Box::new(Prepared { head, dir, main })), Ordering::Release);
    if !*installed {
        CRASHED.store(event(false)?, Ordering::Release);
        WRITTEN.store(event(true)?, Ordering::Release);
        SAVED.store(event(true)?, Ordering::Release);
        let path = vec![0_u16; MAX_PATH_UNITS];
        std::thread::Builder::new().name("native-crash".into()).stack_size(WRITER_STACK).spawn(move || write_when_crashed(path))?;
        // SAFETY: the filter has the type the call asks for and stays in memory with the program.
        let before = unsafe { SetUnhandledExceptionFilter(Some(on_exception)) };
        let _ = BEFORE.set(before);
        // Another thread can crash since the call above, and its filter waits for the earlier one.
        // SAFETY: the handle is an event that is never closed.
        unsafe { SetEvent(SAVED.load(Ordering::Acquire)) };
        *installed = true;
    }
    Ok(())
}

/// An event that is never closed. With `stays_set` it lets every thread that waits for it go on, else one.
fn event(stays_set: bool) -> io::Result<HANDLE> {
    // SAFETY: null arguments ask for the default security and no name.
    let event = unsafe { CreateEventW(null(), i32::from(stays_set), 0, null()) };
    if event.is_null() { Err(io::Error::last_os_error()) } else { Ok(event) }
}

/// The filter: has the entry written, then passes the exception on.
unsafe extern "system" fn on_exception(info: *const EXCEPTION_POINTERS) -> i32 {
    let took_slot = SLOT.take();
    if took_slot {
        // SAFETY: the system passes valid pointers.
        unsafe { note(info) };
        // SAFETY: the handle is an event that is never closed.
        unsafe { SetEvent(CRASHED.load(Ordering::Acquire)) };
    }
    // A thread that crashes while another's entry is written waits too, because its own crash ends the process.
    // SAFETY: the handle is an event that is never closed.
    unsafe { WaitForSingleObject(WRITTEN.load(Ordering::Acquire), WAIT_MS) };
    let before = value_or_wait(&BEFORE, || {
        // SAFETY: the handle is an event that is never closed.
        unsafe { WaitForSingleObject(SAVED.load(Ordering::Acquire), WAIT_MS) };
    });
    let answer = match before {
        // SAFETY: the system gave this filter, and gets back what it answers for the same exception.
        Some(Some(before)) => unsafe { before(info) },
        _ => EXCEPTION_CONTINUE_SEARCH,
    };
    // The process goes on, and a later crash can get its own entry. When the writer is not done yet, it frees the slot.
    if took_slot && answer == EXCEPTION_CONTINUE_EXECUTION && SLOT.leave() {
        free_slot();
    }
    answer
}

/// Makes [`SLOT`] free for the next crash, once the writing thread has set [`WRITTEN`]. That is the next thing it does
/// after it leaves the slot, and it needs no lock for it, so the wait ends. An event set later would end the next
/// crash's wait too early.
fn free_slot() {
    let written = WRITTEN.load(Ordering::Acquire);
    // SAFETY: the handle is an event that is never closed.
    unsafe { WaitForSingleObject(written, INFINITE) };
    // SAFETY: as above.
    unsafe { ResetEvent(written) };
    SLOT.free();
}

/// Notes the exception for the writing thread.
///
/// # Safety
///
/// `info` is null or the pointer the system passed to the filter.
unsafe fn note(info: *const EXCEPTION_POINTERS) {
    // SAFETY: `GetCurrentThreadId` has no preconditions.
    THREAD.store(unsafe { GetCurrentThreadId() }, Ordering::Relaxed);
    ACCESS.store(NO_ACCESS, Ordering::Relaxed);
    // SAFETY: by the contract above, each pointer is null or valid, and `as_ref` answers `None` for null.
    let Some(record) = (unsafe { info.as_ref().and_then(|info| info.ExceptionRecord.as_ref()) }) else { return };
    let code = record.ExceptionCode.cast_unsigned();
    CODE.store(code, Ordering::Relaxed);
    AT.store(record.ExceptionAddress.addr() as u64, Ordering::Relaxed);
    if let (ACCESS_VIOLATION | IN_PAGE_ERROR, 2.., [access, address, ..]) = (code, record.NumberParameters, record.ExceptionInformation) {
        ACCESS.store(access as u64, Ordering::Relaxed);
        ADDRESS.store(address as u64, Ordering::Relaxed);
    }
}

/// The writing thread: `path` is its buffer for a file's path.
fn write_when_crashed(mut path: Vec<u16>) {
    // SAFETY: the handle is an event that is never closed.
    while unsafe { WaitForSingleObject(CRASHED.load(Ordering::Acquire), INFINITE) } == WAIT_OBJECT_0 {
        // SAFETY: the pointer is null or a leaked `Prepared`.
        if let Some(prepared) = unsafe { PREPARED.load(Ordering::Acquire).as_ref() } {
            write_entry(prepared, &mut path);
        }
        // Before the event: the crashed thread that it wakes then frees the slot itself, so when that thread goes on and
        // crashes again, the slot is free. In the other order, the second crash could find the slot taken and leave no entry.
        let crashed_thread_went_on = SLOT.leave();
        // SAFETY: the handle is an event that is never closed.
        unsafe { SetEvent(WRITTEN.load(Ordering::Acquire)) };
        if crashed_thread_went_on {
            free_slot();
        }
    }
}

fn write_entry(prepared: &Prepared, path: &mut [u16]) {
    let now = unix_secs();
    let mut text = Text::new();
    text.file_name(now);
    let name = text.bytes().iter().copied().map(u16::from);
    let units = prepared.dir.iter().copied().chain(name).chain([0]);
    if prepared.dir.len() + text.bytes().len() >= path.len() {
        return;
    }
    path.iter_mut().zip(units).for_each(|(place, unit)| *place = unit);
    let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    // SAFETY: `path` ends with a zero, and null arguments ask for the default security and no template.
    let log = unsafe { CreateFileW(path.as_ptr(), FILE_APPEND_DATA, share, null(), OPEN_ALWAYS, FILE_ATTRIBUTE_NORMAL, null_mut()) };
    if log == INVALID_HANDLE_VALUE {
        return;
    }
    let code = CODE.load(Ordering::Relaxed);
    let at = AT.load(Ordering::Relaxed);
    text.clear();
    text.first_line(&prepared.head, now);
    text.text(b"native crash: exception ");
    text.hex(u64::from(code));
    text.text(meaning(code));
    let access: &[u8] = match ACCESS.load(Ordering::Relaxed) {
        NO_ACCESS => b"",
        0 => b", read of address ",
        1 => b", write to address ",
        8 => b", code at address ",
        _ => b", address ",
    };
    if !access.is_empty() {
        text.text(access);
        text.hex(ADDRESS.load(Ordering::Relaxed));
    }
    text.place(Some(at), THREAD.load(Ordering::Relaxed) == prepared.main);
    // On its own: the module's name needs the loader's lock, which the crashed thread can hold.
    write_all(log, text.bytes());
    text.clear();
    module(at, path, &mut text);
    text.push(b'\n');
    write_all(log, text.bytes());
    // SAFETY: `log` is the file opened above.
    unsafe { CloseHandle(log) };
}

/// What an exception's code means.
fn meaning(code: u32) -> &'static [u8] {
    match code {
        ACCESS_VIOLATION => b" (invalid memory access)",
        IN_PAGE_ERROR => b" (memory could not be read from its file)",
        0xC000_001D => b" (illegal instruction)",
        0xC000_0096 => b" (privileged instruction)",
        0xC000_008D..=0xC000_0095 => b" (arithmetic error)",
        0xC000_00FD => b" (stack overflow)",
        0x8000_0002 => b" (misaligned memory access)",
        0x8000_0003 => b" (breakpoint)",
        0xE06D_7363 => b" (C++ exception)",
        _ => b"",
    }
}

fn unix_secs() -> u64 {
    let mut now = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    // SAFETY: `now` is a valid place to write to.
    unsafe { GetSystemTimeAsFileTime(&raw mut now) };
    let ticks = u64::from(now.dwHighDateTime) << 32 | u64::from(now.dwLowDateTime);
    ticks.saturating_sub(UNIX_EPOCH_TICKS) / TICKS_PER_SEC
}

fn write_all(file: HANDLE, mut bytes: &[u8]) {
    while !bytes.is_empty() {
        let mut written = 0;
        // SAFETY: the pointer and length are those of `bytes`, which is far shorter than 4 GiB.
        let done = unsafe { WriteFile(file, bytes.as_ptr(), bytes.len() as u32, &raw mut written, null_mut()) };
        if done == 0 || written == 0 {
            return;
        }
        bytes = bytes.get(written as usize..).unwrap_or_default();
    }
}

/// Adds the line that names the module the code at `at` is in; `path` is a buffer for its path.
fn module(at: u64, path: &mut [u16], text: &mut Text) {
    let mut module = null_mut();
    let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    // SAFETY: with these flags the second argument is an address to look up, which need not be valid.
    if unsafe { GetModuleHandleExW(flags, std::ptr::without_provenance(at as usize), &raw mut module) } == 0 {
        return;
    }
    // SAFETY: the pointer and length are those of `path`.
    let len = unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) };
    let path = path.get(..len as usize).unwrap_or_default();
    let name = path.rsplit(|unit| *unit == u16::from(b'\\')).next().unwrap_or_default();
    if name.is_empty() {
        return;
    }
    text.text(b"in ");
    text.name(char::decode_utf16(name.iter().copied()).map(|character| character.unwrap_or('?')));
    text.push(b'+');
    text.hex(at.wrapping_sub(module.addr() as u64));
    text.push(b'\n');
}
