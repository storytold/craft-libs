//! A record held by a child dies with the child.
//!
//! `hold_until_killed` returns at once unless `CRAFT_HOLD_DIR` is set.
//! The parent test spawns that child, checks the live record, sends SIGKILL,
//! and checks that `Discovery::scan` removed it. Drop does not run on SIGKILL.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

/// The line the child prints on its own stdout once its record is published.
const READY: &str = "craft-hold: ready";

use craft_ipc::{Discovery, InstanceRecord, RuntimeDir};

#[test]
fn hold_until_killed() {
    let Ok(dir) = std::env::var("CRAFT_HOLD_DIR") else {
        return;
    };
    let runtime = RuntimeDir::at(&dir).unwrap();
    let app = "effectcraft";
    let pid = std::process::id();
    let endpoint = runtime.unix_endpoint(app, pid).unwrap();
    let record = InstanceRecord::new(app, "0.8.3", pid, endpoint).unwrap();
    let held = Discovery::publish(&runtime, record).unwrap();
    // Written to the process's stdout directly: the test harness captures `println!`.
    let mut out = std::io::stdout();
    writeln!(out, "{READY}").unwrap();
    out.flush().unwrap();
    let _held = held;
    // park can wake without an unpark. Loop so Drop does not run until SIGKILL.
    loop {
        std::thread::park();
    }
}

#[test]
fn sigkill_drops_the_record() {
    let path = hold_dir();
    let _ = std::fs::remove_dir_all(&path);
    let runtime = RuntimeDir::at(&path).unwrap();
    let exe = std::env::current_exe().unwrap();
    let mut child = Command::new(exe)
        .args(["--exact", "discovery::hold_until_killed", "--test-threads=1"])
        .env("CRAFT_HOLD_DIR", &path)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut guard = HoldCleanup { dir: path.clone(), child: Some(child) };
    // The child's stdout ends without the ready line when it exits first.
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        // The harness prints "test <name> ... " without a newline before the test runs.
        let ready = BufReader::new(stdout).lines().map_while(Result::ok).any(|line| line.ends_with(READY));
        let _ = tx.send(ready);
    });
    // The timeout only keeps a broken build from hanging the test run.
    let ready = rx.recv_timeout(Duration::from_secs(60)).expect("child did not print ready");
    if !ready {
        if let Some(status) = guard.child.as_mut().unwrap().try_wait().unwrap() {
            panic!("child exited before ready: {status}");
        }
        panic!("the child's stdout ended before the ready line");
    }
    let child_pid = guard.child.as_ref().unwrap().id();
    let live = Discovery::scan(&runtime).unwrap();
    assert_eq!(live.len(), 1, "expected one live record");
    assert_eq!(live[0].pid, child_pid);
    assert_eq!(live[0].app, "effectcraft");
    let mut child = guard.child.take().unwrap();
    child.kill().unwrap();
    let status = child.wait().unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(status.signal(), Some(9), "SIGKILL so the child's Drop does not unlock");
    }
    #[cfg(not(unix))]
    {
        let _ = status;
    }
    let live = Discovery::scan(&runtime).unwrap();
    assert!(live.is_empty(), "scan should drop the record after SIGKILL, got {live:?}");
    assert!(!runtime.record_file("effectcraft", child_pid).exists(), "record json should be gone");
}

struct HoldCleanup {
    dir: PathBuf,
    child: Option<Child>,
}

impl Drop for HoldCleanup {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn hold_dir() -> PathBuf {
    let mut bytes = [0u8; 4];
    getrandom::getrandom(&mut bytes).unwrap();
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    std::env::temp_dir().join(format!("cl-hold-{hex}"))
}
