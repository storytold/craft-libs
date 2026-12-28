//! Fatal signals on Linux, FreeBSD and macOS.
//!
//! The handler makes only calls that POSIX lists as safe in a signal handler, and on macOS `proc_regionfilename`, which
//! is one system call.

use std::ffi::c_void;
use std::io;
use std::os::fd::{AsRawFd as _, IntoRawFd as _};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use libc::c_int;

use crate::entry::Text;

/// The signals caught, with their names and what each means.
const SIGNALS: [(c_int, &[u8]); 6] = [
    (libc::SIGSEGV, b"SIGSEGV (invalid memory access)"),
    (libc::SIGBUS, b"SIGBUS (memory access error)"),
    (libc::SIGILL, b"SIGILL (illegal instruction)"),
    (libc::SIGFPE, b"SIGFPE (arithmetic error)"),
    (libc::SIGTRAP, b"SIGTRAP (trap)"),
    (libc::SIGABRT, b"SIGABRT (abort)"),
];
/// The stack [`install`] gives its thread for signals when the thread has none.
const SIGNAL_STACK: usize = 128 * 1024;
/// How often, and with how many nanoseconds between, a second crashing thread looks whether the first has its entry.
const WAITS: u32 = 200;
const WAIT_NANOS: libc::c_long = 10_000_000;

/// What the handler needs, made by [`install`].
struct Prepared {
    head: Box<[u8]>,
    /// The log folder.
    dir: c_int,
    /// The thread that called [`install`].
    main: libc::pthread_t,
}

/// The latest [`Prepared`]. None is ever freed: a handler can be reading it.
static PREPARED: AtomicPtr<Prepared> = AtomicPtr::new(null_mut());
/// What each of [`SIGNALS`] did before.
static BEFORE: OnceLock<[libc::sigaction; SIGNALS.len()]> = OnceLock::new();
/// A thread writes the entry, or has.
static TAKEN: AtomicBool = AtomicBool::new(false);
/// The entry is written.
static WRITTEN: AtomicBool = AtomicBool::new(false);

pub(crate) fn install(head: Box<[u8]>, dir: &Path) -> io::Result<()> {
    /// The descriptor of the log folder, which every later call points at its own folder, and whether the signals are
    /// caught.
    static INSTALLED: Mutex<(Option<c_int>, bool)> = Mutex::new((None, false));
    std::fs::create_dir_all(dir)?;
    let folder = std::fs::File::open(dir)?;
    if !folder.metadata()?.is_dir() {
        return Err(io::ErrorKind::NotADirectory.into());
    }
    let mut installed = INSTALLED.lock().unwrap_or_else(PoisonError::into_inner);
    let (descriptor, caught) = &mut *installed;
    let dir = match *descriptor {
        Some(dir) => {
            replace(dir, &folder)?;
            dir
        }
        None => *descriptor.insert(folder.into_raw_fd()),
    };
    // SAFETY: `pthread_self` has no preconditions.
    let main = unsafe { libc::pthread_self() };
    PREPARED.store(Box::leak(Box::new(Prepared { head, dir, main })), Ordering::Release);
    if !*caught {
        give_signal_stack()?;
        catch_signals()?;
        *caught = true;
    }
    Ok(())
}

