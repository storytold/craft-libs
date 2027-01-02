//! `craft_platform::open`.

// A launcher started without waiting (`xdg-open`, `open`, an editor) is waited for on its own thread, so once it
// ends it is reaped and leaves no zombie process behind.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_launched_process_is_reaped_once_it_ends() {
    use crate::open::{spawn_reaped, start};
    use std::process::Command;
    let command = || {
        if cfg!(windows) {
            let mut c = Command::new("cmd");
            c.args(["/C", "exit 0"]);
            c
        } else {
            Command::new("true")
        }
    };
    let status = spawn_reaped(command()).unwrap().join().unwrap();
    assert!(status.is_some_and(|s| s.success()), "the launcher was not waited for: {status:?}");
    // The path `open_external` and `open_with` take reaps outside Windows; on Windows the handle is just closed.
    let reaper = start(command()).unwrap();
    if cfg!(windows) {
        assert!(reaper.is_none());
    } else {
        let status = reaper.expect("a reaper outside Windows").join().unwrap();
        assert!(status.is_some_and(|s| s.success()), "open_external's launcher was not waited for: {status:?}");
    }
}

// Requests heard on another thread (a second launch, an Apple Event) reach the UI once each, in
// the order they arrived, an open for an action never merged with a plain open, and each wakes
// the UI: a lost wake leaves a file unopened until the user moves the mouse.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_intake_delivers_each_batch_once_in_order_and_wakes() {
    use crate::open::{FileIntake, Intake};
    use craft_host::Wake;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let wakes = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&wakes);
    let (intake, sender) = FileIntake::new(Wake::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
    }));
    let root = std::env::temp_dir();
    let (b, a10, a2, c, d) = (root.join("b.pdf"), root.join("a10.pdf"), root.join("a2.pdf"), root.join("c.pdf"), root.join("d.pdf"));
    let bytes: Arc<[u8]> = Arc::from(&b"%PDF-1.7"[..]);
    let sent = bytes.clone();
    let (open, open_for) = ((b.clone(), a10.clone(), a2.clone()), (c.clone(), d.clone()));
    std::thread::spawn(move || {
        sender.open(vec![open.0, open.1, open.2]);
        sender.open_for(vec![open_for.0], "combine");
        sender.open_for(vec![open_for.1], "combine");
        sender.open_bytes("scan.pdf".into(), sent);
        // Empty requests queue nothing and wake nobody.
        sender.open(Vec::new());
        sender.open_for(Vec::new(), "combine");
        sender.open_bytes(String::new(), Arc::from(Vec::<u8>::new()));
    })
    .join()
    .unwrap();
    assert_eq!(
        intake.take(),
        vec![
            Intake::Open(vec![a2, a10, b]),
            Intake::OpenFor { paths: vec![c], action: "combine".into() },
            Intake::OpenFor { paths: vec![d], action: "combine".into() },
            Intake::Bytes { name: "scan.pdf".into(), bytes },
        ]
    );
    assert_eq!(wakes.load(Ordering::SeqCst), 4, "one wake per queued batch");
    assert!(intake.take().is_empty(), "each batch is delivered once");
    // A relative path is made absolute against the working directory, as for a plain open.
    intake.sender().open_for(vec![PathBuf::from("rel.pdf")], "print");
    assert!(matches!(intake.take().as_slice(), [Intake::OpenFor { paths, .. }] if paths.len() == 1 && paths[0].is_absolute()));
}

