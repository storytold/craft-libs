//! The graphics start-up ladder of an app on eframe's wgpu backend: the modes it can start in, the saved state that
//! steps down a mode after dead starts, and the settings each mode applies to the wgpu setup.

use std::ffi::OsString;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use egui_wgpu::wgpu;

pub mod probe;
#[cfg(any(test, all(windows, not(target_arch = "x86"))))]
mod windows;

/// One graphics start-up configuration.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// The platform's first choice.
    Default,
    /// DirectX 12 only.
    Dx12,
    /// Hardware OpenGL, tested separately from DirectX to isolate driver crashes.
    #[cfg(any(test, all(windows, not(target_arch = "x86"))))]
    OpenGl,
    /// The low-power GPU.
    LowPower,
    /// A software rasterizer.
    Software,
}

impl Mode {
    /// The mode's name in the saved state and on the command line.
    pub fn name(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Dx12 => "dx12",
            #[cfg(any(test, all(windows, not(target_arch = "x86"))))]
            Self::OpenGl => "opengl",
            Self::LowPower => "low-power",
            Self::Software => "software",
        }
    }

    /// The mode called `name`; `None` for a name that is no mode or is not on this platform's [`LADDER`].
    pub fn parse(name: &str) -> Option<Mode> {
        LADDER.iter().copied().find(|mode| mode.name() == name)
    }
}

/// The modes this platform steps through, from the first choice down.
#[cfg(all(windows, not(target_arch = "x86")))]
pub const LADDER: &[Mode] = &[Mode::Default, Mode::Dx12, Mode::OpenGl, Mode::Software];
/// Keep the 32-bit GL default: DX12 pipeline creation fails there.
#[cfg(all(windows, target_arch = "x86"))]
pub const LADDER: &[Mode] = &[Mode::Default, Mode::Dx12, Mode::Software];
/// The modes this platform steps through, from the first choice down.
#[cfg(target_os = "macos")]
pub const LADDER: &[Mode] = &[Mode::Default];
/// The modes this platform steps through, from the first choice down.
#[cfg(not(any(windows, target_os = "macos")))]
pub const LADDER: &[Mode] = &[Mode::Default, Mode::LowPower, Mode::Software];

/// Apply the same policy to the test child and the window. On 64-bit Windows
/// only the final automatic mode may use a software adapter.
pub fn apply(setup: &mut egui_wgpu::WgpuSetupCreateNew, mode: Mode) {
    if mode != Mode::Default {
        crate::device::configure_indirect_validation(setup);
        #[cfg(target_os = "linux")]
        crate::device::keep_within_adapter(setup);
    }
    match mode {
        #[cfg(all(windows, not(target_arch = "x86")))]
        Mode::Default | Mode::Dx12 | Mode::OpenGl => windows::configure(setup, mode, wgpu::Backends::from_env()),
        #[cfg(not(all(windows, not(target_arch = "x86"))))]
        Mode::Default => crate::device::configure(setup),
        #[cfg(all(test, not(all(windows, not(target_arch = "x86")))))]
        Mode::OpenGl => windows::configure(setup, mode, None),
        #[cfg(not(all(windows, not(target_arch = "x86"))))]
        Mode::Dx12 => {
            crate::device::configure_dx12_compiler(setup);
            setup.instance_descriptor.backends = wgpu::Backends::DX12;
        }
        Mode::LowPower => {
            setup.power_preference = wgpu::PowerPreference::LowPower;
            setup.native_adapter_selector = None;
        }
        Mode::Software => {
            crate::device::configure_dx12_compiler(setup);
            setup.instance_descriptor.backends = if cfg!(windows) { wgpu::Backends::DX12 } else { wgpu::Backends::VULKAN | wgpu::Backends::GL };
            setup.native_adapter_selector = Some(Arc::new(software_adapter));
        }
    }
}

/// The first of `adapters` that [`software_rasterizer`] accepts and that can draw to `surface`.
pub fn software_adapter(adapters: &[wgpu::Adapter], surface: Option<&wgpu::Surface<'_>>) -> Result<wgpu::Adapter, String> {
    adapters
        .iter()
        .find(|adapter| software_rasterizer(&adapter.get_info()).is_some() && surface.is_none_or(|s| adapter.is_surface_supported(s)))
        .cloned()
        .ok_or_else(|| "no software graphics adapter available".to_string())
}