/// Makes the descriptor `old` one of `new`'s file, in one step for a handler that uses it.
fn replace(old: c_int, new: &std::fs::File) -> io::Result<()> {
    // SAFETY: `old` is a descriptor this module opened and never closes, and `new` is open.
    if unsafe { libc::dup2(new.as_raw_fd(), old) } < 0 {
        return Err(io::Error::last_os_error());
    }
    // `dup2` does not keep the flag that a program this process starts gets no such descriptor.
    // SAFETY: as above.
    if unsafe { libc::fcntl(old, libc::F_SETFD, libc::FD_CLOEXEC) } < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// A stack for this thread's signals, so that the handler also runs when the thread's own stack is full. Rust's runtime
/// gives one to the main thread and to those it starts, and that one stays.
fn give_signal_stack() -> io::Result<()> {
    // SAFETY: zeroed bytes are a valid `stack_t`, and a null first argument only reads the current one into `now`.
    let mut now: libc::stack_t = unsafe { std::mem::zeroed() };
    // SAFETY: as above.
    check(unsafe { libc::sigaltstack(null(), &raw mut now) })?;
    if now.ss_flags & libc::SS_DISABLE == 0 {
        return Ok(());
    }
    let mut stack = vec![0_u8; SIGNAL_STACK];
    now.ss_sp = stack.as_mut_ptr().cast();
    now.ss_size = SIGNAL_STACK;
    now.ss_flags = 0;
    // SAFETY: `now` describes memory of that size. Once the system has it, it is never freed or used for anything else.
    check(unsafe { libc::sigaltstack(&raw const now, null_mut()) })?;
    std::mem::forget(stack);
    Ok(())
}

fn catch_signals() -> io::Result<()> {
    // SAFETY: zeroed bytes are a valid `sigaction`: the default action with an empty mask.
    let mut before: [libc::sigaction; SIGNALS.len()] = unsafe { std::mem::zeroed() };
    for ((signal, _), before) in SIGNALS.iter().zip(&mut before) {
        // SAFETY: a null second argument only reads the current action into `before`.
        check(unsafe { libc::sigaction(*signal, null(), before) })?;
    }
    // Before the first handler is in place: it reads them. A call after one that failed keeps the first ones.
    let before = BEFORE.get_or_init(|| before);
    // SAFETY: as above.
    let mut ours: libc::sigaction = unsafe { std::mem::zeroed() };
    let handler: extern "C" fn(c_int, *mut libc::siginfo_t, *mut c_void) = on_signal;
    ours.sa_sigaction = handler as usize;
    // Every signal waits while the handler runs. A fault in the handler then ends the process at once.
    // SAFETY: `sa_mask` is a valid signal set to write to.
    check(unsafe { libc::sigfillset(&raw mut ours.sa_mask) })?;
    for ((signal, _), before) in SIGNALS.into_iter().zip(before) {
        // A system call that the signal interrupts goes on, or fails with `EINTR`, as the earlier handler asked for. An
        // ignored signal interrupts none.
        let restart = if before.sa_sigaction == libc::SIG_IGN { libc::SA_RESTART } else { before.sa_flags & libc::SA_RESTART };
        ours.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK | restart;
        // SAFETY: `ours` names a handler of the type `SA_SIGINFO` asks for, which makes only signal-safe calls.
        check(unsafe { libc::sigaction(signal, &raw const ours, null_mut()) })?;
    }
    Ok(())
}

fn check(result: c_int) -> io::Result<()> {
    if result == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// What the handler was called for.
struct Crash {
    signal: c_int,
    /// The system's code for the fault; none when a program sent the signal.
    code: Option<c_int>,
    /// The address that could not be used.
    address: Option<u64>,
    /// The address of the instruction that crashed.
    at: Option<u64>,
}

/// Whether the processor caused the signal, instead of a program that sent it. The codes of a fault are above 0. Those of
/// a sent signal are 0 or below on Linux and from 0x10001 on FreeBSD.
#[cfg(not(target_os = "macos"))]
fn faulted(cause: &libc::siginfo_t, _context: *mut c_void) -> bool {
    (1..0x1_0000).contains(&cause.si_code)
}

/// Whether the processor caused the signal. On macOS a sent signal can have the same code as a fault.
/// The exception syndrome on arm64 can be left over from an earlier exception. A left-over memory abort can still make
/// a sent SIGSEGV or SIGBUS look like a fault. The earlier action then takes its place again and the signal is not sent
/// again. Rust's runtime also restores the action and lets the thread go on without this crate.
#[cfg(target_os = "macos")]
fn faulted(cause: &libc::siginfo_t, context: *mut c_void) -> bool {
    let Some(registers) = registers(context) else { return false };
    #[cfg(target_arch = "aarch64")]
    {
        /// The class of a system call in the exception syndrome register.
        const SYSTEM_CALL: u32 = 0x15;
        let class = registers.__es.__esr >> 26;
        let memory_abort = matches!(class, 0x20 | 0x21 | 0x22 | 0x24 | 0x25 | 0x26);
        match cause.si_signo {
            libc::SIGTRAP => class == 0x3c,
            libc::SIGFPE => class == 0x2c,
            libc::SIGSEGV | libc::SIGBUS => memory_abort,
            libc::SIGILL => class != SYSTEM_CALL && !memory_abort,
            _ => false,
        }
    }
    #[cfg(target_arch = "x86_64")]
    {
        let _ = cause;
        /// The processor's own exceptions have the numbers below this one.
        const FIRST_INTERRUPT: u16 = 32;
        registers.__es.__trapno < FIRST_INTERRUPT
    }
}

/// Where the calling thread's `errno` is.
pub(crate) fn errno() -> *mut c_int {
    // SAFETY: the call has no preconditions.
    #[cfg(target_os = "linux")]
    return unsafe { libc::__errno_location() };
    // SAFETY: as above.
    #[cfg(not(target_os = "linux"))]
    return unsafe { libc::__error() };
}

/// Whether another process sent the `SIGABRT` of `cause`, instead of an abort in this one.
fn from_another_process(cause: &libc::siginfo_t) -> bool {
    // SAFETY: the system fills the field that `si_pid` reads for a signal that a program sent.
    let sender = unsafe { cause.si_pid() };
    // macOS keeps one sender for all of a process's signals and gives 0 when an earlier signal has used it up. Elsewhere
    // 0 is a sender that this process can't see, outside its container.
    // SAFETY: `getpid` has no preconditions and is signal-safe.
    sender != unsafe { libc::getpid() } && !(cfg!(target_os = "macos") && sender == 0)
}

/// The handler. The code that the signal interrupted, and an earlier handler, find `errno` as it was.
extern "C" fn on_signal(signal: c_int, info: *mut libc::siginfo_t, context: *mut c_void) {
    let errno = errno();
    // SAFETY: `errno` is this thread's own and stays valid while the thread runs.
    let before = unsafe { errno.read() };
    handle(signal, info, context);
    // SAFETY: as above.
    unsafe { errno.write(before) };
}

/// Writes the entry, puts back what the signal did before, and lets the signal happen again.
fn handle(signal: c_int, info: *mut libc::siginfo_t, context: *mut c_void) {
    // SAFETY: the system passes a valid `siginfo_t`, and `as_ref` answers `None` for null.
    let cause = unsafe { info.as_ref() };
    let fault = cause.filter(|cause| signal != libc::SIGABRT && faulted(cause, context));
    // After a panic the hook has written that panic. An abort from outside is another matter.
    let took_slot = (signal != libc::SIGABRT || cause.is_some_and(from_another_process) || !std::thread::panicking())
        && report(&Crash {
            signal,
            code: fault.map(|cause| cause.si_code),
            // SAFETY: the union field `si_addr` reads is the one that these signals fill.
            address: fault.filter(|_| matches!(signal, libc::SIGSEGV | libc::SIGBUS)).map(|cause| unsafe { cause.si_addr() }.addr() as u64),
            at: code_address(context),
        });
    if let Some(before) = SIGNALS.iter().position(|(caught, _)| *caught == signal).and_then(|index| BEFORE.get()?.get(index)) {
        // SAFETY: `before` is the action the system gave for this signal.
        unsafe { libc::sigaction(signal, before, null_mut()) };
    }
    // The instruction that faulted runs again when the handler returns and faults again, so that the earlier handler and
    // the system's crash report see the crash itself. On x86 a trap continues after its instruction. A signal that was
    // sent does not come again by itself.
    let again = fault.is_some() && !(signal == libc::SIGTRAP && cfg!(any(target_arch = "x86", target_arch = "x86_64")));
    if !again {
        if took_slot {
            // The earlier handler can let the process go on. A later crash can then get its own entry.
            WRITTEN.store(false, Ordering::Release);
            TAKEN.store(false, Ordering::Release);
        }
        // The system delivers the signal with the restored action after this handler returns.
        // SAFETY: `raise` is signal-safe, and this signal is blocked until the handler returns.
        unsafe { libc::raise(signal) };
    }
}

/// Writes the entry of the first crash. A thread that crashes meanwhile waits for it up to two seconds, because its own
/// crash ends the process. Returns whether this call took the slot.
fn report(crash: &Crash) -> bool {
    if TAKEN.swap(true, Ordering::AcqRel) {
        for _ in 0..WAITS {
            if WRITTEN.load(Ordering::Acquire) {
                return false;
            }
            let pause = libc::timespec { tv_sec: 0, tv_nsec: WAIT_NANOS };
            // SAFETY: `pause` is a valid time, and a null second argument asks for no remainder.
            unsafe { libc::nanosleep(&raw const pause, null_mut()) };
        }
        return false;
    }
    // SAFETY: the pointer is null or a leaked `Prepared`.
    if let Some(prepared) = unsafe { PREPARED.load(Ordering::Acquire).as_ref() } {
        write_entry(prepared, crash);
    }
    WRITTEN.store(true, Ordering::Release);
    true
}

fn write_entry(prepared: &Prepared, crash: &Crash) {
    // SAFETY: a null argument asks for the return value only.
    let now = u64::try_from(unsafe { libc::time(null_mut()) }).unwrap_or(0);
    let mut text = Text::new();
    text.file_name(now);
    text.push(0);
    // The mode `std::fs` creates files with.
    let mode: libc::c_uint = 0o666;
    // A pipe in place of the log must not hold up the crash.
    let flags = libc::O_WRONLY | libc::O_APPEND | libc::O_CREAT | libc::O_CLOEXEC | libc::O_NONBLOCK;
    // SAFETY: the name ends with a zero byte, and `openat` is signal-safe.
    let log = unsafe { libc::openat(prepared.dir, text.bytes().as_ptr().cast(), flags, mode) };
    if log < 0 {
        return;
    }
    text.clear();
    text.first_line(&prepared.head, now);
    text.text(b"native crash: ");
    text.text(SIGNALS.iter().find(|(caught, _)| *caught == crash.signal).map_or(b"signal", |(_, name)| name));
    if let Some(code) = crash.code {
        text.text(b", code ");
        text.decimal(u64::from(code.unsigned_abs()));
    } else if crash.signal != libc::SIGABRT {
        text.text(b", sent by a program");
    }
    if let Some(address) = crash.address {
        text.text(b", address ");
        text.hex(address);
    }
    // SAFETY: `pthread_self` has no preconditions, and `pthread_equal` compares two threads' ids.
    text.place(crash.at, unsafe { libc::pthread_equal(libc::pthread_self(), prepared.main) } != 0);
    // On its own, so that the search for the module can't lose it.
    write_all(log, text.bytes());
    text.clear();
    if let Some(at) = crash.at {
        module(at, &mut text);
    }
    text.push(b'\n');
    write_all(log, text.bytes());
    // SAFETY: `log` is the file opened above.
    unsafe { libc::close(log) };
}

fn write_all(file: c_int, mut bytes: &[u8]) {
    while !bytes.is_empty() {
        // SAFETY: the pointer and length are those of `bytes`.
        let written = unsafe { libc::write(file, bytes.as_ptr().cast(), bytes.len()) };
        match usize::try_from(written) {
            Ok(written) if written > 0 => bytes = bytes.get(written..).unwrap_or_default(),
            _ => return,
        }
    }
}

/// The address of the instruction that crashed.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn code_address(context: *mut c_void) -> Option<u64> {
    // SAFETY: the third argument of a `SA_SIGINFO` handler is a `ucontext_t`, and `as_ref` answers `None` for null.
    let context = unsafe { context.cast::<libc::ucontext_t>().as_ref() }?;
    context.uc_mcontext.gregs.get(usize::try_from(libc::REG_RIP).ok()?).map(|at| at.cast_unsigned())
}

/// The address of the instruction that crashed.
#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
fn code_address(context: *mut c_void) -> Option<u64> {
    // SAFETY: the third argument of a `SA_SIGINFO` handler is a `ucontext_t`, and `as_ref` answers `None` for null.
    let context = unsafe { context.cast::<libc::ucontext_t>().as_ref() }?;
    Some(context.uc_mcontext.pc)
}

/// The crashed thread's registers, for as long as the handler runs.
#[cfg(target_os = "macos")]
fn registers<'a>(context: *mut c_void) -> Option<&'a libc::__darwin_mcontext64> {
    // SAFETY: the third argument of a `SA_SIGINFO` handler is a `ucontext_t`, and `as_ref` answers `None` for null.
    let context = unsafe { context.cast::<libc::ucontext_t>().as_ref() }?;
    // SAFETY: the system points `uc_mcontext` at the thread's registers.
    unsafe { context.uc_mcontext.as_ref() }
}

/// The address of the instruction that crashed.
#[cfg(target_os = "macos")]
fn code_address(context: *mut c_void) -> Option<u64> {
    let registers = registers(context)?;
    #[cfg(target_arch = "aarch64")]
    return Some(registers.__ss.__pc);
    #[cfg(target_arch = "x86_64")]
    return Some(registers.__ss.__rip);
}

/// The address of the instruction that crashed: not read on this system.
#[cfg(not(any(target_os = "macos", all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64")))))]
fn code_address(_context: *mut c_void) -> Option<u64> {
    None
}

/// Adds the line that names the file the code at `at` is in.
#[cfg(target_os = "linux")]
fn module(at: u64, text: &mut Text) {
    // SAFETY: the path ends with a zero byte, and `open` is signal-safe.
    let maps = unsafe { libc::open(c"/proc/self/maps".as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC) };
    if maps < 0 {
        return;
    }
    let mut search = crate::maps::Search::new(at);
    let mut chunk = [0_u8; 512];
    loop {
        // SAFETY: the pointer and length are those of `chunk`.
        let read = unsafe { libc::read(maps, chunk.as_mut_ptr().cast(), chunk.len()) };
        let read = usize::try_from(read).unwrap_or(0);
        if read == 0 {
            break;
        }
        if chunk.iter().take(read).any(|byte| search.take(*byte)) {
            if !search.name().is_empty() {
                text.text(b"in ");
                text.name(crate::entry::characters(search.name()));
                text.push(b'+');
                text.hex(search.place());
                text.push(b'\n');
            }
            break;
        }
    }
    // SAFETY: `maps` is the file opened above.
    unsafe { libc::close(maps) };
}

/// Adds the line that names the file the code at `at` is in.
#[cfg(target_os = "macos")]
fn module(at: u64, text: &mut Text) {
    let mut path = [0_u8; 1024];
    // SAFETY: the pointer and length are those of `path`.
    let len = unsafe { libc::proc_regionfilename(libc::getpid(), at, path.as_mut_ptr().cast(), path.len() as u32) };
    let path = path.get(..usize::try_from(len).unwrap_or(0)).unwrap_or_default();
    let name = path.rsplit(|byte| *byte == b'/').next().unwrap_or_default();
    if !name.is_empty() {
        text.text(b"in ");
        text.name(crate::entry::characters(name));
        text.push(b'\n');
    }
}

/// The file the code at an address is in: not looked up on this system.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn module(_at: u64, _text: &mut Text) {}