// A source whose push calls the wake while holding its own borrow (the Apple-event inbox does)
// must not be drained from the wake: the wake only repaints, and the next `take` collects it.
#[test]
fn a_request_pushed_while_its_source_is_borrowed_is_taken_on_the_next_take() {
    use crate::open::{FileIntake, Intake};
    use craft_host::Wake;
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let woken = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&woken);
    let (intake, sender) = FileIntake::new(Wake::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
    }));
    let source: Rc<RefCell<Vec<PathBuf>>> = Rc::default();
    let drained = Rc::clone(&source);
    let _registration = sender.register_drain(move |sender| {
        let paths = std::mem::take(&mut *drained.borrow_mut());
        sender.open(paths);
    });

    {
        let mut held = source.borrow_mut();
        held.push(PathBuf::from("/tmp/a.docx"));
        sender.wake_ui();
    }
    assert_eq!(woken.load(Ordering::SeqCst), 1, "the wake ran once, under the source's borrow, and drained nothing");
    let taken = intake.take();
    assert!(matches!(taken.as_slice(), [Intake::Open(paths)] if paths.len() == 1), "{taken:?}");
    assert!(intake.take().is_empty(), "the source was emptied");
}

// The target is one argument, so no shell reads a `&`. `open` takes it after `--`; `xdg-open`
// rejects `--`, so there the target goes alone and one starting with `-` is refused.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn open_command_keeps_the_target_one_inert_argument() {
    use crate::open::open_command;
    let target = "https://x.test/?a=1&calc";
    let args = |platform: &str, target: &str| -> Vec<String> {
        let command = open_command(platform, target).unwrap_or_else(|e| panic!("{platform}: {e}"));
        assert_ne!(command.get_program(), "cmd", "{platform}");
        command.get_args().map(|a| a.to_string_lossy().into_owned()).collect()
    };
    assert_eq!(args("macos", target), ["--", target]);
    assert_eq!(args("windows", target).last().map(String::as_str), Some(target));
    assert_eq!(args("linux", target), [target]);
    assert_eq!(args("freebsd", target), [target]);

    assert_eq!(args("macos", "-x"), ["--", "-x"]);
    for platform in ["linux", "freebsd"] {
        let refused = open_command(platform, "--version").err();
        assert!(refused.is_some_and(|e| e.contains("--version")), "{platform} must refuse a target xdg-open reads as an option");
    }
}
/// Only an application counts, never a document, a folder or a missing path.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_application_is_what_the_platform_launches() {
    use crate::open::is_application;
    let temp = crate::temp::TempDir::new("craft-open-app-").unwrap();
    let dir = temp.path();
    let doc = dir.join("notes.txt");
    std::fs::write(&doc, "hi").unwrap();
    assert!(!is_application(&doc), "a document");
    assert!(!is_application(dir), "a folder");
    assert!(!is_application(&dir.join("Missing.app")), "a missing path");
    if cfg!(target_os = "macos") {
        let app = dir.join("Editor.app");
        std::fs::create_dir_all(&app).unwrap();
        assert!(is_application(&app), "an .app folder");
    }
    if cfg!(windows) {
        let exe = dir.join("editor.exe");
        std::fs::write(&exe, "").unwrap();
        assert!(is_application(&exe), "an .exe file");
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let tool = dir.join("editor");
        std::fs::write(&tool, "#!/bin/sh\n").unwrap();
        assert!(!is_application(&tool), "not executable yet");
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(is_application(&tool), "an executable file");
    }
}

/// A missing application is `NotFound` (the caller falls back to its default editor); anything else that is not an
/// application is refused as `InvalidInput` before anything is started.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn open_with_reports_a_missing_application_and_refuses_what_is_not_one() {
    use crate::open::open_with;
    use std::io::ErrorKind;
    let temp = crate::temp::TempDir::new("craft-open-with-").unwrap();
    let dir = temp.path();
    let doc = dir.join("notes.txt");
    std::fs::write(&doc, "not an application").unwrap();
    let kind = |app: &std::path::Path| open_with(app, std::path::Path::new("image with spaces.png")).unwrap_err().kind();
    assert_eq!(kind(&dir.join("Missing.exe")), ErrorKind::NotFound);
    assert_eq!(kind(&doc), ErrorKind::InvalidInput);
    assert_eq!(kind(dir), ErrorKind::InvalidInput);
}

