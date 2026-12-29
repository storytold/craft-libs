//! Each test here runs itself again in a process of its own, which crashes on purpose, and reads the log that it leaves.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Output};

use super::install;

/// The log folder of a process that a test started to crash.
const DIR: &str = "CRAFT_NATIVE_CRASH_DIR";

/// Runs `body` in a process that runs only `test`, and gives how that process ended and its crash log. `body` gets the
/// log folder, which does not exist yet, and must end the process.
fn crash(test: &str, body: fn(&Path)) -> (ExitStatus, String) {
    let (out, log) = crash_output(test, body);
    (out.status, log)
}

/// Also gives the child's output when a test needs to check how far it got.
fn crash_output(test: &str, body: fn(&Path)) -> (Output, String) {
    if let Some(dir) = std::env::var_os(DIR) {
        no_error_box();
        body(Path::new(&dir));
        println!("{test} did not crash");
        std::process::exit(0);
    }
    let folder = tempfile::tempdir().expect("a folder");
    let dir = folder.path().join("logs");
    let module = module_path!().split_once("::").map_or(module_path!(), |(_, path)| path);
    let out = Command::new(std::env::current_exe().expect("this test binary"))
        .args(["--exact", &format!("{module}::{test}"), "--test-threads=1", "--nocapture"])
        .env(DIR, &dir)
        .output()
        .expect("the process starts");
    let log = logs(&dir).iter().map(|path| std::fs::read_to_string(path).expect("a crash log")).collect::<String>();
    let output = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(!out.status.success(), "{test} did not crash:\n{output}\n{log}");
    (out, log)
}

/// The crash logs in `dir`: two when a day ends during a test.
fn logs(dir: &Path) -> Vec<PathBuf> {
    let mut logs: Vec<_> = std::fs::read_dir(dir).expect("the log folder").map(|entry| entry.expect("an entry").path()).collect();
    logs.sort();
    logs
}

/// Windows shows no box about the crash, which would wait for an answer.
fn no_error_box() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SetErrorMode};
        // SAFETY: the call has no preconditions.
        unsafe { SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX) };
    }
}

/// Writes to an address that no program has.
fn fault() {
    // In assembly, because a write that faults is undefined in Rust.
    let address = 0x10_usize;
    // SAFETY: the instruction only stops the program: nothing is at that address.
    #[cfg(target_arch = "aarch64")]
    unsafe {
        std::arch::asm!("strb wzr, [{}]", in(reg) address);
    }
    // SAFETY: as above.
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    unsafe {
        std::arch::asm!("mov byte ptr [{}], 0", in(reg) address);
    }
}

/// The number of entries in `log`.
fn entries(log: &str) -> usize {
    log.lines().filter(|line| line.starts_with("=== ")).count()
}

#[test]
fn a_memory_fault_is_written_and_ends_the_process_as_before() {
    let (status, log) = crash("a_memory_fault_is_written_and_ends_the_process_as_before", |dir| {
        install("CrashTest", "1.2.3", dir).expect("installed");
        fault();
    });
    let mut lines = log.lines();
    let first = lines.next().expect("a first line");
    let secs = first.strip_prefix("=== CrashTest 1.2.3 (unix ").and_then(|rest| rest.strip_suffix(')')).expect("the time");
    assert!(secs.parse::<u64>().expect("seconds") > 1_700_000_000, "{log}");
    let what = lines.next().expect("a second line");
    assert!(what.starts_with("native crash: ") && what.contains("address 0x10 (") && what.ends_with("main thread)"), "{log}");
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt as _;
        assert_eq!(status.signal(), Some(libc::SIGSEGV), "{status}");
        assert!(what.contains("SIGSEGV"), "{log}");
    }
    #[cfg(windows)]
    {
        assert_eq!(status.code().map(i32::cast_unsigned), Some(0xC000_0005), "{status}");
        assert!(what.contains("exception 0xc0000005 (invalid memory access), write to"), "{log}");
    }
    let module = lines.next().expect("a third line");
    // The handler does not read the address of the crashed code on these systems, so the entry names no module.
    if cfg!(any(target_os = "freebsd", all(target_os = "linux", target_arch = "x86"))) {
        assert_eq!(module, "", "{log}");
    } else {
        // The crashed code is in this test binary.
        let exe = std::env::current_exe().expect("this test binary");
        let name = exe.file_name().expect("a name").to_string_lossy();
        assert!(module.starts_with(&format!("in {name}")), "{log}");
    }
    assert!(log.ends_with("\n\n"), "an empty line ends the entry: {log:?}");
}

