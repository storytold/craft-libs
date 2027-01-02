use crate::startup::*;
use egui_wgpu::wgpu::{self, Backends};
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

const WINDOWS: &[Mode] = &[Mode::Default, Mode::Dx12, Mode::OpenGl, Mode::Software];
const LINUX: &[Mode] = &[Mode::Default, Mode::LowPower, Mode::Software];
const MACOS: &[Mode] = &[Mode::Default];

#[test]
fn no_mode_validates_indirect_calls() {
    if std::env::var_os("WGPU_VALIDATION_INDIRECT_CALL").is_some() {
        eprintln!("SKIPPED: WGPU_VALIDATION_INDIRECT_CALL is set");
        return;
    }
    let mut default = egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    apply(&mut default, Mode::Default);
    for mode in [Mode::Default, Mode::Dx12, Mode::LowPower, Mode::Software] {
        let mut setup = egui_wgpu::WgpuSetupCreateNew::without_display_handle();
        apply(&mut setup, mode);
        assert_eq!(setup.instance_descriptor.flags, default.instance_descriptor.flags);
    }
}

#[test]
fn fallback_modes_leave_out_the_crashing_backends() {
    let mut dx = egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    apply(&mut dx, Mode::Dx12);
    let expected = if cfg!(all(windows, not(target_arch = "x86"))) { Backends::from_env().unwrap_or(Backends::DX12) } else { Backends::DX12 };
    assert_eq!(dx.instance_descriptor.backends, expected);
    let mut soft = egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    apply(&mut soft, Mode::Software);
    if cfg!(windows) {
        assert!(!soft.instance_descriptor.backends.intersects(Backends::GL | Backends::VULKAN));
    }
    let mut low = egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    apply(&mut low, Mode::LowPower);
    assert_eq!(low.power_preference, wgpu::PowerPreference::LowPower);
    assert!(low.native_adapter_selector.is_none());
    if !cfg!(windows) {
        let before = egui_wgpu::WgpuSetupCreateNew::without_display_handle();
        let mut after = egui_wgpu::WgpuSetupCreateNew::without_display_handle();
        apply(&mut after, Mode::Default);
        assert_eq!(before.instance_descriptor.backends, after.instance_descriptor.backends);
    }
}

#[test]
fn fallback_modes_that_can_run_dx12_choose_the_shader_compiler_too() {
    if std::env::var_os("WGPU_DX12_COMPILER").is_some() {
        eprintln!("SKIPPED: WGPU_DX12_COMPILER is set");
        return;
    }
    for mode in [Mode::Dx12, Mode::Software] {
        let mut setup = egui_wgpu::WgpuSetupCreateNew::without_display_handle();
        apply(&mut setup, mode);
        let compiler = &setup.instance_descriptor.backend_options.dx12.shader_compiler;
        assert!(matches!(compiler, wgpu::Dx12Compiler::Fxc), "{mode:?} keeps {compiler:?}");
    }
}

const W: u64 = 15;
const NOW: u64 = 1_000_000;
const ME: u32 = 7;

fn saved(mode: Mode, failures: u32) -> Option<Saved> {
    Some(Saved { mode, failures })
}

fn dead(mode: Mode) -> Attempt {
    Attempt { pid: 1, mode, started: NOW - 100 }
}

fn mode_after(s: Option<Saved>, attempts: &[Attempt], ladder: &[Mode]) -> (Mode, u32, bool) {
    let d = decide(s, attempts, NOW, ME, W, ladder);
    (d.saved.mode, d.saved.failures, d.moved_on)
}