/// The sandbox command changes to the browser's folder on the host, so a sandbox-only folder never becomes the host's
/// working directory. This drives `host_command` directly because `open_url_with` would spawn the real
/// `flatpak-spawn`.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_sandbox_command_changes_to_the_browser_folder_on_the_host() {
    use std::path::Path;
    let browser = Path::new("/usr/bin/browser");
    let url = "https://x.test/?a=1&b=2";
    let command = crate::open::host_command(browser, url);
    let args: Vec<_> = command.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
    let browser_at = args.iter().position(|a| Path::new(a) == browser).expect("the browser is an argument");
    let folder_at = args
        .iter()
        .position(|a| a.strip_prefix("--directory=").is_some_and(|dir| Some(Path::new(dir)) == browser.parent()))
        .expect("an option names the browser's folder");
    // Arguments before the browser are flatpak-spawn's own; the ones after it go to the browser.
    assert!(folder_at < browser_at, "flatpak-spawn reads the folder, not the browser: {args:?}");
    assert_eq!(args[browser_at + 1..], [url], "the URL is the browser's one argument");
}

/// A launcher that exits in error is reported with what it said, so a `flatpak-spawn` that can't reach the host
/// must not pass for a success.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_launcher_that_refuses_is_reported_with_its_message() {
    use crate::open::run_launcher;
    use craft_testkit::deadline::with_deadline;
    use std::process::Command;
    use std::time::Duration;

    // The launcher exits at once, and the wait is far longer than the deadline: only the launcher's
    // exit decides the result, and the deadline is a hang guard, not an assertion about it.
    with_deadline(Duration::from_secs(10), "a refusing launcher", || {
        #[cfg(windows)]
        let refuses = {
            let mut command = Command::new("cmd");
            command.args(["/C", "echo nope 1>&2 & exit 3"]);
            command
        };
        #[cfg(not(windows))]
        let refuses = {
            let mut command = Command::new("sh");
            command.args(["-c", "echo nope >&2; exit 3"]);
            command
        };
        let error = run_launcher(refuses, Duration::from_secs(60)).unwrap_err();
        assert!(error.to_string().contains("nope"), "{error}");
    });
}

/// When the system has no thread to give, the launch is an error and the launcher is not started, whichever of the two
/// threads is the one that can't start. The one already started ends.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_launch_without_its_threads_is_an_error_and_starts_nothing() {
    use crate::open::run_launcher_on;
    use std::cell::Cell;
    use std::process::Command;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    let temp = crate::temp::TempDir::new("craft-launch-threads-").unwrap();
    for can_start in [0, 1] {
        let (ended_tx, ended) = channel::<()>();
        let left = Cell::new(can_start);
        let start = |work: Box<dyn FnOnce() + Send>| {
            if left.get() == 0 {
                return Err(std::io::Error::other("no thread left"));
            }
            left.set(left.get() - 1);
            let ended = ended_tx.clone();
            std::thread::Builder::new()
                .spawn(move || {
                    work();
                    let _ = ended.send(());
                })
                .map(drop)
        };
        // The launcher doesn't exist, so an attempt to start it would be reported as that instead.
        let error = run_launcher_on(Command::new(temp.path().join("no-such-launcher")), Duration::from_secs(60), start).unwrap_err();
        assert!(error.to_string().contains("no thread left"), "{can_start} started: {error}");
        for _ in 0..can_start {
            ended.recv_timeout(Duration::from_secs(20)).expect("the started thread ends");
        }
    }
}