#[test]
fn a_crash_on_another_thread_says_so() {
    let (_, log) = crash("a_crash_on_another_thread_says_so", |dir| {
        install("CrashTest", "1", dir).expect("installed");
        let _ = std::thread::spawn(fault).join();
    });
    assert_eq!(entries(&log), 1, "{log}");
    assert!(log.contains("another thread)"), "{log}");
}

#[test]
fn threads_that_crash_together_leave_one_entry() {
    let (_, log) = crash("threads_that_crash_together_leave_one_entry", |dir| {
        install("CrashTest", "1", dir).expect("installed");
        let together = std::sync::Arc::new(std::sync::Barrier::new(4));
        let threads = std::array::from_fn::<_, 4, _>(|_| {
            let together = together.clone();
            std::thread::spawn(move || {
                together.wait();
                fault();
            })
        });
        for thread in threads {
            let _ = thread.join();
        }
    });
    assert_eq!(entries(&log), 1, "{log}");
    assert!(log.ends_with("\n\n"), "the entry is whole: {log:?}");
}

#[test]
fn a_second_install_changes_the_folder_and_the_names() {
    let (_, log) = crash("a_second_install_changes_the_folder_and_the_names", |dir| {
        install("First", "1", &dir.with_file_name("other")).expect("installed");
        install("Second", "2", dir).expect("installed again");
        fault();
    });
    assert_eq!(entries(&log), 1, "{log}");
    assert!(log.starts_with("=== Second 2 (unix "), "{log}");
}

/// Recursion that no compiler turns into a loop.
#[allow(unconditional_recursion, reason = "it fills the stack")]
fn deeper(depth: u64) -> u64 {
    let room = std::hint::black_box([depth; 64]);
    deeper(depth + 1) + room[0]
}

#[test]
fn a_full_stack_is_written_once() {
    let (_, log) = crash("a_full_stack_is_written_once", |dir| {
        install("CrashTest", "1", dir).expect("installed");
        std::hint::black_box(deeper(0));
    });
    assert_eq!(entries(&log), 1, "{log}");
    let names = if cfg!(windows) { ["exception 0xc00000fd (stack overflow)"; 2] } else { ["SIGSEGV", "SIGBUS"] };
    assert!(names.iter().any(|name| log.contains(name)), "{log}");
}

// The panic hook's entry and this crate's have the same first line and the same file, and an abort that a panic causes
// adds none.
#[cfg(unix)]
#[test]
fn an_abort_after_a_panic_leaves_the_panics_entry_alone() {
    let (status, log) = crash("an_abort_after_a_panic_leaves_the_panics_entry_alone", |dir| {
        craft_platform::logs::crash::install("CrashTest", "1", Some(dir.to_path_buf()));
        install("CrashTest", "1", dir).expect("installed");
        extern "C" fn no_unwinding() {
            panic!("a bug");
        }
        no_unwinding();
    });
    use std::os::unix::process::ExitStatusExt as _;
    assert_eq!(status.signal(), Some(libc::SIGABRT), "{status}");
    assert!(log.starts_with("=== CrashTest 1 (unix ") && log.contains("a bug"), "{log}");
    assert!(!log.contains("native crash"), "{log}");
}