/// The description `software rasterizer (<name>, <type>)` when `info` is a CPU adapter (`DeviceType::Cpu`, or a name
/// containing `llvmpipe`, `swiftshader` or `softpipe` in any case), else `None`.
pub fn software_rasterizer(info: &wgpu::AdapterInfo) -> Option<String> {
    let name = info.name.to_lowercase();
    (info.device_type == wgpu::DeviceType::Cpu || ["llvmpipe", "swiftshader", "softpipe"].iter().any(|needle| name.contains(needle)))
        .then(|| format!("software rasterizer ({}, {:?})", info.name, info.device_type))
}

/// The saved graphics state in the data folder: `{"mode": "<mode>", "failures": <n>}`.
pub const STATE_FILE: &str = "graphics-start.json";
/// The folder in the data folder with one attempt file per start that has not painted yet.
pub const ATTEMPTS_DIR: &str = "graphics-start";
/// How long after launch a start that has not painted may die and still count as failed. A
/// driver crash in instance or device creation happens within a second or two.
pub const DEATH_WINDOW: Duration = Duration::from_secs(15);
/// Failed starts in a row, in the same mode, that move on to the next mode.
pub const FAILURES_TO_MOVE_ON: u32 = 2;
/// Attempt files looked at per launch; anything beyond is left for a later launch.
pub(crate) const MAX_ATTEMPTS: usize = 64;
/// The state and attempt files are a few bytes; anything longer is not ours.
pub(crate) const MAX_FILE: u64 = 4096;

/// The mode after `mode` in `ladder`, if any.
fn next_in(ladder: &[Mode], mode: Mode) -> Option<Mode> {
    let i = ladder.iter().position(|m| *m == mode)?;
    ladder.get(i.checked_add(1)?).copied()
}

/// The mode to try after `current` failed, given the modes this process already `tried`: the
/// next one down `ladder` not tried yet, else the first untried one from the top, else none.
fn next_untried(ladder: &[Mode], current: Mode, tried: &[Mode]) -> Option<Mode> {
    let after = ladder.iter().position(|m| *m == current).map_or(0, |i| i.saturating_add(1));
    ladder.iter().skip(after).chain(ladder.iter().take(after)).copied().find(|m| *m != current && !tried.contains(m))
}

/// [`STATE_FILE`]: the mode to start with and the failed starts in a row in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Saved {
    pub(crate) mode: Mode,
    pub(crate) failures: u32,
}

/// An attempt file left by a start: its process id (from the file name), mode and launch time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Attempt {
    pub(crate) pid: u32,
    pub(crate) mode: Mode,
    /// Seconds since the Unix epoch.
    pub(crate) started: u64,
}

/// What a launch makes of the saved state and the attempt files it found.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Decision {
    /// The state to start with and save.
    pub(crate) saved: Saved,
    /// Moved on to the next mode because the last starts failed.
    pub(crate) moved_on: bool,
    /// Per attempt: done with (counted, or not ours to count), delete it.
    pub(crate) delete: Vec<bool>,
}

/// This launch's mode from the saved state and the attempts other starts left. `now` is in Unix
/// seconds, `pid` is this process (an attempt with our process id is a dead process whose id was
/// reused), `window` is [`DEATH_WINDOW`] in seconds.
pub(crate) fn decide(saved: Option<Saved>, attempts: &[Attempt], now: u64, pid: u32, window: u64, ladder: &[Mode]) -> Decision {
    let first = ladder.first().copied().unwrap_or(Mode::Default);
    // Nothing saved, or a mode this platform does not use (a data folder copied from another OS).
    let saved = saved.filter(|s| ladder.contains(&s.mode)).unwrap_or(Saved { mode: first, failures: 0 });
    let mut failures = saved.failures;
    let mut delete = Vec::with_capacity(attempts.len());
    for a in attempts {
        if a.started > now.saturating_add(window) {
            // From the future (a clock that jumped back): unknown, and not worth keeping.
            delete.push(true);
            continue;
        }
        let dead = a.pid == pid || now.saturating_sub(a.started) >= window;
        // A younger attempt is another instance starting right now: leave it to that instance.
        delete.push(dead);
        // Only failures of the mode we would start in count; older ones are history.
        if dead && a.mode == saved.mode {
            failures = failures.saturating_add(1);
        }
    }
    if failures >= FAILURES_TO_MOVE_ON {
        return match next_in(ladder, saved.mode) {
            Some(next) => Decision { saved: Saved { mode: next, failures: 0 }, moved_on: true, delete },
            // Nothing left to try: the last mode is still the best chance.
            None => Decision { saved: Saved { mode: saved.mode, failures: 0 }, moved_on: false, delete },
        };
    }
    Decision { saved: Saved { mode: saved.mode, failures }, moved_on: false, delete }
}