/// A launcher still running after the wait counts as started: the call returns while it runs, and it is reaped once it
/// ends. `kill -0` finds a process that runs, or that has ended and was not waited for, and doesn't find one that was.
#[cfg(unix)]
#[test]
fn a_launcher_that_outlasts_the_wait_is_a_success_and_is_reaped() {
    use crate::open::run_launcher_on;
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};
    use std::sync::mpsc::channel;
    use std::sync::{Arc, Barrier};
    use std::time::Duration;

    let (reader, writer) = std::io::pipe().unwrap();
    let mut reader = BufReader::new(reader);
    let found = |pid: &str| Command::new("kill").args(["-0", pid]).stderr(Stdio::null()).status().unwrap().success();
    // The threads wait until the test sees the launcher running.
    let release = Arc::new(Barrier::new(3));
    let mut launcher = Command::new("sh");
    launcher.args(["-c", "echo $$; exec cat"]).stdin(Stdio::piped()).stdout(writer);
    let (ended_tx, ended) = channel::<()>();
    let start = |work: Box<dyn FnOnce() + Send>| {
        let (ended, release) = (ended_tx.clone(), Arc::clone(&release));
        std::thread::Builder::new()
            .spawn(move || {
                release.wait();
                work();
                let _ = ended.send(());
            })
            .map(drop)
    };
    run_launcher_on(launcher, Duration::ZERO, start).unwrap();
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let pid = line.trim();
    assert!(!pid.is_empty(), "the launcher never ran");
    assert!(found(pid), "the call returned only once the launcher had ended");
    release.wait();
    for _ in 0..2 {
        ended.recv_timeout(Duration::from_secs(20)).expect("both threads end with the launcher");
    }
    assert!(!found(pid), "the launcher was left as a zombie process");
}

/// A launcher's standard error is read to its end but kept only from its start: a short refusal comes through whole,
/// and a log far longer than the kept part is cut down.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_launchers_standard_error_keeps_its_refusal_and_not_its_log() {
    use crate::open::read_diagnostic;
    use std::sync::Mutex;
    let kept_of = |log: &[u8]| {
        let kept = Mutex::new(Vec::new());
        read_diagnostic(log, &kept);
        kept.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner)
    };
    assert_eq!(kept_of(&b"nope"[..]), b"nope".to_vec());
    let log = vec![b'x'; 1 << 20];
    let kept = kept_of(&log[..]);
    assert!(!kept.is_empty() && kept.len() < log.len(), "kept {} of {}", kept.len(), log.len());
}