#[cfg(unix)]
#[test]
fn an_abort_after_a_caught_panic_is_written_beside_it() {
    let (status, log) = crash("an_abort_after_a_caught_panic_is_written_beside_it", |dir| {
        craft_platform::logs::crash::install("CrashTest", "1", Some(dir.to_path_buf()));
        install("CrashTest", "1", dir).expect("installed");
        let _ = craft_platform::logs::crash::catch(|| panic!("a bug"));
        std::process::abort();
    });
    use std::os::unix::process::ExitStatusExt as _;
    assert_eq!(status.signal(), Some(libc::SIGABRT), "{status}");
    let heads: Vec<_> = log.lines().filter(|line| line.starts_with("=== CrashTest 1 (unix ")).collect();
    assert_eq!(heads.len(), 2, "{log}");
    assert!(log.contains("a bug") && log.contains("native crash: SIGABRT (abort)"), "{log}");
}

// Another process ends this one while a panic unwinds. The panic is not the cause. Only Linux has a call that sends a
// signal to one thread of another process, here the one that unwinds.
#[cfg(target_os = "linux")]
#[test]
fn an_abort_from_another_process_during_a_panic_is_written() {
    /// Has another process send `SIGABRT` when it is dropped.
    struct AbortFromOutside;
    impl Drop for AbortFromOutside {
        fn drop(&mut self) {
            assert!(std::thread::panicking(), "dropped by the panic");
            println!("the panic unwinds");
            // SAFETY: the calls have no preconditions.
            let (process, thread) = unsafe { (libc::getpid(), libc::gettid()) };
            // SAFETY: the new process makes only signal-safe calls.
            let sender = unsafe { libc::fork() };
            if sender == 0 {
                // SAFETY: the call takes these three numbers.
                let sent = unsafe { libc::syscall(libc::SYS_tgkill, process, thread, libc::SIGABRT) };
                // SAFETY: `_exit` has no preconditions.
                unsafe { libc::_exit(i32::from(sent != 0)) };
            }
            // The signal is there before the sender ends, so this call does not return.
            // SAFETY: a null second argument asks for no status.
            let ended = unsafe { libc::waitpid(sender, std::ptr::null_mut(), 0) };
            println!("the process went on: {sender} {ended}");
        }
    }
    let (out, log) = crash_output("an_abort_from_another_process_during_a_panic_is_written", |dir| {
        install("CrashTest", "1", dir).expect("installed");
        let _sender = AbortFromOutside;
        panic!("a bug");
    });
    use std::os::unix::process::ExitStatusExt as _;
    assert_eq!(out.status.signal(), Some(libc::SIGABRT), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stdout).contains("the panic unwinds"), "{out:?}");
    assert_eq!(entries(&log), 1, "{log}");
    assert!(log.contains("native crash: SIGABRT (abort)"), "{log}");
}

#[cfg(unix)]
#[test]
fn an_interrupted_system_call_goes_on_only_when_it_did_before() {
    let (status, log) = crash("an_interrupted_system_call_goes_on_only_when_it_did_before", |dir| {
        extern "C" fn earlier(_: libc::c_int) {}
        let earlier: extern "C" fn(libc::c_int) = earlier;
        let act = |signal: libc::c_int, handler: usize, flags: libc::c_int| {
            // SAFETY: zeroed bytes are a valid `sigaction` with an empty mask.
            let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
            action.sa_sigaction = handler;
            action.sa_flags = flags;
            // SAFETY: the handler does nothing, and the last argument asks for no old action.
            assert_eq!(unsafe { libc::sigaction(signal, &raw const action, std::ptr::null_mut()) }, 0);
        };
        act(libc::SIGTRAP, earlier as usize, 0);
        act(libc::SIGFPE, earlier as usize, libc::SA_RESTART);
        act(libc::SIGILL, libc::SIG_IGN, 0);
        install("CrashTest", "1", dir).expect("installed");
        let goes_on = [libc::SIGTRAP, libc::SIGFPE, libc::SIGILL].map(|signal| {
            // SAFETY: zeroed bytes are a valid `sigaction`.
            let mut now: libc::sigaction = unsafe { std::mem::zeroed() };
            // SAFETY: a null second argument only reads the current action into `now`.
            assert_eq!(unsafe { libc::sigaction(signal, std::ptr::null(), &raw mut now) }, 0);
            assert_ne!(now.sa_sigaction, earlier as usize, "this crate's handler is in place");
            now.sa_flags & libc::SA_RESTART != 0
        });
        assert_eq!(goes_on, [false, true, true], "no restart, a restart, ignored");
        fault();
    });
    use std::os::unix::process::ExitStatusExt as _;
    assert_eq!(status.signal(), Some(libc::SIGSEGV), "{status}");
    assert_eq!(entries(&log), 1, "{log}");
}

