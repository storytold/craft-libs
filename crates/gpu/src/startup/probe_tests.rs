use super::probe::*;
use super::*;
use egui_wgpu::WgpuSetup;
use std::io::{self, Write as _};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::Command;

const WINDOWS: &[Mode] = &[Mode::Default, Mode::Dx12, Mode::OpenGl, Mode::Software];
const LINUX: &[Mode] = &[Mode::Default, Mode::Software];
const V: &str = "1.2.3";
const NOW: u64 = 1_000_000;

fn record(mode: Mode, open: bool, started: u64) -> Record {
    Record { version: V.to_string(), mode, drivers: "GPU 1.0".to_string(), started, open }
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("craft-graphics-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    dir
}

#[test]
fn a_start_tests_its_mode_when_anything_changed_or_the_last_start_hung() {
    let ok = record(Mode::Default, false, NOW - 3600);
    assert_eq!(need(None, Mode::Default, V, "GPU 1.0", NOW), Need::Test, "nothing known yet");
    assert_eq!(need(Some(&ok), Mode::Default, V, "GPU 1.0", NOW), Need::No, "nothing changed");
    assert_eq!(need(Some(&ok), Mode::Default, "1.2.4", "GPU 1.0", NOW), Need::Test, "another version");
    assert_eq!(need(Some(&ok), Mode::Dx12, V, "GPU 1.0", NOW), Need::Test, "another mode");
    assert_eq!(need(Some(&ok), Mode::Default, V, "GPU 1.1", NOW), Need::Test, "a driver update");
    // A start that never painted nor came back: hung once it is old enough, else maybe still starting.
    let open = record(Mode::Default, true, NOW - HUNG_AFTER.as_secs());
    assert_eq!(need(Some(&open), Mode::Default, V, "GPU 1.0", NOW), Need::LastHung);
    let young = record(Mode::Default, true, NOW - 5);
    assert_eq!(need(Some(&young), Mode::Default, V, "GPU 1.0", NOW), Need::Test);
}

#[test]
fn the_modes_tested_follow_the_fallback_and_skip_one_that_hung() {
    assert_eq!(candidates(WINDOWS, Mode::Default, false, false), vec![Mode::Default, Mode::Dx12, Mode::OpenGl, Mode::Software]);
    assert_eq!(candidates(WINDOWS, Mode::Default, true, false), vec![Mode::Dx12, Mode::OpenGl, Mode::Software], "the hung mode does not come back");
    assert_eq!(candidates(WINDOWS, Mode::Software, false, false), vec![Mode::Software, Mode::Default, Mode::Dx12, Mode::OpenGl]);
    assert_eq!(candidates(WINDOWS, Mode::Dx12, true, false), vec![Mode::OpenGl, Mode::Software, Mode::Default]);
    assert_eq!(candidates(LINUX, Mode::Default, false, false), vec![Mode::Default, Mode::Software]);
    // `--graphics`: only that mode
    assert_eq!(candidates(WINDOWS, Mode::Dx12, false, true), vec![Mode::Dx12]);
}

#[test]
fn the_report_follows_the_childs_lines() {
    let mut r = Report::default();
    for line in [
        r#"{"stage":"instance"}"#,
        "not json",
        r#"{"stage":"adapters"}"#,
        r#"{"stage":"adapter","adapters":["NVIDIA GeForce RTX 3060 (Vulkan, NVIDIA 617.14)","Microsoft Basic Render Driver (Dx12)"]}"#,
        r#"{"stage":"device","chosen":"NVIDIA GeForce RTX 3060 (Vulkan, NVIDIA 617.14)"}"#,
    ] {
        r.take(line);
    }
    assert_eq!(r.stage.as_deref(), Some("device"));
    assert_eq!(r.adapters.len(), 2);
    assert_eq!(r.chosen.as_deref(), Some("NVIDIA GeForce RTX 3060 (Vulkan, NVIDIA 617.14)"));
    assert!(!r.done && r.error.is_none());
    let text = outcome_text(&Outcome::Hung(r.clone(), 25));
    assert!(text.contains("device") && text.contains("NVIDIA") && text.contains("25"));
    r.take(r#"{"stage":"done"}"#);
    assert!(r.done);
    let mut failed = Report::default();
    failed.take(r#"{"stage":"adapter","adapters":["llvmpipe (Vulkan)"]}"#);
    failed.take(r#"{"stage":"error","error":"no software graphics adapter"}"#);
    assert!(outcome_text(&Outcome::Failed(failed)).contains("llvmpipe"));
    let died = Report { stage: Some("instance".to_string()), ..Report::default() };
    assert!(outcome_text(&Outcome::Died(died, Some(-1073741819))).contains("driver"));
}

/// A command that writes `lines` and exits with `code`.
#[cfg(windows)]
fn lines_then_exit(lines: &[&str], code: i32) -> Command {
    use std::os::windows::process::CommandExt as _;
    // cmd's `echo` prints the rest of its command verbatim, quotes included.
    let script: String = lines.iter().map(|l| format!("echo {l}&")).collect();
    let mut cmd = Command::new("cmd");
    cmd.raw_arg(format!("/C {script}exit {code}"));
    cmd
}

/// A command that writes `lines` and exits with `code`.
#[cfg(not(windows))]
fn lines_then_exit(lines: &[&str], code: i32) -> Command {
    let script: String = lines.iter().map(|l| format!("printf '%s\\n' '{l}'; ")).collect();
    let mut cmd = Command::new("sh");
    cmd.arg("-c").arg(format!("{script}exit {code}"));
    cmd
}

/// The verdict waits for the child's last lines, however late they reach the reader: on a busy
/// machine they can arrive well after the child has exited.
#[cfg(not(windows))]
#[test]
fn a_test_starts_last_lines_count_however_late_they_arrive() {
    // The shell exits at once; a process it left behind writes the lines a second later.
    let mut late = Command::new("sh");
    late.arg("-c").arg(r#"(sleep 1; printf '%s\n' '{"stage":"error","error":"no adapter"}') & exit 1"#);
    let failed = run_test(late, Duration::from_secs(20));
    assert!(matches!(&failed, Outcome::Failed(r) if r.error.as_deref() == Some("no adapter")), "{failed:?}");
}

/// The port the hung test start below connects to, set only for that child process.
const HUNG_CHILD_PORT: &str = "CRAFT_GPU_TEST_HUNG_CHILD_PORT";

/// The hung test start of `a_test_start_that_hangs_is_ended_after_the_timeout`, run by that test
/// as a child process of this test binary. It connects to the test's port, writes no stage line,
/// and echoes every byte it reads until the test closes the connection.
#[test]
#[ignore = "a child process of a_test_start_that_hangs_is_ended_after_the_timeout"]
fn a_hung_test_start() {
    let Some(port) = std::env::var(HUNG_CHILD_PORT).ok().and_then(|p| p.parse::<u16>().ok()) else { return };
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).expect("connect to the test");
    let mut byte = [0u8; 1];
    while matches!(stream.read(&mut byte), Ok(1)) {
        if stream.write_all(&byte).is_err() {
            break;
        }
    }
}

#[test]
fn a_test_start_that_hangs_is_ended_after_the_timeout() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    let exe = std::env::current_exe().unwrap();
    // The child has to connect before the timeout ends it, so a run where it did not gets twice the timeout.
    let mut timeout = Duration::from_secs(1);
    let mut connection = None;
    for _ in 0..6 {
        let mut child = Command::new(&exe);
        child.args(["startup::probe_tests::a_hung_test_start", "--exact", "--ignored"]).env(HUNG_CHILD_PORT, &port);
        let outcome = run_test(child, timeout);
        assert!(matches!(outcome, Outcome::Hung(_, secs) if secs == timeout.as_secs()), "{outcome:?}");
        match listener.accept() {
            Ok((stream, _)) => {
                connection = Some(stream);
                break;
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => timeout *= 2,
            Err(e) => panic!("can't accept the hung test start: {e}"),
        }
    }
    let mut connection = connection.expect("the hung test start never connected");
    connection.set_nonblocking(false).unwrap();
    // The child does not exit while this connection is open, so a `run_test` that waited for it to
    // exit would not have returned. A child that is still running echoes the byte; an ended one
    // closed its end of the connection, and the read finds the end or an error.
    let _ = connection.write_all(b"x");
    let mut byte = [0u8; 1];
    let read = connection.read(&mut byte);
    assert!(!matches!(read, Ok(1)), "the hung test start still runs after run_test returned: {read:?}");
}

#[test]
fn a_test_start_passes_fails_or_dies_as_its_lines_and_exit_say() {
    let passed = run_test(lines_then_exit(&[r#"{"stage":"instance"}"#, r#"{"stage":"done"}"#], 0), Duration::from_secs(20));
    assert!(matches!(passed, Outcome::Passed(_)), "{passed:?}");
    let failed = run_test(lines_then_exit(&[r#"{"stage":"error","error":"no adapter"}"#], 1), Duration::from_secs(20));
    assert!(matches!(&failed, Outcome::Failed(r) if r.error.as_deref() == Some("no adapter")), "{failed:?}");
    let died = run_test(lines_then_exit(&[r#"{"stage":"device"}"#], 3), Duration::from_secs(20));
    assert!(matches!(&died, Outcome::Died(r, Some(3)) if r.stage.as_deref() == Some("device")), "{died:?}");
    let missing = run_test(Command::new("app-no-such-program-for-the-test"), Duration::from_secs(20));
    assert!(matches!(missing, Outcome::NotRun(_)), "{missing:?}");
}

#[test]
fn a_hung_mode_moves_on_to_one_that_passes_and_the_record_closes_when_the_start_ends() {
    let dir = temp_dir("move-on");
    let mut start = Start::begin_at(Some(&dir), false, None, NOW, 7, env!("CARGO_PKG_VERSION"));
    let first = start.mode();
    let modes = candidates(LADDER, first, false, false);
    let passed = test_modes(Path::new("app"), &mut start, &modes, "GPU 1.0", |_, mode| {
        if mode == first {
            Outcome::Hung(Report { stage: Some("device".to_string()), ..Report::default() }, 25)
        } else {
            Outcome::Passed(Report::default())
        }
    });
    if LADDER.len() > 1 {
        assert_eq!(passed, Ok(()));
        assert_ne!(start.mode(), first, "moved on from the mode that hung");
        assert_eq!(start.failed().len(), 1);
        assert_eq!(start.failed()[0].0, first);
        assert!(start.failed()[0].1.contains("device"), "{:?}", start.failed());
        let saved = read_small(&dir.join(TEST_FILE)).and_then(|t| parse_record(&t));
        assert_eq!(saved.as_ref().map(|r| (r.mode, r.open)), Some((start.mode(), true)), "open until the start paints or ends");
        start.finish();
        let closed = read_small(&dir.join(TEST_FILE)).and_then(|t| parse_record(&t));
        assert_eq!(closed.map(|r| r.open), Some(false));
    } else {
        assert_eq!(passed, Err(()), "nothing to move on to");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_test_start_that_cannot_run_starts_as_before() {
    let dir = temp_dir("not-run");
    let mut start = Start::begin_at(Some(&dir), false, None, NOW, 9, env!("CARGO_PKG_VERSION"));
    let first = start.mode();
    let result = test_modes(Path::new("app"), &mut start, &[first], "", |_, _| Outcome::NotRun("access denied".to_string()));
    assert_eq!(result, Ok(()));
    assert_eq!(start.mode(), first);
    assert!(start.failed().is_empty());
    start.finish();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_record_reads_back_and_rejects_anything_else() {
    let r = record(Mode::Default, true, NOW);
    assert_eq!(parse_record(&record_json(&r)), Some(r));
    assert_eq!(parse_record("{}"), None);
    assert_eq!(parse_record(r#"{"version":"1","mode":"vulkan","drivers":"","started":1,"open":true}"#), None);
    assert_eq!(parse_record("not json"), None);
}

/// The wgpu setup the window would use for `mode` on this platform.
fn setup_for(mode: Mode) -> WgpuSetup {
    let mut options = eframe::NativeOptions::default();
    if let WgpuSetup::CreateNew(create) = &mut options.wgpu_options.wgpu_setup {
        super::apply(create, mode);
    }
    options.wgpu_options.wgpu_setup
}

/// A mode whose backend this platform lacks reports an error instead of a device.
#[test]
fn the_test_start_reports_a_missing_backend_as_an_error() {
    if cfg!(windows) || cfg!(target_os = "macos") {
        return;
    }
    // DirectX 12 does not exist off Windows: no adapter, an error line and exit code 1.
    let args = [std::ffi::OsString::from(CHILD_ARG), std::ffi::OsString::from(Mode::Default.name())];
    assert_eq!(child_main(&args, |_| setup_for(Mode::Dx12)), Some(1));
}

/// The arguments an app hands its child follow the mode, so the child still reads its mode and the app gets them
/// (a Nightly's launch profile).
#[test]
fn the_childs_command_carries_the_apps_arguments_after_its_mode() {
    let extra = [std::ffi::OsString::from("--launch-profile"), std::ffi::OsString::from("nightly-v1")];
    let cmd = child_command(Path::new("app"), Mode::Software, &extra);
    let args: Vec<&std::ffi::OsStr> = cmd.get_args().collect();
    assert_eq!(args.first().copied(), Some(std::ffi::OsStr::new(CHILD_ARG)));
    assert_eq!(args.get(1).copied(), Some(std::ffi::OsStr::new(Mode::Software.name())));
    assert_eq!(&args[2..], [extra[0].as_os_str(), extra[1].as_os_str()]);
    let plain = child_command(Path::new("app"), Mode::Software, &[]);
    assert_eq!(plain.get_args().count(), 2, "an app that hands nothing gets the bare re-entry line");
}

/// The modes a fake test start was asked to test, shared with the start.
type SeenModes = std::rc::Rc<std::cell::RefCell<Vec<Mode>>>;

/// A counter of the modes a fake test start was asked to test.
fn counting(outcome: impl Fn(Mode) -> Outcome) -> (SeenModes, impl Fn(&Path, Mode) -> Outcome) {
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let log = std::rc::Rc::clone(&seen);
    (seen, move |_: &Path, mode: Mode| {
        log.borrow_mut().push(mode);
        outcome(mode)
    })
}

#[test]
fn a_start_tests_once_then_starts_directly_until_something_changes() {
    let dir = temp_dir("choose-once");
    let exe = Path::new("app");
    let mut start = Start::begin_at(Some(&dir), false, None, NOW, 11, env!("CARGO_PKG_VERSION"));
    let (seen, test) = counting(|_| Outcome::Passed(Report::default()));
    assert_eq!(choose_with(&mut start, false, exe, "GPU 1.0", test), Ok(()));
    assert_eq!(seen.borrow().len(), 1, "nothing known yet: one test");
    start.finish();
    // The same version, mode and drivers, and that start ended: no test this time.
    let mut again = Start::begin_at(Some(&dir), false, None, NOW, 12, env!("CARGO_PKG_VERSION"));
    let (seen, test) = counting(|_| Outcome::Passed(Report::default()));
    assert_eq!(choose_with(&mut again, false, exe, "GPU 1.0", test), Ok(()));
    assert!(seen.borrow().is_empty(), "started directly");
    again.finish();
    // A driver update tests again.
    let mut updated = Start::begin_at(Some(&dir), false, None, NOW, 13, env!("CARGO_PKG_VERSION"));
    let (seen, test) = counting(|_| Outcome::Passed(Report::default()));
    assert_eq!(choose_with(&mut updated, false, exe, "GPU 2.0", test), Ok(()));
    assert_eq!(seen.borrow().len(), 1);
    updated.finish();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_start_that_hung_in_its_window_moves_on_from_its_mode() {
    let dir = temp_dir("choose-hung");
    let exe = Path::new("app");
    let mut start = Start::begin_at(Some(&dir), false, None, NOW, 14, env!("CARGO_PKG_VERSION"));
    let first = start.mode();
    // The last start in this mode began long ago and is still open: it never got its window.
    let stuck = Record {
        version: env!("CARGO_PKG_VERSION").to_string(),
        mode: first,
        drivers: "GPU 1.0".to_string(),
        started: unix_now().saturating_sub(HUNG_AFTER.as_secs() * 2),
        open: true,
    };
    let _ = write_atomic(&dir.join(TEST_FILE), &record_json(&stuck));
    let (seen, test) = counting(|_| Outcome::Passed(Report::default()));
    let result = choose_with(&mut start, false, exe, "GPU 1.0", test);
    if LADDER.len() > 1 {
        assert_eq!(result, Ok(()));
        assert!(!seen.borrow().contains(&first), "the hung mode is not tested again: {:?}", seen.borrow());
        assert_ne!(start.mode(), first);
        assert!(start.failed().iter().any(|(m, e)| *m == first && e.contains("never showed its window")), "{:?}", start.failed());
    } else {
        assert!(result.is_err(), "nothing to move on to");
    }
    start.finish();
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(all(windows, not(target_arch = "x86")))]
#[test]
fn begin_keeps_gl_private_until_the_recovery_probe_passes() {
    let dir = temp_dir("gl-begin");
    let path = dir.join(STATE_FILE);
    write_atomic(&path, &state_json(Saved { mode: Mode::Dx12, failures: 1 })).expect("saved DX12 failure");
    let dx = Start::begin_at(Some(&dir), false, None, NOW, 32, V);
    assert_eq!(dx.mode(), Mode::Dx12);
    let mut start = Start::begin_at(Some(&dir), false, None, NOW + DEATH_WINDOW.as_secs(), 33, V);
    assert_eq!(start.mode(), Mode::Software, "a caller skipping choose may safely apply this mode");
    let (seen, test) = counting(|_| Outcome::Passed(Report::default()));
    assert_eq!(choose_with(&mut start, false, Path::new("app"), "GPU 1.0", test), Ok(()));
    assert_eq!(*seen.borrow(), [Mode::OpenGl]);
    assert_eq!(start.mode(), Mode::OpenGl);
    start.confirm();
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(all(windows, not(target_arch = "x86")))]
#[test]
fn an_unprobed_software_crash_does_not_count_against_gl() {
    let dir = temp_dir("gl-accounting");
    let unprobed = Start::begin_at(Some(&dir), false, Some(Mode::OpenGl), NOW, 45, V);
    assert_eq!(unprobed.mode(), Mode::Software);
    let mut retry = Start::begin_at(Some(&dir), false, None, NOW + DEATH_WINDOW.as_secs(), 46, V);
    let saved = read_small(&dir.join(STATE_FILE)).and_then(|s| parse_state(&s));
    assert_eq!(saved, Some(Saved { mode: Mode::OpenGl, failures: 0 }));
    let attempts = || list_attempts(&dir.join(ATTEMPTS_DIR)).into_iter().filter_map(|(_, a)| a.map(|a| a.mode)).collect::<Vec<_>>();
    assert_eq!(attempts(), [Mode::Software]);
    let (seen, test) = counting(|_| Outcome::Passed(Report::default()));
    assert_eq!(choose_with(&mut retry, false, Path::new("app"), "GPU 1.0", test), Ok(()));
    assert_eq!(*seen.borrow(), [Mode::OpenGl]);
    assert_eq!(attempts(), [Mode::OpenGl]);
    retry.confirm();
    assert!(attempts().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(all(windows, not(target_arch = "x86")))]
#[test]
fn skipping_the_probe_confirms_the_software_mode_that_actually_painted() {
    let dir = temp_dir("gl-skipped");
    let start = Start::begin_at(Some(&dir), false, Some(Mode::OpenGl), NOW, 34, V);
    assert_eq!(start.mode(), Mode::Software);
    start.confirm();
    let saved = read_small(&dir.join(STATE_FILE)).and_then(|s| parse_state(&s));
    assert_eq!(saved.map(|s| s.mode), Some(Mode::Software));
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(all(windows, not(target_arch = "x86")))]
#[test]
fn a_window_retry_tracks_the_gl_hang_until_the_window_paints() {
    let dir = temp_dir("gl-retry");
    let mut start = Start::begin_at(Some(&dir), false, None, NOW, 31, V);
    let (_, test) = counting(|_| Outcome::Passed(Report::default()));
    assert_eq!(choose_with(&mut start, false, Path::new("app"), "GPU 1.0", test), Ok(()));
    assert!(start.step_down("default window failed"));
    assert_eq!(start.mode(), Mode::Dx12);
    assert!(start.step_down_with("DX12 window failed", |_| Ok(())));
    assert_eq!(start.mode(), Mode::OpenGl);
    let read = || read_small(&dir.join(TEST_FILE)).and_then(|t| parse_record(&t));
    let gl = read().expect("window record");
    let later = gl.started + HUNG_AFTER.as_secs() + 1;
    assert_eq!(need(Some(&gl), Mode::OpenGl, V, &gl.drivers, later), Need::LastHung);
    start.confirm();
    assert_eq!(need(read().as_ref(), Mode::OpenGl, V, &gl.drivers, later), Need::No);
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(all(windows, not(target_arch = "x86")))]
#[test]
fn opengl_without_a_data_folder_still_needs_a_passing_child() {
    let exe = Path::new("app");
    let mut forced = Start::begin_at(None, false, Some(Mode::OpenGl), NOW, 21, V);
    assert_eq!(forced.mode(), Mode::Software);
    let (seen, test) = counting(|_| Outcome::NotRun("access denied".into()));
    assert!(choose_with(&mut forced, true, exe, "", test).is_err());
    assert_eq!(forced.mode(), Mode::Software);
    assert_eq!(*seen.borrow(), [Mode::OpenGl]);
    assert_eq!(forced.failed()[0].0, Mode::OpenGl);

    let mut ok = Start::begin_at(None, false, Some(Mode::OpenGl), NOW, 22, V);
    let (seen, test) = counting(|_| Outcome::Passed(Report::default()));
    assert_eq!(choose_with(&mut ok, true, exe, "", test), Ok(()));
    assert_eq!(*seen.borrow(), [Mode::OpenGl]);
    assert_eq!(ok.mode(), Mode::OpenGl);
}

#[cfg(all(windows, not(target_arch = "x86")))]
#[test]
fn automatic_opengl_without_a_data_folder_recovers_after_a_driver_crash() {
    let mut start = Start::begin_at(None, false, Some(Mode::OpenGl), NOW, 24, V);
    let (seen, test) = counting(|mode| match mode {
        Mode::OpenGl => Outcome::Died(Report::default(), Some(-1)),
        _ => Outcome::Passed(Report::default()),
    });
    assert_eq!(choose_with(&mut start, false, Path::new("app"), "", test), Ok(()));
    assert_eq!(*seen.borrow(), [Mode::OpenGl, Mode::Software]);
    assert_eq!(start.mode(), Mode::Software);
}

#[cfg(all(windows, not(target_arch = "x86")))]
#[test]
fn a_saved_gl_mode_that_cannot_be_tested_falls_back_without_loading_the_driver() {
    let dir = temp_dir("gl-not-run");
    let mut start = Start::begin_at(Some(&dir), false, Some(Mode::OpenGl), NOW, 19, V);
    let (seen, test) = counting(|_| Outcome::NotRun("access denied".to_string()));
    assert_eq!(choose_with(&mut start, false, Path::new("app"), "", test), Ok(()));
    assert_eq!(*seen.borrow(), [Mode::OpenGl, Mode::Software]);
    assert_eq!(start.mode(), Mode::Software);
    start.finish();
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(all(windows, not(target_arch = "x86")))]
#[test]
fn saved_software_survives_an_upgrade_until_reset_then_gl_wins_before_warp() {
    let dir = temp_dir("upgrade-gl");
    let exe = Path::new("app");
    Start::begin_at(Some(&dir), false, Some(Mode::Software), NOW, 20, "old").confirm();
    let mut saved = Start::begin_at(Some(&dir), false, None, NOW + 1, 21, V);
    let (seen, test) = counting(|_| Outcome::Passed(Report::default()));
    assert_eq!(choose_with(&mut saved, false, exe, "", test), Ok(()));
    assert_eq!(*seen.borrow(), [Mode::Software]);
    saved.confirm();

    let mut reset = Start::begin_at(Some(&dir), false, Some(Mode::Default), NOW + 2, 22, V);
    let (seen, test) = counting(|mode| match mode {
        Mode::OpenGl | Mode::Software => Outcome::Passed(Report::default()),
        _ => Outcome::Failed(Report::default()),
    });
    assert_eq!(choose_with(&mut reset, true, exe, "", test), Ok(()));
    assert_eq!(*seen.borrow(), [Mode::Default, Mode::Dx12, Mode::OpenGl]);
    reset.confirm();
    let mut again = Start::begin_at(Some(&dir), false, None, NOW + 3, 23, V);
    assert_eq!(again.mode(), Mode::Software);
    let (seen, test) = counting(|_| Outcome::Failed(Report::default()));
    assert_eq!(choose_with(&mut again, false, exe, "", test), Ok(()));
    assert!(seen.borrow().is_empty(), "reuse a matching successful GL probe");
    assert_eq!(again.mode(), Mode::OpenGl);
    again.finish();
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(all(windows, not(target_arch = "x86")))]
#[test]
fn reset_to_default_still_reaches_warp_after_an_opengl_driver_crash() {
    let dir = temp_dir("reset-warp");
    let mut start = Start::begin_at(Some(&dir), false, Some(Mode::Default), NOW, 23, V);
    let (seen, test) = counting(|mode| match mode {
        Mode::Software => Outcome::Passed(Report::default()),
        Mode::OpenGl => Outcome::Died(Report::default(), Some(-1)),
        _ => Outcome::Failed(Report::default()),
    });
    assert_eq!(choose_with(&mut start, true, Path::new("app"), "", test), Ok(()));
    assert_eq!(seen.borrow().iter().map(|m| m.name()).collect::<Vec<_>>(), ["default", "dx12", "opengl", "software"]);
    assert_eq!(start.mode(), Mode::Software);
    start.confirm();
    let again = Start::begin_at(Some(&dir), false, None, NOW + 1, 24, V);
    assert_eq!(again.mode(), Mode::Software);
    again.finish();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn no_mode_passing_or_a_chosen_mode_failing_returns_the_message() {
    let dir = temp_dir("choose-none");
    let exe = Path::new("app");
    let mut start = Start::begin_at(Some(&dir), false, None, NOW, 15, env!("CARGO_PKG_VERSION"));
    let (seen, test) = counting(|_| Outcome::Hung(Report { stage: Some("device".to_string()), ..Report::default() }, 25));
    let msg = choose_with(&mut start, false, exe, "", test).err().unwrap_or_default();
    assert_eq!(seen.borrow().len(), LADDER.len(), "every mode tested");
    assert_eq!(msg.len(), LADDER.len());
    assert!(msg.iter().all(|(_, error)| error.contains("device")));
    start.finish();
    // `--graphics`: only that mode, and its failure is the message.
    let chosen = LADDER.last().copied().unwrap_or(Mode::Default);
    let mut forced = Start::begin_at(Some(&dir), false, Some(chosen), NOW, 16, env!("CARGO_PKG_VERSION"));
    let (seen, test) = counting(|_| Outcome::Failed(Report { error: Some("no adapter".to_string()), ..Report::default() }));
    let msg = choose_with(&mut forced, true, exe, "", test).err().unwrap_or_default();
    assert_eq!(*seen.borrow(), vec![chosen]);
    assert!(msg.iter().any(|(_, error)| error.contains("no adapter")));
    forced.finish();
    // Without a data folder there is nothing to compare with: start as before.
    let mut bare = Start::begin_at(None, false, None, NOW, 17, env!("CARGO_PKG_VERSION"));
    let (seen, test) = counting(|_| Outcome::Passed(Report::default()));
    assert_eq!(choose_with(&mut bare, false, exe, "", test), Ok(()));
    assert!(seen.borrow().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A start that ends in the message, because no mode passed, keeps an earlier hang on record:
/// closing it would let the next launch start the hung mode untested.
#[test]
fn a_start_that_ends_in_the_message_keeps_an_earlier_hang_on_record() {
    let dir = temp_dir("choose-abandon");
    let exe = Path::new("app");
    let mut start = Start::begin_at(Some(&dir), false, None, NOW, 19, env!("CARGO_PKG_VERSION"));
    let first = start.mode();
    let stuck = Record {
        version: env!("CARGO_PKG_VERSION").to_string(),
        mode: first,
        drivers: "GPU 1.0".to_string(),
        started: unix_now().saturating_sub(HUNG_AFTER.as_secs() * 2),
        open: true,
    };
    let _ = write_atomic(&dir.join(TEST_FILE), &record_json(&stuck));
    let (_, test) = counting(|_| Outcome::Hung(Report::default(), 25));
    assert!(choose_with(&mut start, false, exe, "GPU 1.0", test).is_err());
    start.abandon();
    let kept = read_small(&dir.join(TEST_FILE)).and_then(|t| parse_record(&t));
    assert_eq!(kept.as_ref().map(|r| (r.mode, r.open)), Some((first, true)), "still open");
    assert_eq!(need(kept.as_ref(), first, env!("CARGO_PKG_VERSION"), "GPU 1.0", unix_now()), Need::LastHung, "the next launch moves on again");
    // `finish` would have closed it, which is why the message path doesn't use it.
    start.finish();
    let closed = read_small(&dir.join(TEST_FILE)).and_then(|t| parse_record(&t));
    assert_eq!(closed.map(|r| r.open), Some(false));
    let _ = std::fs::remove_dir_all(&dir);
}