#[test]
fn two_failed_starts_in_a_row_move_on_to_the_next_mode_and_keep_it() {
    // first launch
    assert_eq!(mode_after(None, &[], WINDOWS), (Mode::Default, 0, false));
    // one start died: counted, but the same mode is tried again
    assert_eq!(mode_after(None, &[dead(Mode::Default)], WINDOWS), (Mode::Default, 1, false));
    // the second in a row moves on: DX12, then software
    assert_eq!(mode_after(saved(Mode::Default, 1), &[dead(Mode::Default)], WINDOWS), (Mode::Dx12, 0, true));
    assert_eq!(mode_after(saved(Mode::Dx12, 1), &[dead(Mode::Dx12)], WINDOWS), (Mode::OpenGl, 0, true));
    assert_eq!(mode_after(saved(Mode::OpenGl, 1), &[dead(Mode::OpenGl)], WINDOWS), (Mode::Software, 0, true));
    // on Linux the integrated GPU comes before software
    assert_eq!(mode_after(saved(Mode::Default, 1), &[dead(Mode::Default)], LINUX), (Mode::LowPower, 0, true));
    assert_eq!(mode_after(saved(Mode::LowPower, 1), &[dead(Mode::LowPower)], LINUX), (Mode::Software, 0, true));
    // two dead instances found at once count as two
    assert_eq!(mode_after(None, &[dead(Mode::Default), dead(Mode::Default)], WINDOWS), (Mode::Dx12, 0, true));
    // a saved mode is kept
    assert_eq!(mode_after(saved(Mode::Dx12, 0), &[], WINDOWS), (Mode::Dx12, 0, false));
    assert_eq!(mode_after(saved(Mode::Default, 1), &[], WINDOWS), (Mode::Default, 1, false));
    // nothing left to try: stay
    assert_eq!(mode_after(saved(Mode::Software, 1), &[dead(Mode::Software)], WINDOWS), (Mode::Software, 0, false));
    assert_eq!(mode_after(saved(Mode::Default, 5), &[dead(Mode::Default)], MACOS), (Mode::Default, 0, false));
    // a mode this platform has not: start over
    assert_eq!(mode_after(saved(Mode::Dx12, 1), &[dead(Mode::Dx12)], LINUX), (Mode::Default, 0, false));
    assert_eq!(mode_after(saved(Mode::Software, 0), &[], MACOS), (Mode::Default, 0, false));
    assert_eq!(mode_after(None, &[], &[]), (Mode::Default, 0, false));
    // a hostile count doesn't overflow
    assert_eq!(mode_after(saved(Mode::Default, u32::MAX), &[dead(Mode::Default)], WINDOWS), (Mode::Dx12, 0, true));
}

#[test]
fn only_starts_that_died_soon_after_launch_in_the_current_mode_count() {
    let starting = Attempt { pid: 2, mode: Mode::Default, started: NOW - 3 };
    let just_now = Attempt { pid: 3, mode: Mode::Default, started: NOW };
    let future = Attempt { pid: 4, mode: Mode::Default, started: NOW + 3600 };
    let older_mode = dead(Mode::Dx12);
    let mine = Attempt { pid: ME, mode: Mode::Default, started: NOW - 1 };
    let d = decide(saved(Mode::Default, 0), &[starting, just_now, future, older_mode, mine], NOW, ME, W, WINDOWS);
    // another instance still starting is left alone; one from the future is dropped; a
    // failure in another mode is history; our own process id can only be a dead process
    assert_eq!(d.delete, [false, false, true, true, true]);
    assert_eq!((d.saved, d.moved_on), (Saved { mode: Mode::Default, failures: 1 }, false));
    // the clock a little behind another instance's: still starting
    let ahead = Attempt { pid: 5, mode: Mode::Default, started: NOW + 2 };
    assert_eq!(decide(None, &[ahead], NOW, ME, W, WINDOWS).delete, [false]);
}