#[cfg(unix)]
#[test]
fn a_signal_leaves_errno_as_it_was() {
    let (status, log) = crash("a_signal_leaves_errno_as_it_was", |dir| {
        extern "C" fn earlier(_: libc::c_int) {}
        let earlier: extern "C" fn(libc::c_int) = earlier;
        // SAFETY: the handler does nothing.
        unsafe { libc::signal(libc::SIGTRAP, earlier as usize) };
        install("CrashTest", "1", dir).expect("installed");
        // The log can't be opened in a folder that is gone.
        std::fs::remove_dir(dir).expect("the empty folder");
        // SAFETY: the address is that of this thread's `errno`.
        unsafe { super::unix::errno().write(libc::EDOM) };
        // SAFETY: the call has no preconditions.
        unsafe { libc::raise(libc::SIGTRAP) };
        let after = std::io::Error::last_os_error().raw_os_error();
        install("CrashTest", "1", dir).expect("installed again");
        assert_eq!(after, Some(libc::EDOM));
        fault();
    });
    use std::os::unix::process::ExitStatusExt as _;
    assert_eq!(status.signal(), Some(libc::SIGSEGV), "{status}");
    assert_eq!(entries(&log), 1, "{log}");
}

#[cfg(unix)]
#[test]
fn an_abort_is_written_when_sigabrt_was_ignored() {
    let (status, log) = crash("an_abort_is_written_when_sigabrt_was_ignored", |dir| {
        // SAFETY: SIG_IGN is a valid action for SIGABRT.
        assert_ne!(unsafe { libc::signal(libc::SIGABRT, libc::SIG_IGN) }, libc::SIG_ERR);
        install("CrashTest", "1", dir).expect("installed");
        std::process::abort();
    });
    use std::os::unix::process::ExitStatusExt as _;
    assert_eq!(status.signal(), Some(libc::SIGABRT), "{status}");
    assert_eq!(entries(&log), 1, "{log}");
    assert!(log.contains("native crash: SIGABRT (abort)"), "{log}");
}

#[cfg(unix)]
#[test]
fn a_sent_signal_still_ends_the_process() {
    let (status, log) = crash("a_sent_signal_still_ends_the_process", |dir| {
        install("CrashTest", "1", dir).expect("installed");
        // To this thread, so that it arrives before the call returns.
        // SAFETY: the call has no preconditions.
        unsafe { libc::raise(libc::SIGTRAP) };
    });
    use std::os::unix::process::ExitStatusExt as _;
    assert_eq!(status.signal(), Some(libc::SIGTRAP), "{status}");
    assert_eq!(entries(&log), 1, "{log}");
    assert!(log.contains("native crash: SIGTRAP (trap), sent by a program ("), "{log}");
}

// The process stops at the trap: it does not go on after the instruction.
#[cfg(all(unix, any(target_arch = "x86_64", target_arch = "aarch64")))]
#[test]
fn a_trap_instruction_ends_the_process() {
    let (status, log) = crash("a_trap_instruction_ends_the_process", |dir| {
        install("CrashTest", "1", dir).expect("installed");
        // SAFETY: the instruction only stops the program.
        #[cfg(target_arch = "aarch64")]
        unsafe {
            std::arch::asm!("brk #1");
        }
        // SAFETY: as above.
        #[cfg(target_arch = "x86_64")]
        unsafe {
            std::arch::asm!("int3");
        }
    });
    use std::os::unix::process::ExitStatusExt as _;
    assert_eq!(status.signal(), Some(libc::SIGTRAP), "{status}");
    assert_eq!(entries(&log), 1, "{log}");
    assert!(log.contains("native crash: SIGTRAP (trap)"), "{log}");
}