/// A launcher that exits in error while a process it started still holds its standard error open is reported with what
/// it wrote, and it is reported while that process is still running: the process only lets go of the pipe once the
/// test releases it, after the launcher has answered.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_refusing_launcher_is_reported_while_a_child_still_holds_its_pipe() {
    use crate::open::run_launcher;
    use craft_testkit::deadline::with_deadline;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    /// How long the child may take to start, and to answer the release, before the fixture stops it.
    const CHILD_WAIT: Duration = Duration::from_secs(10);
    /// How often the fixture looks for the child's files.
    const POLL: Duration = Duration::from_millis(10);

    /// Waits up to `limit` for `path` to appear.
    fn appears(path: &Path, limit: Duration) -> bool {
        let started = Instant::now();
        while !path.exists() {
            if started.elapsed() >= limit {
                return false;
            }
            std::thread::sleep(POLL);
        }
        true
    }

    /// The child that holds the launcher's pipe open: it records its process id, waits for `release`, then creates
    /// `gone` and exits.
    ///
    /// [`stop`](Self::stop) writes the release and waits for `gone`, so the folder holding the signal is not removed
    /// under a child that has not seen it yet; a child that does not answer within `CHILD_WAIT` is stopped by the id
    /// it recorded. The guard runs on every exit from the test, a panic and the deadline included.
    #[derive(Clone)]
    struct Release {
        release: PathBuf,
        gone: PathBuf,
        pid: PathBuf,
        /// Set once the child has been stopped, so a clone dropped later does not wait for it again.
        stopped: Arc<AtomicBool>,
    }

    impl Release {
        fn new(dir: &Path) -> Release {
            Release { release: dir.join("release"), gone: dir.join("gone"), pid: dir.join("pid"), stopped: Arc::default() }
        }

        /// Whether the child has recorded its process id, so it has started and holds the pipe.
        fn started(&self) -> bool {
            appears(&self.pid, CHILD_WAIT)
        }

        /// Releases the child and waits for its acknowledgement; a child that does not answer is stopped by the id it
        /// recorded.
        fn stop(&self) {
            if self.stopped.load(Ordering::SeqCst) {
                return;
            }
            let _ = std::fs::write(&self.release, b"");
            if !appears(&self.gone, CHILD_WAIT) {
                self.kill();
            }
            self.stopped.store(true, Ordering::SeqCst);
        }

        /// Stops the child by the process id it recorded: `taskkill` with its process tree on Windows, `kill -KILL`
        /// elsewhere.
        fn kill(&self) {
            let Ok(text) = std::fs::read_to_string(&self.pid) else { return };
            let Ok(pid) = text.trim().parse::<u32>() else { return };
            let pid = pid.to_string();
            let mut stop;
            #[cfg(windows)]
            {
                stop = Command::new("taskkill");
                stop.args(["/PID", &pid, "/T", "/F"]);
            }
            #[cfg(not(windows))]
            {
                stop = Command::new("kill");
                stop.args(["-KILL", &pid]);
            }
            // Its report on a child that has ended already is not the test's business.
            let _ = stop.stdout(Stdio::null()).stderr(Stdio::null()).status();
        }
    }

    impl Drop for Release {
        fn drop(&mut self) {
            self.stop();
        }
    }

    // A space, an apostrophe and a character outside ASCII in the folder name, so the quoting and the encoding of the
    // script path are exercised on every platform.
    let temp = crate::temp::TempDir::new("craft launcher's pipe \u{fc}-").unwrap();
    let release = Release::new(temp.path());
    #[cfg(windows)]
    let script = temp.path().join("hold.ps1");
    // Declared after `temp`, so the signal stays until the child has answered, however the test exits.
    let _release = release.clone();
    // The deadline only ends a hang: without the fix the launcher waits for the pipe to close, which can only happen
    // after the release below, so the test never reaches it.
    with_deadline(Duration::from_secs(30), "a refusing launcher with a child holding its pipe", move || {
        #[cfg(windows)]
        let refuses = {
            use std::os::windows::process::CommandExt as _;

            /// `path` as a PowerShell single-quoted literal, with each `'` in it written `''`.
            fn powershell_literal(path: &Path) -> String {
                format!("'{}'", path.to_string_lossy().replace('\'', "''"))
            }

            // The BOM makes Windows PowerShell read the script as UTF-8, so a folder name outside ASCII reaches the
            // paths intact. `$PID` is the child's own id, which the fixture stops it by when it does not answer the
            // release.
            let body = format!(
                "\u{feff}$PID | Set-Content -NoNewline -LiteralPath {}\r\nwhile (-not (Test-Path -LiteralPath {})) {{ Start-Sleep -Milliseconds 50 }}\r\nSet-Content -NoNewline -LiteralPath {} -Value ''\r\n",
                powershell_literal(&release.pid),
                powershell_literal(&release.release),
                powershell_literal(&release.gone)
            );
            std::fs::write(&script, body).unwrap();
            // `/S` makes cmd drop only the outer quotes, so the quoted script path reaches `start` intact. The empty
            // title comes first, because `start` would read a quoted first argument as the window title.
            let mut command = Command::new("cmd");
            command.raw_arg(format!(
                "/S /C \"start \"\" /B powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File \"{}\" & echo nope 1>&2 & exit 3\"",
                script.display()
            ));
            command
        };
        #[cfg(not(windows))]
        let refuses = {
            // The launcher records the background child's id before it exits, so the fixture can stop the child even
            // when the release is not seen.
            let mut command = Command::new("sh");
            command
                .args(["-c", "(until [ -e \"$1\" ]; do sleep 0.05; done; touch \"$2\") & echo $! > \"$3\"; echo nope >&2; exit 3", "sh"])
                .arg(&release.release)
                .arg(&release.gone)
                .arg(&release.pid);
            command
        };
        let error = run_launcher(refuses, Duration::from_secs(60)).unwrap_err();
        assert!(error.to_string().contains("nope"), "{error}");
        assert!(release.started(), "the child should have started, holding the pipe");
        assert!(!release.gone.exists(), "the child should still hold the pipe when the launcher answers");
        release.stop();
    });
}