#[test]
fn the_files_round_trip_and_reject_anything_else() {
    for mode in LADDER {
        for failures in [0, 1, 2, u32::MAX] {
            assert_eq!(parse_state(&state_json(Saved { mode: *mode, failures })), saved(*mode, failures));
        }
        assert_eq!(parse_attempt("12-0.json", &attempt_json(*mode, NOW)), Some(Attempt { pid: 12, mode: *mode, started: NOW }));
    }
    // without a count (an earlier build of this change wrote `pending`): none
    assert_eq!(parse_state(r#"{"mode":"default","pending":true}"#), saved(Mode::Default, 0));
    for bad in [
        "",
        "{",
        "null",
        "[]",
        r#"{"mode":"vulkan","failures":1}"#,
        r#"{"failures":1}"#,
        r#"{"mode":1,"failures":1}"#,
        r#"{"mode":"dx12","failures":"one"}"#,
        r#"{"mode":"dx12","failures":-1}"#,
        r#"{"mode":"dx12","failures":4294967296}"#,
    ] {
        assert_eq!(parse_state(bad), None, "{bad}");
    }
    let good = attempt_json(Mode::Default, NOW);
    for (name, text) in [
        ("12-0.json", "{"),
        ("12-0.json", r#"{"mode":"default"}"#),
        ("12-0.json", r#"{"mode":"default","started":-5}"#),
        ("x-0.json", good.as_str()),
        ("12.json", good.as_str()),
        ("-0.json", good.as_str()),
        ("99999999999-0.json", good.as_str()),
        ("12-0.txt", good.as_str()),
    ] {
        assert_eq!(parse_attempt(name, text), None, "{name} {text}");
    }
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("craft-graphics-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn state_of(dir: &Path) -> Option<Saved> {
    read_small(&dir.join(STATE_FILE)).and_then(|t| parse_state(&t))
}

fn attempt_files(dir: &Path) -> usize {
    std::fs::read_dir(dir.join(ATTEMPTS_DIR)).map_or(0, |d| d.filter_map(Result::ok).count())
}

/// A launch as another process (`pid`) at `now`.
fn launch(dir: &Path, pid: u32, now: u64) -> Start {
    Start::begin_at(Some(dir), false, None, now, pid, "test")
}

#[test]
fn a_start_that_paints_keeps_its_mode_and_clears_its_attempt() {
    let dir = temp_dir("paint");
    let start = launch(&dir, 10, NOW);
    assert_eq!(start.mode(), Mode::Default);
    assert!(!start.degraded());
    assert_eq!(state_of(&dir), saved(Mode::Default, 0));
    assert_eq!(attempt_files(&dir), 1);
    start.confirm();
    assert_eq!(attempt_files(&dir), 0);
    // a window closed before it painted is no failure either
    let start = launch(&dir, 11, NOW + 60);
    start.finish();
    assert_eq!(attempt_files(&dir), 0);
    assert_eq!(launch(&dir, 12, NOW + 120).mode(), Mode::Default);
    assert_eq!(state_of(&dir), saved(Mode::Default, 0));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The real file system with every folder flush failing.
struct NoDirSync;

impl craft_atomic::AtomicFs for NoDirSync {
    fn create_new(&self, path: &Path, permissions: craft_atomic::NewFilePermissions) -> io::Result<File> {
        craft_atomic::RealFs.create_new(path, permissions)
    }
    fn sync(&self, file: &File) -> io::Result<()> {
        craft_atomic::RealFs.sync(file)
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        craft_atomic::RealFs.rename(from, to)
    }
    fn hard_link(&self, from: &Path, to: &Path) -> io::Result<()> {
        craft_atomic::RealFs.hard_link(from, to)
    }
    fn remove(&self, path: &Path) -> io::Result<()> {
        craft_atomic::RealFs.remove(path)
    }
    fn sync_dir(&self, _: &Path) -> io::Result<()> {
        Err(io::Error::other("folder flush failed"))
    }
    fn set_permissions(&self, file: &File, perms: std::fs::Permissions) -> io::Result<()> {
        craft_atomic::RealFs.set_permissions(file, perms)
    }
    #[cfg(unix)]
    fn set_group(&self, file: &File, gid: u32) -> io::Result<()> {
        craft_atomic::RealFs.set_group(file, gid)
    }
}

/// An attempt that is on disk but reported as unwritten is never removed, and a later launch counts
/// it as a dead start.
#[test]
fn a_file_in_a_folder_that_cannot_be_flushed_is_written() {
    let dir = temp_dir("unflushed");
    let path = dir.join(STATE_FILE);
    // The one mode that every system reads back.
    write_atomic_with(&NoDirSync, &path, &state_json(Saved { mode: Mode::Default, failures: 1 })).unwrap();
    assert_eq!(state_of(&dir), saved(Mode::Default, 1));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn two_dead_starts_move_on_and_a_painted_one_resets_the_count() {
    let dir = temp_dir("dead");
    let second = LADDER.get(1).copied().unwrap_or(Mode::Default);
    // dies without painting
    let _ = launch(&dir, 20, NOW);
    // the next launch counts it, tries the same mode again and dies too
    let again = launch(&dir, 21, NOW + 60);
    assert_eq!(again.mode(), Mode::Default);
    assert_eq!(state_of(&dir), saved(Mode::Default, 1));
    // two in a row: the next mode, kept
    let moved = launch(&dir, 22, NOW + 120);
    assert_eq!(moved.mode(), second);
    assert_eq!(moved.degraded(), second != Mode::Default);
    moved.confirm();
    assert_eq!(launch(&dir, 23, NOW + 180).mode(), second);
    // one failure, then a start that paints: the count starts over
    let _ = std::fs::remove_dir_all(&dir);
    let _ = launch(&dir, 30, NOW);
    let painted = launch(&dir, 31, NOW + 60);
    painted.confirm();
    assert_eq!(state_of(&dir), saved(Mode::Default, 0));
    let _ = launch(&dir, 32, NOW + 120);
    assert_eq!(launch(&dir, 33, NOW + 180).mode(), Mode::Default);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn concurrent_launches_neither_count_nor_disturb_each_other() {
    let dir = temp_dir("race");
    // two instances start within the same seconds; neither has painted yet
    let a = launch(&dir, 40, NOW);
    let b = launch(&dir, 41, NOW + 1);
    let c = launch(&dir, 42, NOW + 2);
    assert_eq!((a.mode(), b.mode(), c.mode()), (Mode::Default, Mode::Default, Mode::Default));
    assert_eq!(state_of(&dir), saved(Mode::Default, 0));
    assert_eq!(attempt_files(&dir), 3, "each instance has its own attempt file");
    b.confirm();
    a.confirm();
    c.confirm();
    assert_eq!(attempt_files(&dir), 0);
    assert_eq!(launch(&dir, 43, NOW + 60).mode(), Mode::Default);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn corrupt_huge_or_foreign_files_start_with_the_default() {
    let dir = temp_dir("corrupt");
    let _ = std::fs::create_dir_all(dir.join(ATTEMPTS_DIR));
    let huge = format!(r#"{{"mode":"software","failures":1,"pad":"{}"}}"#, "x".repeat(10_000));
    for text in ["garbage", huge.as_str()] {
        let _ = std::fs::write(dir.join(STATE_FILE), text);
        let _ = std::fs::write(dir.join(ATTEMPTS_DIR).join("50-0.json"), text);
        let _ = std::fs::write(dir.join(ATTEMPTS_DIR).join("notes.txt"), text);
        let start = launch(&dir, 51, NOW);
        assert_eq!(start.mode(), Mode::Default);
        // replaced with a well-formed state; the unreadable attempt is gone, other files stay
        assert_eq!(state_of(&dir), saved(Mode::Default, 0));
        assert!(!dir.join(ATTEMPTS_DIR).join("50-0.json").exists());
        assert!(dir.join(ATTEMPTS_DIR).join("notes.txt").exists());
        start.finish();
    }
    // a data folder that is a file: nothing can be written, the default still starts
    let file = dir.join("not-a-folder");
    let _ = std::fs::write(&file, "x");
    let mut start = Start::begin_at(Some(&file), false, None, NOW, 52, "test");
    assert_eq!(start.mode(), Mode::Default);
    start.confirm();
    let _ = start.step_down("test failure");
    assert!(start.reset_to_default().is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn many_attempt_files_are_bounded_per_launch() {
    let dir = temp_dir("many");
    let attempts = dir.join(ATTEMPTS_DIR);
    let _ = std::fs::create_dir_all(&attempts);
    let n = MAX_ATTEMPTS + 10;
    for pid in 0..n {
        let _ = std::fs::write(attempts.join(format!("{}-0.json", pid + 1000)), attempt_json(Mode::Default, NOW + 1));
    }
    // all of them belong to instances still starting: none is counted or removed
    let start = launch(&dir, 60, NOW);
    assert_eq!(start.mode(), Mode::Default);
    assert_eq!(attempt_files(&dir), n + 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn graphics_flag_picks_the_mode_and_default_undoes_a_fallback() {
    let dir = temp_dir("forced");
    let last = LADDER.last().copied().unwrap_or(Mode::Default);
    let _ = write_atomic(&dir.join(STATE_FILE), &state_json(Saved { mode: last, failures: 1 }));
    launch(&dir, 70, NOW).confirm();
    // `--graphics default`
    let start = Start::begin_at(Some(&dir), false, Some(Mode::Default), NOW + 60, 71, "test");
    assert_eq!(start.mode(), Mode::Default);
    assert_eq!(state_of(&dir), saved(Mode::Default, 0));
    start.confirm();
    assert_eq!(launch(&dir, 72, NOW + 120).mode(), Mode::Default);
    // `--graphics <the last mode>` is kept for the next launches
    Start::begin_at(Some(&dir), false, Some(last), NOW + 180, 73, "test").confirm();
    assert_eq!(launch(&dir, 74, NOW + 240).mode(), last);
    // a mode this platform has not starts with the first one
    if !LADDER.contains(&Mode::Dx12) {
        assert_eq!(Start::begin_at(Some(&dir), false, Some(Mode::Dx12), NOW + 300, 75, "test").mode(), Mode::Default);
        assert_eq!(Mode::parse("dx12"), None);
    }
    assert_eq!(Mode::parse(last.name()), Some(last));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reset_to_default_wins_over_a_later_confirm() {
    let dir = temp_dir("reset");
    let last = LADDER.last().copied().unwrap_or(Mode::Default);
    let _ = write_atomic(&dir.join(STATE_FILE), &state_json(Saved { mode: last, failures: 0 }));
    let start = launch(&dir, 80, NOW);
    assert_eq!(start.mode(), last);
    // The notice holds the reset handle separately from the start.
    assert_eq!((start.resetter())(), Ok(()));
    assert_eq!(state_of(&dir), saved(Mode::Default, 0));
    start.confirm();
    assert_eq!(state_of(&dir), saved(Mode::Default, 0));
    assert_eq!(launch(&dir, 81, NOW + 60).mode(), Mode::Default);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_explicit_backend_leaves_the_data_folder_alone() {
    let dir = temp_dir("explicit");
    let last = LADDER.last().copied().unwrap_or(Mode::Default);
    let _ = write_atomic(&dir.join(STATE_FILE), &state_json(Saved { mode: last, failures: 1 }));
    let mut start = Start::begin_at(Some(&dir), true, None, NOW, 90, "test");
    assert_eq!(start.mode(), Mode::Default);
    start.confirm();
    let changed = start.step_down("test failure");
    if cfg!(all(windows, not(target_arch = "x86"))) {
        assert!(!changed, "a failed explicit backend must not fall through to another API");
    }
    assert_eq!(start.reset_to_default(), Ok(()));
    assert_eq!(state_of(&dir), saved(last, 1));
    assert_eq!(attempt_files(&dir), 0);
    // with --graphics too, that mode starts, still without touching the folder
    let last = LADDER.last().copied().unwrap_or(Mode::Default);
    assert_eq!(Start::begin_at(Some(&dir), true, Some(last), NOW, 91, "test").mode(), last);
    assert_eq!(state_of(&dir), saved(last, 1));
    // no data folder: nothing is written, the default still starts
    assert_eq!(Start::begin_at(None, false, None, NOW, 92, "test").mode(), Mode::Default);
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(all(windows, not(target_arch = "x86")))]
#[test]
fn step_down_without_a_child_context_skips_untested_opengl() {
    let mut start = Start::begin_at(None, false, Some(Mode::Dx12), NOW, ME, "test");
    assert!(start.step_down("window creation failed"));
    assert_eq!(start.mode(), Mode::Software);
    assert_eq!(start.failed().iter().map(|(mode, _)| *mode).collect::<Vec<_>>(), [Mode::Dx12, Mode::OpenGl]);
}

#[test]
fn step_down_walks_the_ladder_and_saves_each_mode_at_once() {
    let dir = temp_dir("step");
    let mut start = launch(&dir, ME, NOW);
    // Without probe::choose, only modes safe to try in the window process are eligible.
    let available = LADDER.iter().filter(|mode| **mode != Mode::OpenGl);
    for expected in available.skip(1) {
        assert!(start.step_down("test failure"));
        assert_eq!(start.mode(), *expected);
        assert_eq!(state_of(&dir), saved(*expected, 0));
        assert_eq!(attempt_files(&dir), 1, "one attempt file per process");
    }
    assert!(!start.step_down("test failure"), "nothing after the last mode");
    start.finish();
    assert_eq!(attempt_files(&dir), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_software_selector_only_picks_a_software_adapter() {
    if wgpu::Instance::enabled_backend_features().is_empty() {
        eprintln!("SKIPPED: no graphics backend is compiled in");
        return;
    }
    // only the backends software mode uses: no driver this test loads is one the app avoids
    let backends = if cfg!(windows) { Backends::DX12 } else { Backends::VULKAN | Backends::GL };
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor { backends, ..wgpu::InstanceDescriptor::new_without_display_handle() });
    let adapters = pollster::block_on(instance.enumerate_adapters(backends));
    match software_adapter(&adapters, None) {
        Ok(adapter) => assert!(software_rasterizer(&adapter.get_info()).is_some()),
        Err(why) => {
            assert!(adapters.iter().all(|a| software_rasterizer(&a.get_info()).is_none()), "{why}");
        }
    }
    assert!(software_adapter(&[], None).is_err());
}

#[test]
fn a_saved_fallback_that_fails_goes_back_to_the_default_and_saves_it() {
    let dir = temp_dir("back-up");
    let last = LADDER.last().copied().unwrap_or(Mode::Default);
    let _ = write_atomic(&dir.join(STATE_FILE), &state_json(Saved { mode: last, failures: 0 }));
    let mut start = launch(&dir, ME, NOW);
    assert_eq!(start.mode(), last);
    if LADDER.len() > 1 {
        assert!(start.step_down("no software graphics adapter (WARP, lavapipe, llvmpipe) among 3 adapters"));
        assert_eq!(start.mode(), Mode::Default, "back up to the default, not the end of the start");
        assert_eq!(state_of(&dir), saved(Mode::Default, 0));
        assert_eq!(start.failed().len(), 1);
    }
    // every other mode fails too: the start ends, with each failure kept for the message
    while start.step_down("still failing") {}
    assert_eq!(start.failed().len(), LADDER.len());
    start.finish();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn software_rasterizers_are_detected() {
    let mut info = wgpu::AdapterInfo::new(wgpu::DeviceType::Cpu, wgpu::Backend::Vulkan);
    info.device_type = wgpu::DeviceType::Cpu;
    assert!(software_rasterizer(&info).is_some());
    info.device_type = wgpu::DeviceType::Other;
    for name in ["LLVMpipe", "SwiftShader", "SoftPipe"] {
        info.name = name.into();
        assert!(software_rasterizer(&info).is_some());
    }
    for kind in [wgpu::DeviceType::DiscreteGpu, wgpu::DeviceType::IntegratedGpu] {
        info.name = "hardware".into();
        info.device_type = kind;
        assert!(software_rasterizer(&info).is_none());
    }
}

/// The pre-spawn hook runs just before a relaunch is spawned, and not at all when no relaunch follows (every mode has
/// failed), so what the app releases in it is released only for a process that takes it over.
#[test]
fn the_pre_spawn_hook_runs_before_a_relaunch_and_only_then() {
    let dir = temp_dir("relaunch-hook");
    let mut start = launch(&dir, ME, NOW);
    let order = std::cell::RefCell::new(Vec::new());
    let fail = || Err(std::io::Error::other("no spawn in a test"));
    let relaunched = start.relaunch_with(
        "panic",
        || order.borrow_mut().push("hook"),
        |_, _| {
            order.borrow_mut().push("spawn");
            fail()
        },
    );
    assert_eq!(relaunched, None, "a spawn that fails relaunches nothing");
    let expected: &[&str] = if LADDER.len() > 1 { &["hook", "spawn"] } else { &[] };
    assert_eq!(*order.borrow(), expected, "the hook runs just before the spawn when a next mode is left");

    order.borrow_mut().clear();
    while start.step_down("test failure") {}
    let _ = start.relaunch_with(
        "panic",
        || order.borrow_mut().push("hook"),
        |_, _| {
            order.borrow_mut().push("spawn");
            fail()
        },
    );
    assert!(order.borrow().is_empty(), "with every mode failed nothing is spawned and the hook does not run");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_relaunch_keeps_the_arguments_with_the_next_mode() {
    let args = |v: &[&str]| v.iter().copied().map(std::ffi::OsString::from).collect::<Vec<_>>();
    let mode = Mode::LowPower;
    assert_eq!(relaunch_args(args(&["--demo"]), mode), args(&["--demo", "--graphics", "low-power"]));
    assert_eq!(relaunch_args(args(&["--graphics", "default", "file"]), mode), args(&["file", "--graphics", "low-power"]));
    assert_eq!(relaunch_args(args(&["x", "--graphics"]), mode), args(&["x", "--graphics", "low-power"]));
    assert_eq!(
        relaunch_args(args(&["--graphics", "default", "--", "--graphics", "file"]), mode),
        args(&["--graphics", "low-power", "--", "--graphics", "file"])
    );
}