#[cfg(unix)]
#[test]
fn a_process_goes_on_when_the_handler_from_before_deals_with_the_signal() {
    let (status, log) = crash("a_process_goes_on_when_the_handler_from_before_deals_with_the_signal", |dir| {
        extern "C" fn earlier(_: libc::c_int) {}
        let earlier: extern "C" fn(libc::c_int) = earlier;
        // SAFETY: the handler does nothing.
        unsafe { libc::signal(libc::SIGTRAP, earlier as usize) };
        // SAFETY: the handler does nothing.
        unsafe { libc::signal(libc::SIGABRT, earlier as usize) };
        install("CrashTest", "1", dir).expect("installed");
        // SAFETY: the call has no preconditions.
        unsafe { libc::raise(libc::SIGTRAP) };
        // SAFETY: the call has no preconditions.
        unsafe { libc::raise(libc::SIGABRT) };
        fault();
    });
    use std::os::unix::process::ExitStatusExt as _;
    assert_eq!(status.signal(), Some(libc::SIGSEGV), "{status}");
    assert_eq!(entries(&log), 3, "{log}");
    assert!(log.contains("SIGTRAP (trap), sent by a program") && log.contains("SIGABRT (abort)") && log.contains("SIGSEGV"), "{log}");
}

#[cfg(unix)]
#[test]
fn a_handler_from_before_with_resethand_gets_only_one_sent_signal() {
    use std::os::unix::process::ExitStatusExt as _;
    use std::sync::atomic::{AtomicBool, Ordering};

    let (out, log) = crash_output("a_handler_from_before_with_resethand_gets_only_one_sent_signal", |dir| {
        static UNBLOCKED: AtomicBool = AtomicBool::new(false);
        extern "C" fn earlier(signal: libc::c_int) {
            // SAFETY: zeroed bytes are a valid empty signal set.
            let mut mask: libc::sigset_t = unsafe { std::mem::zeroed() };
            // SAFETY: a null set asks only for the current mask, and `mask` is valid.
            if unsafe { libc::pthread_sigmask(libc::SIG_SETMASK, std::ptr::null(), &raw mut mask) } == 0 {
                // SAFETY: `mask` is initialized and the system passed a valid signal.
                UNBLOCKED.store(unsafe { libc::sigismember(&raw const mask, signal) } == 0, Ordering::Relaxed);
            }
        }
        let earlier: extern "C" fn(libc::c_int) = earlier;
        // SAFETY: zeroed bytes are a valid `sigaction` with an empty mask.
        let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
        action.sa_sigaction = earlier as usize;
        action.sa_flags = libc::SA_RESETHAND | libc::SA_NODEFER;
        // SAFETY: the handler makes only signal-safe calls, and the last argument asks for no old action.
        assert_eq!(unsafe { libc::sigaction(libc::SIGTRAP, &raw const action, std::ptr::null_mut()) }, 0);
        install("CrashTest", "1", dir).expect("installed");
        // SAFETY: the call has no preconditions.
        unsafe { libc::raise(libc::SIGTRAP) };
        assert!(UNBLOCKED.load(Ordering::Relaxed), "the earlier handler ran with SIGTRAP unblocked");
        println!("the earlier handler returned");
        // macOS ignores SA_RESETHAND for SIGTRAP.
        #[cfg(target_os = "macos")]
        {
            // SAFETY: SIG_DFL restores the default action.
            unsafe { libc::signal(libc::SIGTRAP, libc::SIG_DFL) };
        }
        // SAFETY: the call has no preconditions.
        unsafe { libc::raise(libc::SIGTRAP) };
    });
    assert!(String::from_utf8_lossy(&out.stdout).contains("the earlier handler returned"), "{out:?}");
    let status = out.status;
    assert_eq!(status.signal(), Some(libc::SIGTRAP), "{status}");
    assert_eq!(entries(&log), 1, "{log}");
    assert!(log.contains("sent by a program ("), "{log}");
}