pub(crate) fn read_small(path: &Path) -> Option<String> {
    let mut text = String::new();
    std::fs::File::open(path).ok()?.take(MAX_FILE).read_to_string(&mut text).ok()?;
    Some(text)
}

/// [`Saved`] from its text; `None` for anything else. A missing failure count is none.
pub(crate) fn parse_state(text: &str) -> Option<Saved> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    let mode = Mode::parse(v.get("mode")?.as_str()?)?;
    let failures = match v.get("failures") {
        None => 0,
        Some(n) => u32::try_from(n.as_u64()?).ok()?,
    };
    Some(Saved { mode, failures })
}

pub(crate) fn state_json(s: Saved) -> String {
    serde_json::json!({ "mode": s.mode.name(), "failures": s.failures }).to_string()
}

/// An attempt from its file name (`<pid>-<n>.json`) and text; `None` for anything else.
pub(crate) fn parse_attempt(file_name: &str, text: &str) -> Option<Attempt> {
    let pid = file_name.strip_suffix(".json")?.split_once('-')?.0.parse().ok()?;
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    Some(Attempt { pid, mode: Mode::parse(v.get("mode")?.as_str()?)?, started: v.get("started")?.as_u64()? })
}

pub(crate) fn attempt_json(mode: Mode, started: u64) -> String {
    serde_json::json!({ "mode": mode.name(), "started": started }).to_string()
}

/// Create the parent directory and write `text` atomically to `path`. A file that is in place
/// counts as written, even when its folder could not be flushed.
pub(crate) fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    write_atomic_with(&craft_atomic::RealFs, path, text)
}

pub(crate) fn write_atomic_with(fs: &dyn craft_atomic::AtomicFs, path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    match craft_atomic::atomic_write_custom(fs, craft_atomic::RenameRetry::platform(), path, text.as_bytes()) {
        Err(e) if craft_atomic::written_but_not_flushed(&e) => {
            log::warn!("{e}");
            Ok(())
        }
        written => written,
    }
}

fn remove_quietly(path: &Path) {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => log::warn!("can't remove {}: {e}", path.display()),
        _ => {}
    }
}

/// The attempt files in `dir` (at most [`MAX_ATTEMPTS`]): path and contents, `None` when unreadable.
fn list_attempts(dir: &Path) -> Vec<(PathBuf, Option<Attempt>)> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    entries
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            name.ends_with(".json").then(|| {
                let path = e.path();
                let attempt = read_small(&path).and_then(|text| parse_attempt(&name, &text));
                (path, attempt)
            })
        })
        .take(MAX_ATTEMPTS)
        .collect()
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Attempt numbers within this process, so each attempt file has its own name.
static NEXT_ATTEMPT: AtomicU32 = AtomicU32::new(0);

/// This launch's graphics mode and its files in the data folder.
#[derive(Debug)]
pub struct Start {
    /// A backend selected by the user must not change on a window creation error.
    explicit_backend: bool,
    /// Keep the launch profile for a later window-only failure after a successful probe.
    #[cfg(all(windows, not(target_arch = "x86")))]
    child_args: Option<Vec<OsString>>,
    /// A saved or requested GL candidate is unsafe to expose before the probe succeeds.
    #[cfg(all(windows, not(target_arch = "x86")))]
    gl_verified: bool,
    /// [`STATE_FILE`]; `None` without a data folder or with `WGPU_BACKEND` set.
    state: Option<PathBuf>,
    /// This start's attempt file (with `state`).
    attempt: Option<PathBuf>,
    /// Saved or requested mode. Use `mode()` for the window and its crash marker.
    candidate: Mode,
    version: &'static str,
    /// [`Self::reset_to_default`] was used: a later [`Self::confirm`] must not save this mode over it.
    reset: Arc<AtomicBool>,
    /// The modes this process tried that failed, in order, each with the error wgpu reported.
    failed: Vec<(Mode, String)>,
}

impl Start {
    /// Pick this launch's mode from the data folder and record the attempt. `forced`
    /// (`--graphics`) starts in that mode and saves it. `explicit_backend` (`WGPU_BACKEND` set)
    /// leaves the data folder alone and starts in `forced`, else [`Mode::Default`].
    pub fn begin(data_dir: Option<&Path>, forced: Option<Mode>, version: &'static str) -> Self {
        let explicit_backend = wgpu::Backends::from_env().is_some();
        let start = Self::begin_at(data_dir, explicit_backend, forced, unix_now(), std::process::id(), version);
        if let Some(path) = start.attempt.clone() {
            expire_later(path);
        }
        start
    }