/// A program on the host that inherited `FLATPAK_ID` is in no sandbox: it checks the chosen browser itself instead of
/// asking `flatpak-spawn`, and looks for the app's desktop entry before it changes the default app. The variable is set
/// for a child process that runs this test alone.
#[cfg(target_os = "linux")]
#[test]
fn an_inherited_flatpak_id_does_not_count_as_a_sandbox() {
    use crate::default_app::{AppIdentity, DefaultAppError, make_default};
    const CHILD: &str = "CRAFT_INHERITED_FLATPAK_ID_CHILD";
    const CHECKED: &str = "the child checked both";
    if std::path::Path::new("/.flatpak-info").exists() {
        eprintln!("SKIPPED: this computer runs the tests in a Flatpak");
        return;
    }
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "open_tests::an_inherited_flatpak_id_does_not_count_as_a_sandbox", "--nocapture"])
            .env(CHILD, "1")
            .env("FLATPAK_ID", "org.example.Terminal")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success() && text.contains(CHECKED), "{text}");
        return;
    }
    // A folder exists and is no application, which only the check on this side of a sandbox can tell.
    let folder = crate::temp::TempDir::new("craft-inherited-id-").unwrap();
    let error = crate::open::open_url_with(folder.path(), "https://x.test/").unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput, "{error}");
    let app = AppIdentity {
        registered_name: "Missing".into(),
        desktop_id: "org.example.craft-not-installed.desktop".into(),
        mime_types: vec!["application/x-craft-test".into()],
    };
    assert_eq!(make_default(&app), Err(DefaultAppError::NotInstalled));
    eprintln!("{CHECKED}");
}

/// Input that can't be handed safely to a browser is refused before anything is started, so even a missing browser
/// reports the input rather than `NotFound`; a URL with a scheme gets past the check to the missing browser.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn open_url_with_refuses_input_it_cannot_hand_to_a_browser() {
    use crate::open::open_url_with;
    use std::io::ErrorKind;
    let temp = crate::temp::TempDir::new("craft-open-url-").unwrap();
    let missing = temp.path().join("missing-browser");
    let kind = |browser: &std::path::Path, url: &str| open_url_with(browser, url).unwrap_err().kind();
    assert_eq!(kind(std::path::Path::new("browser"), "https://x.test/"), ErrorKind::InvalidInput, "a relative browser");
    assert_eq!(kind(&missing, "-rf"), ErrorKind::InvalidInput, "an option-like URL");
    // Some browsers trim white space before they look for an option, and on Windows an option can start with `/`.
    assert_eq!(kind(&missing, " --remote-debugging-port=9222"), ErrorKind::InvalidInput, "an option after a space");
    assert_eq!(kind(&missing, "/flag"), ErrorKind::InvalidInput, "an option in the Windows style");
    assert_eq!(kind(&missing, ""), ErrorKind::InvalidInput, "an empty URL");
    // In a sandbox the host reports the missing browser instead, which is not `InvalidInput` either.
    assert_ne!(kind(&missing, "https://x.test/?a=1&b=2"), ErrorKind::InvalidInput, "a URL with a scheme");
    assert_eq!(kind(&missing, "https://x.test/\u{0}"), ErrorKind::InvalidInput, "a URL with a control character");
    #[cfg(windows)]
    assert_eq!(kind(&missing, "https://x.test/\" --flag \""), ErrorKind::InvalidInput, "a URL with a double quote");
}