#[cfg(unix)]
#[test]
fn a_handler_from_before_gets_the_crash_after_the_entry() {
    let (status, log) = crash("a_handler_from_before_gets_the_crash_after_the_entry", |dir| {
        extern "C" fn earlier(_: libc::c_int) {
            // SAFETY: `_exit` is signal-safe.
            unsafe { libc::_exit(47) };
        }
        let earlier: extern "C" fn(libc::c_int) = earlier;
        // SAFETY: the handler makes one signal-safe call.
        unsafe { libc::signal(libc::SIGSEGV, earlier as usize) };
        install("CrashTest", "1", dir).expect("installed");
        fault();
    });
    assert_eq!(status.code(), Some(47), "{status}");
    assert_eq!(entries(&log), 1, "{log}");
}

#[cfg(windows)]
#[test]
fn a_filter_from_before_gets_the_crash_after_the_entry() {
    use windows_sys::Win32::System::Diagnostics::Debug::{EXCEPTION_POINTERS, SetUnhandledExceptionFilter};
    let (status, log) = crash("a_filter_from_before_gets_the_crash_after_the_entry", |dir| {
        unsafe extern "system" fn earlier(_: *const EXCEPTION_POINTERS) -> i32 {
            std::process::exit(47);
        }
        // SAFETY: the filter ends the process.
        unsafe { SetUnhandledExceptionFilter(Some(earlier)) };
        install("CrashTest", "1", dir).expect("installed");
        fault();
    });
    assert_eq!(status.code(), Some(47), "{status}");
    assert_eq!(entries(&log), 1, "{log}");
}

#[cfg(windows)]
#[test]
fn a_crash_after_one_that_a_filter_from_before_repaired_is_written_too() {
    use windows_sys::Win32::System::Diagnostics::Debug::{
        EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS, RaiseException, SetUnhandledExceptionFilter,
    };
    const REPAIRED: u32 = 0xE000_0001;
    let (status, log) = crash("a_crash_after_one_that_a_filter_from_before_repaired_is_written_too", |dir| {
        unsafe extern "system" fn earlier(info: *const EXCEPTION_POINTERS) -> i32 {
            // SAFETY: the system passes valid pointers.
            let code = unsafe { (*(*info).ExceptionRecord).ExceptionCode };
            if code.cast_unsigned() == REPAIRED { EXCEPTION_CONTINUE_EXECUTION } else { EXCEPTION_CONTINUE_SEARCH }
        }
        // SAFETY: the filter only reads what the system passes.
        unsafe { SetUnhandledExceptionFilter(Some(earlier)) };
        install("CrashTest", "1", dir).expect("installed");
        // SAFETY: the exception has no arguments.
        unsafe { RaiseException(REPAIRED, 0, 0, std::ptr::null()) };
        fault();
    });
    assert_eq!(status.code().map(i32::cast_unsigned), Some(0xC000_0005), "{status}");
    assert_eq!(entries(&log), 2, "{log}");
    assert!(log.contains("exception 0xe0000001 (at ") && log.contains("exception 0xc0000005"), "{log}");
}