    /// [`Self::begin`] at `now` (Unix seconds) as process `pid`, without the expiry timer.
    pub(crate) fn begin_at(data_dir: Option<&Path>, explicit_backend: bool, forced: Option<Mode>, now: u64, pid: u32, version: &'static str) -> Self {
        let first = LADDER.first().copied().unwrap_or(Mode::Default);
        let forced = forced.map(|m| if LADDER.contains(&m) { m } else { first });
        let reset = Arc::new(AtomicBool::new(false));
        let Some(dir) = data_dir.filter(|_| !explicit_backend) else {
            return Self {
                explicit_backend,
                #[cfg(all(windows, not(target_arch = "x86")))]
                child_args: None,
                #[cfg(all(windows, not(target_arch = "x86")))]
                gl_verified: false,
                state: None,
                attempt: None,
                candidate: forced.unwrap_or(Mode::Default),
                reset,
                failed: Vec::new(),
                version,
            };
        };
        let state = dir.join(STATE_FILE);
        let attempts_dir = dir.join(ATTEMPTS_DIR);
        let saved = read_small(&state).and_then(|t| parse_state(&t));
        let found = list_attempts(&attempts_dir);
        let known: Vec<Attempt> = found.iter().filter_map(|(_, a)| *a).collect();
        let decision = decide(saved, &known, now, pid, DEATH_WINDOW.as_secs(), LADDER);
        let mut to_delete = decision.delete.iter();
        for (path, attempt) in &found {
            // unreadable files in our folder are debris (a different version, a damaged disk)
            if attempt.is_none() || to_delete.next().copied().unwrap_or(false) {
                remove_quietly(path);
            }
        }
        let file = state.display();
        let next = match forced {
            Some(mode) => {
                log::info!("graphics mode {} chosen with --graphics", mode.name());
                Saved { mode, failures: 0 }
            }
            None => {
                if decision.moved_on {
                    let failed = saved.map_or(first, |s| s.mode).name();
                    log::warn!(
                        "the last {FAILURES_TO_MOVE_ON} starts with graphics mode {failed} died before their window painted; starting with {} (`--graphics default` or the notice in the window goes back)",
                        decision.saved.mode.name()
                    );
                } else if decision.saved.failures > 0 {
                    log::warn!("the last start with graphics mode {} died before its window painted", decision.saved.mode.name());
                } else if decision.saved.mode != Mode::Default {
                    log::info!("graphics mode {} after earlier failed starts ({file}; `--graphics default` goes back)", decision.saved.mode.name());
                }
                decision.saved
            }
        };
        if saved != Some(next)
            && let Err(e) = write_atomic(&state, &state_json(next))
        {
            log::warn!("can't write {file}: {e}");
        }
        let start = Self {
            explicit_backend,
            #[cfg(all(windows, not(target_arch = "x86")))]
            child_args: None,
            #[cfg(all(windows, not(target_arch = "x86")))]
            gl_verified: false,
            state: Some(state),
            attempt: None,
            candidate: next.mode,
            reset,
            failed: Vec::new(),
            version,
        };
        start.with_new_attempt(&attempts_dir, now, pid)
    }

    /// Record a new attempt file for the current mode.
    fn with_new_attempt(mut self, dir: &Path, now: u64, pid: u32) -> Self {
        let n = NEXT_ATTEMPT.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!("{pid}-{n}.json"));
        match write_atomic(&path, &attempt_json(self.mode(), now)) {
            Ok(()) => self.attempt = Some(path),
            Err(e) => log::warn!("can't write {}: {e}", path.display()),
        }
        self
    }

    /// The mode safe to apply to the window. Until [`probe::choose`] verifies a
    /// Windows GL candidate, callers that skip probing get software instead.
    pub fn mode(&self) -> Mode {
        #[cfg(all(windows, not(target_arch = "x86")))]
        if self.candidate == Mode::OpenGl && !self.gl_verified && !self.explicit_backend {
            return Mode::Software;
        }
        self.candidate
    }

    /// The modes this process tried that failed, each with its error ([`Self::step_down`]).
    pub fn failed(&self) -> &[(Mode, String)] {
        &self.failed
    }

    /// Keep `error` for `mode` among this process's failures, as a mode that failed its test
    /// start ([`probe`]) does.
    pub(super) fn add_failure(&mut self, mode: Mode, error: &str) {
        self.failed.push((mode, error.to_string()));
    }

    /// The data folder this start keeps its files in; `None` without one or with `WGPU_BACKEND`.
    pub(super) fn folder(&self) -> Option<&Path> {
        self.state.as_deref().and_then(Path::parent)
    }

    /// Running in a fallback mode, i.e. not the platform default.
    pub fn degraded(&self) -> bool {
        self.mode() != Mode::Default
    }

    /// Move on after the start-up error wgpu reported (`error`) to the next mode this process has
    /// not tried (`next_untried`); `false` when every mode has failed. The error is certain, so
    /// the next mode is saved at once.
    pub fn step_down(&mut self, error: &str) -> bool {
        self.step_down_with(
            error,
            #[cfg(all(windows, not(target_arch = "x86")))]
            probe::check_opengl,
        )
    }

    fn step_down_with(
        &mut self,
        error: &str,
        #[cfg(all(windows, not(target_arch = "x86")))] check_opengl: impl FnOnce(Option<&[OsString]>) -> Result<(), String>,
    ) -> bool {
        let current = self.mode();
        self.failed.push((current, error.to_string()));
        if cfg!(all(windows, not(target_arch = "x86"))) && self.explicit_backend {
            return false;
        }
        let tried: Vec<Mode> = self.failed.iter().map(|(m, _)| *m).collect();
        let Some(next) = next_untried(LADDER, current, &tried) else {
            return false;
        };
        // The headless probe can pass and the real surface still fail. Don't
        // load an untested OpenGL driver into the window process on retry.
        #[cfg(all(windows, not(target_arch = "x86")))]
        if next == Mode::OpenGl
            && let Err(reason) = check_opengl(self.child_args.as_deref())
        {
            self.add_failure(next, &reason);
            let Some(next) = next_untried(LADDER, next, &tried) else { return false };
            self.switch_to(next);
            return true;
        }
        log::warn!("graphics mode {} failed to start; trying {}", current.name(), next.name());
        self.switch_to(next);
        #[cfg(all(windows, not(target_arch = "x86")))]
        if next == Mode::OpenGl {
            probe::accept_retry(self);
        }
        true
    }

    /// Activate a mode after selection. Verifying a saved GL candidate changes
    /// the window's attempt from software to GL without clearing past failures.
    pub(super) fn switch_to(&mut self, next: Mode) {
        let changed = self.candidate != next;
        if !changed && self.mode() == next {
            return;
        }
        self.candidate = next;
        #[cfg(all(windows, not(target_arch = "x86")))]
        {
            self.gl_verified = next == Mode::OpenGl;
        }
        if let Some(state) = self.state.clone() {
            if changed {
                self.save(&state, Saved { mode: next, failures: 0 });
            }
            if let Some(old) = self.attempt.take() {
                remove_quietly(&old);
                if let Some(dir) = old.parent() {
                    let n = NEXT_ATTEMPT.fetch_add(1, Ordering::Relaxed);
                    let path = dir.join(format!("{}-{n}.json", std::process::id()));
                    let path = match write_atomic(&path, &attempt_json(self.mode(), unix_now())) {
                        Ok(()) => Some(path),
                        Err(e) => {
                            log::warn!("can't write {}: {e}", path.display());
                            None
                        }
                    };
                    if let Some(path) = &path {
                        expire_later(path.clone());
                    }
                    self.attempt = path;
                }
            }
        }
    }

    /// The window is up: keep this mode, and the failed starts in a row are over.
    pub fn confirm(&self) {
        self.finish();
        let Some(state) = &self.state else { return };
        if self.reset.load(Ordering::Relaxed) {
            return;
        }
        let ok = Saved { mode: self.mode(), failures: 0 };
        if read_small(state).and_then(|t| parse_state(&t)) != Some(ok) {
            self.save(state, ok);
        }
    }

    /// This start is over, whether it painted or not (the window closed, or every mode failed
    /// with an error that was reported): its attempt no longer means a crash.
    pub fn finish(&self) {
        if let Some(path) = &self.attempt {
            remove_quietly(path);
        }
        // Nor was it a hang.
        if let Some(dir) = self.folder() {
            probe::close_record(dir, self.mode());
        }
    }

    /// This start ends before any window, because no graphics mode passed its test start: its
    /// attempt is over, but the record of an earlier start that hung stays open, so the next
    /// launch still moves on from that mode instead of starting it untested.
    pub fn abandon(&self) {
        if let Some(path) = &self.attempt {
            remove_quietly(path);
        }
    }

    /// Start with the default mode next time (the notice's reset button). This process keeps
    /// its mode: the graphics device can't be swapped under a running window.
    pub fn reset_to_default(&self) -> Result<(), String> {
        reset_saved(self.state.as_deref(), &self.reset)
    }

    /// Returns a reusable handle for resetting the saved mode.
    pub fn resetter(&self) -> Arc<dyn Fn() -> Result<(), String> + Send + Sync> {
        let state = self.state.clone();
        let reset = Arc::clone(&self.reset);
        Arc::new(move || reset_saved(state.as_deref(), &reset))
    }

    /// Finishes this start and relaunches once in the next mode after a graphics panic. `before_spawn` runs just
    /// before the relaunch is spawned, and only then (the app releases what the next process takes over, such as a
    /// single-instance lease); with no relaunch it does not run.
    pub fn relaunch_once(&mut self, panic: &str, before_spawn: impl FnOnce()) -> Option<i32> {
        self.relaunch_with(panic, before_spawn, |exe, args| std::process::Command::new(exe).args(args).env("CRAFT_GRAPHICS_RELAUNCHED", "1").status())
    }

    /// [`relaunch_once`](Self::relaunch_once) with the spawn given: `spawn` runs the executable with the arguments.
    pub(crate) fn relaunch_with(
        &mut self,
        panic: &str,
        before_spawn: impl FnOnce(),
        spawn: impl FnOnce(PathBuf, Vec<OsString>) -> std::io::Result<std::process::ExitStatus>,
    ) -> Option<i32> {
        if !self.step_down(panic) || std::env::var_os("CRAFT_GRAPHICS_RELAUNCHED").is_some() {
            return None;
        }
        self.finish();
        let exe = std::env::var_os("APPIMAGE").map(PathBuf::from).map(Ok).unwrap_or_else(std::env::current_exe);
        match exe.and_then(|exe| {
            before_spawn();
            spawn(exe, relaunch_args(std::env::args_os().skip(1), self.mode()))
        }) {
            Ok(status) => Some(status.code().unwrap_or(1)),
            Err(e) => {
                log::warn!("can't relaunch graphics: {e}");
                None
            }
        }
    }

    fn save(&self, path: &Path, s: Saved) {
        if let Err(e) = write_atomic(path, &state_json(s)) {
            log::warn!("can't write {}: {e}", path.display());
        }
    }
}