// In a process of its own, where no other test can get a closed event's handle again.
#[cfg(windows)]
#[test]
fn events_are_closed_when_the_writing_thread_does_not_start() {
    use std::os::windows::io::{AsRawHandle as _, RawHandle};

    use windows_sys::Win32::Foundation::GetHandleInformation;
    /// Which of `events` are open handles.
    fn open(events: [RawHandle; 3]) -> [bool; 3] {
        let mut flags = 0;
        // SAFETY: the call takes any value for a handle, and `flags` is a valid place to write to.
        events.map(|event| unsafe { GetHandleInformation(event, &raw mut flags) } != 0)
    }
    let (out, log) = crash_output("events_are_closed_when_the_writing_thread_does_not_start", |dir| {
        let mut events = [std::ptr::null_mut(); 3];
        let failed = super::windows::start_writer(|made| {
            events = made.each_ref().map(|event| event.as_raw_handle());
            assert_eq!(open(events), [true; 3], "open while the thread starts");
            Err(std::io::ErrorKind::OutOfMemory.into())
        });
        assert_eq!(failed.expect_err("no thread").kind(), std::io::ErrorKind::OutOfMemory);
        assert_eq!(open(events), [false; 3], "closed after the failure");
        println!("the events are closed");
        install("CrashTest", "1", dir).expect("installed after a failure");
        fault();
    });
    assert!(String::from_utf8_lossy(&out.stdout).contains("the events are closed"), "{out:?}");
    assert_eq!(entries(&log), 1, "{log}");
}

#[cfg(windows)]
#[test]
fn a_module_that_another_thread_unloads_stays_until_its_line_is_written() {
    use windows_sys::Win32::Foundation::FreeLibrary;
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, LoadLibraryW};
    // A small library of the system that nothing else here loads.
    let library = "lz32.dll";
    let wide: Vec<u16> = library.encode_utf16().chain([0]).collect();
    // SAFETY: the name ends with a zero.
    let loaded = || !unsafe { GetModuleHandleW(wide.as_ptr()) }.is_null();
    assert!(!loaded(), "nothing else has loaded it");
    // SAFETY: the name ends with a zero, and the library's start needs nothing.
    let handle = unsafe { LoadLibraryW(wide.as_ptr()) };
    assert!(!handle.is_null(), "{}", std::io::Error::last_os_error());
    let mut text = super::entry::Text::new();
    let module = super::windows::module(handle.addr() as u64, &mut [0; 1024], &mut text).expect("the library");
    // SAFETY: the handle is the one that the call above gave.
    assert_ne!(unsafe { FreeLibrary(handle) }, 0);
    assert!(loaded(), "the lookup keeps it");
    super::slot::drop_when_run(module)();
    assert!(!loaded(), "nothing keeps it after the entry");
    assert_eq!(String::from_utf8_lossy(text.bytes()).to_lowercase(), format!("in {library}+0x0\n"));

    // SAFETY: as for the call above.
    let handle = unsafe { LoadLibraryW(wide.as_ptr()) };
    assert!(!handle.is_null(), "{}", std::io::Error::last_os_error());
    let module = super::windows::module(handle.addr() as u64, &mut [0; 1024], &mut text).expect("the library");
    drop(super::slot::drop_when_run(module));
    // SAFETY: the handle is the one that the call above gave.
    assert_ne!(unsafe { FreeLibrary(handle) }, 0);
    assert!(loaded(), "it is not unloaded on a thread that could start no other one");
}

#[test]
fn invalid_names_and_a_file_as_the_folder_are_errors() {
    let folder = tempfile::tempdir().expect("a folder");
    let long = install("CrashTest", &"1".repeat(300), folder.path()).expect_err("the version is too long");
    assert_eq!(long.kind(), std::io::ErrorKind::InvalidInput);
    let app = install("Crash\nTest", "1", folder.path()).expect_err("the app name contains a line break");
    assert_eq!(app.kind(), std::io::ErrorKind::InvalidInput);
    let version = install("CrashTest", "1\n2", folder.path()).expect_err("the version contains a line break");
    assert_eq!(version.kind(), std::io::ErrorKind::InvalidInput);
    let file = folder.path().join("file");
    std::fs::write(&file, "").expect("a file");
    install("CrashTest", "1", &file).expect_err("a file is no folder");
    assert_eq!(std::fs::read_dir(folder.path()).expect("the folder").count(), 1, "no log is made before a crash");
}