/// Remove the attempt file at `path` [`DEATH_WINDOW`] from now: a start still alive then is not
/// counted as a failed one, painted or not.
fn expire_later(path: PathBuf) {
    let spawned = std::thread::Builder::new().name("graphics-start".into()).spawn(move || {
        let _ = std::panic::catch_unwind(move || {
            std::thread::sleep(DEATH_WINDOW);
            remove_quietly(&path);
        });
    });
    if let Err(e) = spawned {
        log::warn!("can't start the graphics start timer: {e}");
    }
}

fn reset_saved(state: Option<&Path>, reset: &AtomicBool) -> Result<(), String> {
    reset.store(true, Ordering::Relaxed);
    let Some(state) = state else { return Ok(()) };
    let first = LADDER.first().copied().unwrap_or(Mode::Default);
    write_atomic(state, &state_json(Saved { mode: first, failures: 0 })).map_err(|e| format!("can't write {}: {e}", state.display()))?;
    Ok(())
}

/// Reads this launch's graphics state.
pub fn begin(data_dir: Option<&Path>, forced: Option<Mode>, version: &'static str) -> Start {
    Start::begin(data_dir, forced, version)
}

/// Replaces the graphics argument while preserving arguments after the separator.
pub fn relaunch_args(args: impl IntoIterator<Item = OsString>, mode: Mode) -> Vec<OsString> {
    let mut out = Vec::new();
    let mut args = args.into_iter().peekable();
    while let Some(arg) = args.next() {
        if arg == "--" {
            out.extend([OsString::from("--graphics"), mode.name().into(), arg]);
            out.extend(args);
            return out;
        }
        if arg == "--graphics" {
            if args.peek().is_some_and(|a| a != "--") {
                args.next();
            }
        } else {
            out.push(arg);
        }
    }
    out.extend([OsString::from("--graphics"), mode.name().into()]);
    out
}

/// Whether an eframe error came from wgpu.
pub fn is_graphics_failure(error: &eframe::Error) -> bool {
    matches!(error, eframe::Error::Wgpu(_))
}

#[cfg(test)]
mod probe_tests;
