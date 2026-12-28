//! Connections through an installed command-line agent: Claude Code, Codex, OpenCode or
//! Antigravity.
//!
//! The person signs in to those programs with their own plan; the app never sees that login. A
//! turn runs the program once, non-interactively, with the app's tools attached over MCP
//! ([`crate::mcp_http`]) and its own built-in tools left out, and reads its JSON event stream as
//! hostile input: each line is bounded ([`MAX_LINE`]), and a line that is too long or not JSON is
//! passed over. The program keeps the conversation; the next turn resumes it by the session id it
//! reported.

use std::collections::HashMap;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel, sync_channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde_json::{Value, json};

use crate::{CliKind, Image, Status, Usage};

/// The longest line of a program's event stream that is read; a longer one is passed over whole.
pub const MAX_LINE: usize = 8 * 1024 * 1024;
/// The most lines of the event stream read ahead of the turn: the reader waits beyond that.
pub(crate) const QUEUED_LINES: usize = 64;
/// The most of a program's standard error kept for the failure line; the rest is read and dropped.
pub(crate) const MAX_STDERR: usize = 64 * 1024;
/// The most of a probe's output (`auth status`, `models`, `run --help`) kept.
const MAX_PROBE: usize = 1024 * 1024;
/// The most error text a turn keeps from the event stream.
const MAX_ERRORS: usize = 4 * 1024;

/// Find the program: the `PATH` the app was started with, then the folders installers use (an app
/// opened from the Finder gets a short `PATH`).
pub fn locate(kind: CliKind) -> Option<PathBuf> {
    let names = file_names(kind, cfg!(windows));
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    if let Some(home) = home() {
        for d in [".local/bin", ".opencode/bin", ".bun/bin", ".npm-global/bin", ".claude/local", ".cargo/bin", "bin"] {
            dirs.push(home.join(d));
        }
    }
    for d in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"] {
        dirs.push(PathBuf::from(d));
    }
    find_in(dirs, &names)
}

/// The file names the program may have. On Windows, npm and pnpm install a `.cmd` launcher and no
/// `.exe`. A batch launcher can't carry a line break in an argument, so it is taken only for
/// OpenCode and Codex, whose rules don't go in an argument (every request goes on standard input,
/// [`input`]); Claude Code takes its multi-line rules as an argument.
fn file_names(kind: CliKind, windows: bool) -> Vec<String> {
    let name = kind.program();
    if !windows {
        return vec![name.to_string()];
    }
    let mut names = vec![format!("{name}.exe")];
    if matches!(kind, CliKind::OpenCode | CliKind::Codex) {
        names.push(format!("{name}.cmd"));
    }
    names
}

/// The first of `names` in the first folder that has one, as Windows searches `PATH`: folder by
/// folder, an `.exe` before a `.cmd` in the same folder.
fn find_in(dirs: impl IntoIterator<Item = PathBuf>, names: &[String]) -> Option<PathBuf> {
    dirs.into_iter().find_map(|d| names.iter().map(|n| d.join(n)).find(|p| runnable(p)))
}

/// Whether `path` is a file that can be run: on Unix one with an execute bit, so a plain file of
/// that name earlier on `PATH` doesn't hide the program.
fn runnable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        path.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

/// The request as the program reads it: Codex has no flag for added instructions, so its first
/// turn carries the app's rules ahead of the prompt.
fn request(turn: &Turn<'_>) -> String {
    if turn.kind == CliKind::Codex && turn.session.is_none() { format!("{}\n\n---\n\n{}", turn.system, turn.prompt) } else { turn.prompt.to_string() }
}

/// End the program and what it started: a batch launcher runs the program as a process of its own,
/// and a program may run helpers. On Windows its process tree is ended; elsewhere its process
/// group, which it got of its own when it started ([`own_group`]), so nothing else is in it.
pub(crate) fn stop(child: &mut Child) {
    let _ = stop_and_wait(child);
}

/// [`stop`], returning the direct child's exit status from `wait()`. When the direct child has
/// already exited as an unreaped zombie on Unix, signaling its process group still terminates
/// remaining descendants while `wait()` preserves the child's original exit status.
pub(crate) fn stop_and_wait(child: &mut Child) -> Option<std::process::ExitStatus> {
    #[cfg(windows)]
    {
        let taskkill = std::env::var_os("SystemRoot")
            .map(|r| PathBuf::from(r).join("System32").join("taskkill.exe"))
            .unwrap_or_else(|| PathBuf::from("taskkill.exe"));
        let _ = hidden(&mut Command::new(taskkill))
            .args(["/T", "/F", "/PID"])
            .arg(child.id().to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .args(["-KILL", "--"])
            .arg(format!("-{}", child.id()))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
    child.wait().ok()
}

/// Start the program in a process group of its own on Unix, so [`stop`] ends what it started and
/// nothing else.
fn own_group(cmd: &mut Command) -> &mut Command {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        cmd.process_group(0);
    }
    cmd
}

/// Read `reader` to its end, keeping its first `max` bytes as text; whether more was dropped.
pub(crate) fn read_capped(mut reader: impl Read, max: usize) -> (String, bool) {
    let mut kept = Vec::new();
    let _ = reader.by_ref().take(max as u64).read_to_end(&mut kept);
    let dropped = std::io::copy(&mut reader, &mut std::io::sink()).unwrap_or(0) > 0;
    (String::from_utf8_lossy(&kept).into_owned(), dropped)
}

/// Keep a console program from opening a console window of its own: the app is a windowed app,
/// and on Windows every console program it starts would otherwise show one while it runs.
fn hidden(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from)
}

/// Whether the program is there and signed in. Runs it briefly, so call it off the UI thread.
pub fn status(kind: CliKind) -> Status {
    let Some(path) = locate(kind) else { return Status::Missing };
    let signed_in = match kind {
        CliKind::ClaudeCode => output(&path, &["auth", "status"]).map(|o| {
            serde_json::from_str::<Value>(&o).ok().and_then(|v| v.get("loggedIn").and_then(Value::as_bool)).unwrap_or(!o.contains("Not logged in"))
        }),
        CliKind::Codex => output(&path, &["login", "status"]).map(|o| !o.to_ascii_lowercase().contains("not logged in")),
        CliKind::OpenCode => output(&path, &["auth", "list"]).map(|o| o.lines().any(|l| l.contains("stored") || l.contains("environment"))),
        CliKind::Antigravity => asked(&path, &["login", "--status"]).map(|(ok, _, _)| ok),
    };
    match signed_in {
        Some(false) => Status::SignedOut(path),
        _ => Status::Ready(path),
    }
}

/// The models the program offers, when it can list them (OpenCode, Antigravity); `None` keeps the
/// preset's.
pub fn models(kind: CliKind) -> Option<Vec<String>> {
    match kind {
        CliKind::OpenCode => {
            let path = locate(kind)?;
            let (ok, out, cut) = asked(&path, &["models"])?;
            if !ok || cut {
                // A list cut short or a failed run is no list: the preset stays.
                return None;
            }
            let ids: Vec<String> = out.lines().map(str::trim).filter(|l| l.contains('/') && !l.contains(' ')).map(str::to_string).collect();
            if ids.is_empty() { None } else { Some(ids) }
        }
        CliKind::Antigravity => {
            let pairs = model_labels(kind)?;
            let ids: Vec<String> = pairs.into_iter().map(|(id, _)| id).collect();
            if ids.is_empty() { None } else { Some(ids) }
        }
        CliKind::ClaudeCode | CliKind::Codex => None,
    }
}

/// The `(base_model_id, human_label)` pairs `kind` offers when the program reports display names.
pub fn model_labels(kind: CliKind) -> Option<Vec<(String, String)>> {
    if kind != CliKind::Antigravity {
        return None;
    }
    let path = locate(kind)?;
    let (ok, out, cut) = asked(&path, &["models"])?;
    if !ok || cut {
        return None;
    }
    let pairs = parse_antigravity_models(&out);
    if pairs.is_empty() { None } else { Some(pairs) }
}

/// Split an Antigravity model slug into `(base_model, optional_effort)` when it carries a
/// thinking-level suffix (`-low`, `-medium`, `-high`, `-xhigh`).
pub fn split_antigravity_model(id: &str) -> (&str, Option<&str>) {
    let trimmed = id.trim();
    for suffix in ["-xhigh", "-high", "-medium", "-low"] {
        if let Some(base) = trimmed.strip_suffix(suffix)
            && !base.is_empty()
        {
            return (base, Some(&suffix[1..]));
        }
    }
    (trimmed, None)
}

/// Strip a trailing thinking-level parenthetical (` (Low)`, ` (Medium)`, ` (High)`, ` (XHigh)`,
/// ` (Extra)`) from an Antigravity model display label.
fn strip_effort_label(label: &str) -> &str {
    let trimmed = label.trim();
    for suffix in [" (XHigh)", " (High)", " (Medium)", " (Low)", " (Extra)"] {
        if let Some(base) = trimmed.strip_suffix(suffix)
            && !base.trim().is_empty()
        {
            return base.trim();
        }
    }
    trimmed
}

/// Human-readable display name for a model id of `kind`.
pub fn model_display_name(kind: CliKind, id: &str) -> String {
    let trimmed = id.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if kind != CliKind::Antigravity {
        return trimmed.to_string();
    }
    let (base, _) = split_antigravity_model(trimmed);
    match base {
        "gemini-4-neon" => "Gemini Neon".into(),
        "gemini-4-carbon" => "Gemini Carbon".into(),
        "gemini-helium" => "Gemini Helium".into(),
        "gemini-4-hydrogen" => "Gemini Hydrogen".into(),
        "gemini-4-argon" => "Gemini Argon".into(),
        "gemini-pro-orchestrator-neon" => "Orchestrator (Neon)".into(),
        "gemini-pro-orchestrator" => "Orchestrator (Carbon)".into(),
        "claude-opus-5-5" => "Claude Opus 5.5".into(),
        "claude-sonnet-5-5" => "Claude Sonnet 5.5".into(),
        other => {
            // Readable fallback for any future model slug: title-case hyphenated words and join
            // adjacent numeric segments with `.` (e.g. `claude-haiku-5-5` -> `Claude Haiku 5.5`).
            let parts: Vec<&str> = other.split('-').filter(|p| !p.is_empty()).collect();
            let mut out = String::new();
            let mut prev_digits = false;
            for part in parts {
                let digits = part.bytes().all(|b| b.is_ascii_digit());
                if !out.is_empty() {
                    out.push(if digits && prev_digits { '.' } else { ' ' });
                }
                if digits {
                    out.push_str(part);
                } else {
                    let mut chars = part.chars();
                    if let Some(first) = chars.next() {
                        for c in first.to_uppercase() {
                            out.push(c);
                        }
                        out.push_str(chars.as_str());
                    }
                }
                prev_digits = digits;
            }
            out
        }
    }
}

/// Parse `agy models` output (`<slug>\t<Label>` lines, ignoring any spinner lines on stderr),
/// collapsing thinking-level variants into unique `(base_slug, clean_label)` pairs in order.
fn parse_antigravity_models(out: &str) -> Vec<(String, String)> {
    let mut pairs: Vec<(String, String)> = Vec::new();
    for line in out.lines() {
        let Some((slug, label)) = line.split_once('\t') else { continue };
        let slug = slug.trim();
        let label = label.trim();
        let valid = !slug.is_empty() && !label.is_empty() && slug.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
        if !valid {
            continue;
        }
        let (base, _) = split_antigravity_model(slug);
        let clean_label = strip_effort_label(label);
        if !pairs.iter().any(|(id, _)| id == base) {
            pairs.push((base.to_string(), clean_label.to_string()));
        }
    }
    pairs
}

/// Run `program args`, giving up after 20 seconds; its standard output and error, or `None`.
fn output(program: &Path, args: &[&str]) -> Option<String> {
    asked(program, args).map(|(_, s, _)| s)
}

/// [`finished`] without a way to stop it early. A thread that can't start is logged, and is `None`
/// like every other run that gave no answer.
fn asked(program: &Path, args: &[&str]) -> Option<(bool, String, bool)> {
    finished(program, args, None, &start_thread).unwrap_or_else(|e| {
        log::warn!("can't start a thread to ask the program: {e}");
        None
    })
}

/// Runs a job on a thread of its own, or gives the error when no thread can start; the job is then
/// dropped without having run.
type Start = dyn Fn(Box<dyn FnOnce() + Send>) -> std::io::Result<()>;

/// The [`Start`] every run uses outside the tests.
pub(crate) fn start_thread(work: Box<dyn FnOnce() + Send>) -> std::io::Result<()> {
    std::thread::Builder::new().name("craft-agent-pipe".into()).spawn(work).map(drop)
}

/// Start a thread that does `work` on one of a program's pipes, before the program itself: when no
/// thread can start, nothing has been run. The pipe goes through [`hand_over`]; when the sender is
/// dropped without one, the thread ends.
pub(crate) fn waiting_for<P: Send + 'static>(start: &Start, work: impl FnOnce(P) + Send + 'static) -> std::io::Result<Sender<P>> {
    let (give, given) = channel::<P>();
    start(Box::new(move || {
        if let Ok(pipe) = given.recv() {
            work(pipe);
        }
    }))?;
    Ok(give)
}

/// Give `pipe` to the thread [`waiting_for`] it, or end that thread when there is none.
pub(crate) fn hand_over<P>(give: Sender<P>, pipe: Option<P>) {
    if let Some(pipe) = pipe {
        let _ = give.send(pipe);
    }
}

/// Run `program args`: whether it exited successfully, its standard output and error (each cut at
/// [`MAX_PROBE`]), and whether either was cut. `None` when it couldn't start, took longer than 20
/// seconds, or `cancel` was set before it exited. When a thread to read it can't start, that error;
/// the program is not started then.
fn finished(program: &Path, args: &[&str], cancel: Option<&AtomicBool>, start: &Start) -> std::io::Result<Option<(bool, String, bool)>> {
    // Both pipes drain at once: a program that fills one while the other is read never blocks.
    let (tx, rx) = channel();
    let etx = tx.clone();
    let read_out = waiting_for(start, move |stdout: ChildStdout| {
        let _ = tx.send((true, read_capped(stdout, MAX_PROBE)));
    })?;
    let read_err = waiting_for(start, move |stderr: ChildStderr| {
        let _ = etx.send((false, read_capped(stderr, MAX_PROBE)));
    })?;
    Ok(exited(program, args, cancel, (read_out, read_err), &rx))
}

/// [`finished`] once its threads wait for the program's standard output and error: `rx` gets what
/// each read, whether it was cut, and `true` for standard output.
fn exited(
    program: &Path,
    args: &[&str],
    cancel: Option<&AtomicBool>,
    (read_out, read_err): (Sender<ChildStdout>, Sender<ChildStderr>),
    rx: &Receiver<(bool, (String, bool))>,
) -> Option<(bool, String, bool)> {
    let mut cmd = Command::new(program);
    own_group(hidden(&mut cmd));
    let mut child = cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().ok()?;
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        stop(&mut child);
        return None;
    };
    hand_over(read_out, Some(stdout));
    hand_over(read_err, Some(stderr));
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    let (mut out, mut err, mut status) = (None, None, None);
    // Until it has exited and both pipes are read, Stop and the deadline hold: a program can close
    // its output and go on running.
    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) || left.is_zero() {
            stop(&mut child);
            return None;
        }
        if status.is_none() {
            match child.try_wait() {
                Ok(s) => status = s,
                Err(_) => {
                    stop(&mut child);
                    return None;
                }
            }
        }
        if let (Some(s), Some((o, o_cut)), Some((e, e_cut))) = (status, &out, &err) {
            return Some((s.success(), format!("{o}\n{e}"), *o_cut || *e_cut));
        }
        if out.is_some() && err.is_some() {
            std::thread::sleep(left.min(Duration::from_millis(50)));
            continue;
        }
        match rx.recv_timeout(left.min(Duration::from_millis(100))) {
            Ok((true, got)) => out = Some(got),
            Ok((false, got)) => err = Some(got),
            Err(_) => {}
        }
    }
}

/// Everything one turn needs to start the program.
pub struct Turn<'a> {
    pub kind: CliKind,
    pub program: &'a Path,
    pub model: &'a str,
    /// The conversation to continue, from the last turn.
    pub session: Option<&'a str>,
    pub prompt: &'a str,
    /// The app's rules for the agent, added to the program's own.
    pub system: &'a str,
    /// The app's id ([`AgentContext::app_id`](crate::AgentContext::app_id)), from which the name of
    /// its MCP server in the program comes ([`server_name`]).
    pub app: &'a str,
    /// The app's name, as the OpenCode agent's description reads it.
    pub app_name: &'a str,
    pub mcp_url: &'a str,
    pub mcp_token: &'a str,
    /// The folder the program runs in (it keeps nothing of the person's there).
    pub workdir: &'a Path,
    /// Images the person attached to this request.
    pub images: &'a [Image],
}

/// The token's environment variable for Codex, which reads a bearer token from one.
const TOKEN_ENV: &str = "CRAFT_AGENT_MCP_TOKEN";

/// The app's id as a name the programs take for an MCP server and an agent: lowercase ASCII
/// letters, digits and `_`, never empty.
pub fn server_name(app: &str) -> String {
    let name: String = app.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect();
    if name.trim_matches('_').is_empty() { "craft_app".into() } else { name }
}

/// The name the app's server has in Codex. Codex merges the `-c` settings into the person's own
/// `config.toml`, so a name they already use (often the app's id, for its MCP server started over
/// stdio) would get a `url` next to their `command` and fail to load.
fn codex_server(app: &str) -> String {
    format!("{}_app", server_name(app))
}

/// Whether this OpenCode can run a turn on a server of its own (`run --standalone`, OpenCode 2).
/// Without it, `run` joins the background service when one is running, and that service never sees
/// the agent and MCP server the app hands over in `OPENCODE_CONFIG_CONTENT`: the turn fails with
/// "Agent not found". Asked once per program (`run --help`), because an OpenCode that doesn't know
/// the flag refuses it as an unknown argument. Stop (`cancel`) ends the question early. The error is
/// that of a thread the question needs and that can't start.
fn opencode_standalone(program: &Path, cancel: &AtomicBool, start: &Start) -> std::io::Result<bool> {
    static KNOWN: OnceLock<Mutex<HashMap<PathBuf, bool>>> = OnceLock::new();
    let known = KNOWN.get_or_init(Mutex::default);
    if let Some(s) = known.lock().ok().and_then(|k| k.get(program).copied()) {
        return Ok(s);
    }
    let Some((ok, help, cut)) = finished(program, &["run", "--help"], Some(cancel), start)? else { return Ok(false) };
    let standalone = lists_standalone(&help);
    // Remembered only when the program answered in full: one that failed to start (or was
    // stopped), or a help cut before the flag, is asked again on the next turn, instead of losing
    // the flag until the app restarts.
    if ok
        && (standalone || !cut)
        && let Ok(mut k) = known.lock()
    {
        k.insert(program.to_path_buf(), standalone);
    }
    Ok(standalone)
}

/// Whether `opencode run --help` lists the `--standalone` option.
fn lists_standalone(help: &str) -> bool {
    help.split(|c: char| c.is_whitespace() || c == ',').any(|w| w == "--standalone")
}

/// The command for one turn. The request goes on standard input ([`input`]), never in an
/// argument: a document's context can be longer than one argument may be, and a batch launcher
/// can't carry a line break in one. `files` are the attached images written to disk, for the
/// programs that take images as files (Codex, OpenCode); Claude Code reads them from its input
/// instead. `mcp_config` is the file with Claude Code's MCP settings ([`claude_config`]): they hold
/// the token, which the other programs get in their environment, so it is never on a command line
/// other accounts can read. `standalone` runs an OpenCode turn on a server of its own (when
/// `opencode run --help` lists `--standalone`).
pub fn command(turn: &Turn<'_>, files: &[PathBuf], mcp_config: &Path, standalone: bool) -> Command {
    let mut cmd = Command::new(turn.program);
    own_group(hidden(&mut cmd));
    cmd.current_dir(turn.workdir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let server = server_name(turn.app);
    match turn.kind {
        CliKind::ClaudeCode => {
            cmd.args(["-p", "--output-format", "stream-json", "--verbose", "--include-partial-messages"]);
            // Only the app's tools: no shell, no file edits, no other MCP servers.
            cmd.args(["--strict-mcp-config", "--mcp-config"]).arg(mcp_config);
            cmd.args(["--tools", ""]).arg("--allowedTools").arg(format!("mcp__{server}")).arg("--disable-slash-commands");
            cmd.arg("--append-system-prompt").arg(turn.system);
            if !turn.model.trim().is_empty() {
                cmd.arg("--model").arg(turn.model.trim());
            }
            if let Some(s) = turn.session {
                cmd.arg("--resume").arg(s);
            }
            // The request, images included, arrives as one message on standard input.
            cmd.args(["--input-format", "stream-json"]);
        }
        CliKind::Codex => {
            cmd.env(TOKEN_ENV, turn.mcp_token);
            // `exec`'s own options come before `resume`: that subcommand doesn't take them, and a
            // resumed turn must keep the read-only sandbox.
            cmd.arg("exec");
            cmd.args(["--json", "--skip-git-repo-check", "--sandbox", "read-only"]);
            let codex = codex_server(turn.app);
            cmd.arg("-c").arg(format!("mcp_servers.{codex}.url={}", toml_string(turn.mcp_url)));
            cmd.arg("-c").arg(format!("mcp_servers.{codex}.bearer_token_env_var={}", toml_string(TOKEN_ENV)));
            if !turn.model.trim().is_empty() {
                cmd.arg("--model").arg(turn.model.trim());
            }
            if let Some(s) = turn.session {
                cmd.args(["resume", s]);
            }
            for f in files {
                cmd.arg("--image").arg(f);
            }
            // `-` reads the request from standard input.
            cmd.args(["--", "-"]);
        }
        CliKind::OpenCode => {
            let config = json!({
                "$schema": "https://opencode.ai/config.json",
                "mcp": {server.clone(): {
                    "type": "remote",
                    "url": turn.mcp_url,
                    "enabled": true,
                    "headers": {"Authorization": format!("Bearer {}", turn.mcp_token)},
                }},
                "agent": {server.clone(): {
                    "description": format!("Works in the open {} window", turn.app_name),
                    "mode": "primary",
                    "prompt": turn.system,
                    "tools": {"*": false, format!("{server}_*"): true},
                }},
            });
            cmd.env("OPENCODE_CONFIG_CONTENT", config.to_string());
            cmd.arg("run");
            if standalone {
                // A server of the turn's own, started with the app's config. The conversation
                // still resumes: sessions are kept in OpenCode's shared data folder.
                cmd.arg("--standalone");
            }
            cmd.args(["--format", "json", "--agent"]).arg(&server);
            if !turn.model.trim().is_empty() {
                cmd.arg("--model").arg(turn.model.trim());
            }
            if let Some(s) = turn.session {
                cmd.arg("--session").arg(s);
            }
            // No message argument: `run` reads the request from standard input.
            for f in files {
                cmd.arg("--file").arg(f);
            }
        }
        CliKind::Antigravity => {
            cmd.args(["acp", "--process-per-session"]);
        }
    }
    cmd
}

/// What the program reads on standard input: Claude Code one user message (text and images), the
/// others the request as text.
pub fn input(turn: &Turn<'_>) -> String {
    if turn.kind == CliKind::ClaudeCode { stdin_message(turn) } else { request(turn) }
}

/// Claude Code's MCP settings: the app's server, with the token.
pub fn claude_config(turn: &Turn<'_>) -> String {
    json!({"mcpServers": {server_name(turn.app): {
        "type": "http",
        "url": turn.mcp_url,
        "headers": {"Authorization": format!("Bearer {}", turn.mcp_token)},
    }}})
    .to_string()
}

/// Claude Code's input: one user message, text and images.
pub fn stdin_message(turn: &Turn<'_>) -> String {
    let mut content = vec![json!({"type": "text", "text": turn.prompt})];
    for i in turn.images {
        content.push(json!({"type": "image", "source": {"type": "base64", "media_type": i.mime, "data": i.data}}));
    }
    json!({"type": "user", "message": {"role": "user", "content": content}}).to_string()
}

/// A folder of files made for one run (attached images, Claude Code's MCP settings), removed when
/// it is dropped (after the program has exited).
struct Staged(Option<PathBuf>);

impl Staged {
    /// The run's folder, made on first use: new, and only the person can open it.
    fn dir(&mut self, workdir: &Path) -> std::io::Result<PathBuf> {
        if let Some(dir) = &self.0 {
            return Ok(dir.clone());
        }
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        // Absolute: the program runs in `workdir`, where a relative path would point elsewhere.
        let parent = std::path::absolute(workdir.join("runs"))?;
        std::fs::create_dir_all(&parent)?;
        let dir = parent.join(format!("{stamp}-{}", std::process::id()));
        // A new folder, never one that is there already.
        private_dir(&dir)?;
        self.0 = Some(dir.clone());
        Ok(dir)
    }

    /// Write `bytes` to a new file `name` in the run's folder, which only the person can read.
    fn write(&mut self, workdir: &Path, name: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
        let path = self.dir(workdir)?.join(name);
        crate::create_private(&path, bytes)?;
        Ok(path)
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        if let Some(dir) = self.0.take()
            && let Err(e) = std::fs::remove_dir_all(&dir)
        {
            log::warn!("can't remove the staged images: {}", e.kind());
        }
    }
}

/// Write the attached images where the program can read them, in the run's folder that goes away
/// with `staged`; their paths, in order.
fn write_images(turn: &Turn<'_>, staged: &mut Staged) -> Result<Vec<PathBuf>, String> {
    if turn.images.is_empty() || turn.kind == CliKind::ClaudeCode {
        return Ok(Vec::new());
    }
    use base64::Engine as _;
    let mut out = Vec::new();
    for (n, i) in turn.images.iter().enumerate() {
        let ext = match i.mime.as_str() {
            "image/jpeg" => "jpg",
            "image/webp" => "webp",
            "image/gif" => "gif",
            _ => "png",
        };
        let bytes = base64::engine::general_purpose::STANDARD.decode(i.data.as_bytes()).map_err(|e| format!("an attached image is damaged: {e}"))?;
        let path = staged
            .write(turn.workdir, &format!("{n}.{ext}"), &bytes)
            .map_err(|e| format!("can't write an attached image: {}", crate::private_error(&e)))?;
        out.push(path);
    }
    Ok(out)
}

/// Make the folder `dir` (not its parents), which must not exist yet and which only the person can
/// open: mode `0700` on Unix and no access control list on macOS, and on Windows an access list of
/// the person and SYSTEM only, which the files made in it inherit.
fn private_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        craft_owner_only::create_private_dir_where_kept(dir)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        std::fs::DirBuilder::new().mode(0o700).create(dir)
    }
    #[cfg(windows)]
    {
        use craft_platform::owner_only;
        owner_only::create_private_dir(dir, &owner_only::current_user_sid()?)
    }
    #[cfg(not(any(unix, windows)))]
    {
        std::fs::DirBuilder::new().create(dir)
    }
}

fn toml_string(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// One thing read off the program's event stream.
#[derive(Clone, Debug, PartialEq)]
pub enum Parsed {
    /// The conversation id to resume next time.
    Session(String),
    Text(String),
    /// Tokens this event used (added to the turn's total).
    Usage(Usage),
    Error(String),
}

/// Reads one program's JSON lines into [`Parsed`] events.
pub struct Parser {
    kind: CliKind,
    /// Claude Code sends text twice (deltas, then the whole message); once deltas came, the whole
    /// message is skipped.
    deltas: bool,
    /// Whether any text was given yet, so a later block starts a new paragraph.
    wrote: bool,
}

impl Parser {
    pub fn new(kind: CliKind) -> Self {
        Self { kind, deltas: false, wrote: false }
    }

    fn text(&mut self, out: &mut Vec<Parsed>, t: &str, new_block: bool) {
        if t.is_empty() {
            return;
        }
        if new_block && self.wrote {
            out.push(Parsed::Text("\n\n".into()));
        }
        self.wrote = true;
        out.push(Parsed::Text(t.to_string()));
    }

    pub fn line(&mut self, line: &str) -> Vec<Parsed> {
        let mut out = Vec::new();
        let Ok(v) = serde_json::from_str::<Value>(line.trim()) else { return out };
        let ty = v.get("type").and_then(Value::as_str).unwrap_or("");
        let s = |p: &str| v.pointer(p).and_then(Value::as_str).unwrap_or("").to_string();
        let n = |x: &Value, p: &str| x.pointer(p).and_then(Value::as_u64).unwrap_or(0);
        match self.kind {
            CliKind::ClaudeCode => match ty {
                "system" if s("/subtype") == "init" => out.push(Parsed::Session(s("/session_id"))),
                "stream_event" => {
                    let e = &v["event"];
                    match e.get("type").and_then(Value::as_str) {
                        Some("content_block_start") if e.pointer("/content_block/type").and_then(Value::as_str) == Some("text") => {
                            // A block without its text is no block: the whole message still counts.
                            let Some(t) = e.pointer("/content_block/text").and_then(Value::as_str) else { return out };
                            self.deltas = true;
                            if self.wrote {
                                out.push(Parsed::Text("\n\n".into()));
                            }
                            self.wrote = true;
                            if !t.is_empty() {
                                out.push(Parsed::Text(t.to_string()));
                            }
                        }
                        Some("content_block_delta") if e.pointer("/delta/type").and_then(Value::as_str) == Some("text_delta") => {
                            let Some(t) = e.pointer("/delta/text").and_then(Value::as_str) else { return out };
                            self.deltas = true;
                            self.wrote = true;
                            if !t.is_empty() {
                                out.push(Parsed::Text(t.to_string()));
                            }
                        }
                        _ => {}
                    }
                }
                "assistant" if !self.deltas => {
                    for block in v.pointer("/message/content").and_then(Value::as_array).into_iter().flatten() {
                        if block.get("type").and_then(Value::as_str) == Some("text") {
                            let t = block.get("text").and_then(Value::as_str).unwrap_or("").to_string();
                            self.text(&mut out, &t, true);
                        }
                    }
                }
                "result" => {
                    if !s("/session_id").is_empty() {
                        out.push(Parsed::Session(s("/session_id")));
                    }
                    let u = &v["usage"];
                    let input =
                        n(u, "/input_tokens").saturating_add(n(u, "/cache_creation_input_tokens")).saturating_add(n(u, "/cache_read_input_tokens"));
                    out.push(Parsed::Usage(Usage { input, output: n(u, "/output_tokens") }));
                    if v.get("is_error").and_then(Value::as_bool).unwrap_or(false) {
                        let why = if s("/result").is_empty() { s("/subtype") } else { s("/result") };
                        out.push(Parsed::Error(why));
                    }
                }
                _ => {}
            },
            CliKind::OpenCode => {
                if let Some(id) = v.get("sessionID").and_then(Value::as_str) {
                    out.push(Parsed::Session(id.to_string()));
                }
                match ty {
                    "text" => {
                        let t = s("/part/text");
                        self.text(&mut out, &t, true);
                    }
                    "step_finish" => {
                        let tk = &v["part"]["tokens"];
                        let input = n(tk, "/input").saturating_add(n(tk, "/cache/read")).saturating_add(n(tk, "/cache/write"));
                        out.push(Parsed::Usage(Usage { input, output: n(tk, "/output").saturating_add(n(tk, "/reasoning")) }));
                    }
                    "error" => {
                        let why = [s("/error/data/message"), s("/error/message"), s("/message")].into_iter().find(|m| !m.is_empty());
                        out.push(Parsed::Error(why.unwrap_or_else(|| line.chars().take(300).collect())));
                    }
                    _ => {}
                }
            }
            CliKind::Codex => match ty {
                "thread.started" => out.push(Parsed::Session(s("/thread_id"))),
                "item.completed" if s("/item/type") == "agent_message" => {
                    let t = s("/item/text");
                    self.text(&mut out, &t, true);
                }
                "turn.completed" => {
                    let u = &v["usage"];
                    out.push(Parsed::Usage(Usage { input: n(u, "/input_tokens"), output: n(u, "/output_tokens") }));
                }
                "turn.failed" => out.push(Parsed::Error(s("/error/message"))),
                "error" => out.push(Parsed::Error(s("/message"))),
                _ => {}
            },
            CliKind::Antigravity => {}
        }
        out
    }
}

/// Send each line of `reader` (at most `max` bytes, as text) to `tx` until the end, a read error or
/// a dropped receiver. A longer line is passed over whole; the next one is read as usual.
pub(crate) fn read_lines(mut reader: impl std::io::BufRead, max: usize, tx: &std::sync::mpsc::SyncSender<String>) {
    loop {
        match craft_jsonrpc::read_line(&mut reader, max) {
            Ok(Some(bytes)) => {
                let line = bytes.strip_suffix(b"\r").unwrap_or(&bytes);
                if tx.send(String::from_utf8_lossy(line).into_owned()).is_err() {
                    return;
                }
            }
            Ok(None) => return,
            Err(craft_jsonrpc::LineError::TooLong) => {
                log::warn!("passed over a line of the program's output longer than {max} bytes");
                match craft_jsonrpc::skip_line(&mut reader) {
                    Ok(true) => {}
                    Ok(false) => return,
                    Err(e) => {
                        log::warn!("can't read the program's output: {e}");
                        return;
                    }
                }
            }
            Err(craft_jsonrpc::LineError::Io(e)) => {
                log::warn!("can't read the program's output: {e}");
                return;
            }
        }
    }
}

/// What a finished run reports.
pub struct Outcome {
    pub session: Option<String>,
    pub usage: Usage,
    pub stopped: bool,
    /// The error to show, when the run failed.
    pub error: Option<String>,
}

/// The threads of one turn, each waiting for its pipe of the program, and what they read.
struct Pipes {
    stdin: Sender<ChildStdin>,
    stdout: Sender<ChildStdout>,
    stderr: Sender<ChildStderr>,
    /// The lines of the program's standard output.
    lines: Receiver<String>,
    /// The start of its standard error, once that has closed.
    errors: Receiver<String>,
}

impl Pipes {
    /// Start the threads; the first sends the program `message`.
    fn waiting(start: &Start, message: String) -> std::io::Result<Self> {
        // Closing standard input after the message ends the request.
        let stdin = waiting_for(start, move |mut stdin: ChildStdin| {
            use std::io::Write as _;
            if let Err(e) = stdin.write_all(message.as_bytes()).and_then(|()| stdin.write_all(b"\n")) {
                log::warn!("can't send the message to the program: {e}");
            }
        })?;
        // Bounded: a program that writes faster than the turn reads waits for it.
        let (tx, lines) = sync_channel::<String>(QUEUED_LINES);
        let stdout = waiting_for(start, move |stdout: ChildStdout| read_lines(BufReader::new(stdout), MAX_LINE, &tx))?;
        let (etx, errors) = channel::<String>();
        let stderr = waiting_for(start, move |stderr: ChildStderr| {
            let _ = etx.send(read_capped(stderr, MAX_STDERR).0);
        })?;
        Ok(Self { stdin, stdout, stderr, lines, errors })
    }
}

/// Run one turn to the end, streaming text through `on_text`; Stop kills the program. When no
/// thread can start to feed or read the program, the outcome has the error and the program is not
/// started.
pub fn run(turn: &Turn<'_>, on_text: &mut dyn FnMut(&str), cancel: &Arc<AtomicBool>) -> Outcome {
    run_with_status(turn, on_text, &mut |_| {}, cancel)
}

/// [`run`], also reporting live activity phrases (such as `"Thinking…"`) while waiting on the model.
pub fn run_with_status(turn: &Turn<'_>, on_text: &mut dyn FnMut(&str), on_status: &mut dyn FnMut(&str), cancel: &Arc<AtomicBool>) -> Outcome {
    if turn.kind == CliKind::Antigravity {
        return crate::acp::run(turn, on_text, on_status, cancel);
    }
    run_on(turn, on_text, cancel, &start_thread)
}

/// [`run`], with `start` for the threads that feed and read the program.
fn run_on(turn: &Turn<'_>, on_text: &mut dyn FnMut(&str), cancel: &Arc<AtomicBool>, start: &Start) -> Outcome {
    let mut outcome = Outcome { session: turn.session.map(str::to_string), usage: Usage::default(), stopped: false, error: None };
    // Stop pressed before the turn began: nothing starts, not even OpenCode's question below.
    if cancel.load(Ordering::Relaxed) {
        outcome.stopped = true;
        return outcome;
    }
    if let Err(e) = std::fs::create_dir_all(turn.workdir) {
        log::warn!("can't create the working folder: {}", e.kind());
    }
    let name = turn.kind.label();
    // Declared before the child, so the copies outlive it: removed after it has exited.
    let mut staged = Staged(None);
    let files = match write_images(turn, &mut staged) {
        Ok(f) => f,
        Err(e) => {
            outcome.error = Some(e);
            return outcome;
        }
    };
    // Claude Code's MCP settings hold the token: a private file of the run's, not an argument.
    let mcp_config = if turn.kind == CliKind::ClaudeCode {
        match staged.write(turn.workdir, "mcp.json", claude_config(turn).as_bytes()) {
            Ok(p) => p,
            Err(e) => {
                outcome.error = Some(format!("can't write the app's MCP settings: {}", crate::private_error(&e)));
                return outcome;
            }
        }
    } else {
        PathBuf::new()
    };
    let no_thread = |e: std::io::Error| Some(format!("can't start a thread to run {name}: {e}"));
    // Before OpenCode's question, so a turn that can't have its threads doesn't run it either.
    let Pipes { stdin, stdout, stderr, lines: rx, errors: erx } = match Pipes::waiting(start, input(turn)) {
        Ok(p) => p,
        Err(e) => {
            outcome.error = no_thread(e);
            return outcome;
        }
    };
    // Stop pressed while the message was put together: nothing starts.
    if cancel.load(Ordering::Relaxed) {
        outcome.stopped = true;
        return outcome;
    }
    let standalone = if turn.kind == CliKind::OpenCode {
        match opencode_standalone(turn.program, cancel, start) {
            Ok(s) => s,
            Err(e) => {
                outcome.error = no_thread(e);
                return outcome;
            }
        }
    } else {
        false
    };
    // Stop pressed while OpenCode was asked: the turn doesn't start.
    if cancel.load(Ordering::Relaxed) {
        outcome.stopped = true;
        return outcome;
    }
    let mut child = match command(turn, &files, &mcp_config, standalone).spawn() {
        Ok(c) => c,
        Err(e) => {
            outcome.error = Some(format!("can't start {name}: {}", e.kind()));
            return outcome;
        }
    };
    hand_over(stdin, child.stdin.take());
    hand_over(stdout, child.stdout.take());
    hand_over(stderr, child.stderr.take());
    let mut parser = Parser::new(turn.kind);
    let mut failed = String::new();
    loop {
        if cancel.load(Ordering::Relaxed) {
            stop(&mut child);
            outcome.stopped = true;
            return outcome;
        }
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(line) => {
                for p in parser.line(&line) {
                    match p {
                        Parsed::Session(s) if !s.is_empty() => outcome.session = Some(s),
                        Parsed::Session(_) => {}
                        Parsed::Text(t) => on_text(&t),
                        Parsed::Usage(u) => {
                            outcome.usage.input = outcome.usage.input.saturating_add(u.input);
                            outcome.usage.output = outcome.usage.output.saturating_add(u.output);
                        }
                        Parsed::Error(e) if !e.is_empty() => note_error(&mut failed, &e),
                        Parsed::Error(_) => {}
                    }
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    // The program closed its output but may still be running: Stop keeps working until it exits.
    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            stop(&mut child);
            outcome.stopped = true;
            return outcome;
        }
        match child.try_wait() {
            Ok(Some(s)) => break Ok(s),
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => break Err(e),
        }
    };
    let stderr = erx.recv_timeout(Duration::from_secs(2)).unwrap_or_else(|e| {
        log::debug!("no stderr text from the program: {e}");
        String::new()
    });
    if !failed.is_empty() {
        outcome.error = Some(format!("{name}: {failed}"));
    } else if let Ok(s) = status
        && !s.success()
    {
        let tail = failure(&stderr);
        outcome.error = Some(if tail.is_empty() { format!("{name} exited with {s}") } else { format!("{name}: {tail}") });
    }
    outcome
}

/// Add one error the program reported to the turn's, keeping at most [`MAX_ERRORS`] bytes of them.
pub(crate) fn note_error(failed: &mut String, error: &str) {
    const MORE: &str = "; …";
    if failed.ends_with(MORE) {
        return;
    }
    let room = MAX_ERRORS.saturating_sub(failed.len());
    if room < 64 {
        failed.push_str(MORE);
        return;
    }
    if !failed.is_empty() {
        failed.push_str("; ");
    }
    failed.push_str(&crate::clip(error, room - 2));
}

/// Why a program that exited with an error failed, from its standard error, on one line of at most
/// 400 characters. A report that starts with an `Error:` line and goes on over more lines (Codex's
/// "Error: … / Caused by: / …") is kept whole from that line on, its causes after a colon; otherwise
/// the last line that isn't empty.
pub(crate) fn failure(stderr: &str) -> String {
    let lines: Vec<&str> = stderr.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let start = lines.iter().rposition(|l| l.get(..6).is_some_and(|p| p.eq_ignore_ascii_case("error:")));
    let text = match start {
        Some(i) => {
            let mut text = lines[i][6..].trim().to_string();
            let mut cause = false;
            for l in &lines[i + 1..] {
                if l.eq_ignore_ascii_case("caused by:") {
                    cause = true;
                    continue;
                }
                let sep = if std::mem::take(&mut cause) { ": " } else { " " };
                if !text.is_empty() {
                    text.push_str(sep);
                }
                text.push_str(l);
            }
            text
        }
        None => lines.last().copied().unwrap_or("").to_string(),
    };
    text.chars().take(400).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(p: &[Parsed]) -> String {
        p.iter()
            .filter_map(|x| match x {
                Parsed::Text(t) => Some(t.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn claude_code_text_arrives_once_and_blocks_are_paragraphs() {
        let mut p = Parser::new(CliKind::ClaudeCode);
        let mut all = Vec::new();
        for line in [
            r#"{"type":"system","subtype":"init","session_id":"s-1"}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Making "}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"a card."}}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Making a card."}]}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Done."}}}"#,
            r#"{"type":"result","subtype":"success","is_error":false,"session_id":"s-1","usage":{"input_tokens":3,"cache_read_input_tokens":10,"output_tokens":5}}"#,
        ] {
            all.extend(p.line(line));
        }
        assert_eq!(texts(&all), "Making a card.\n\nDone.");
        assert!(all.contains(&Parsed::Session("s-1".into())));
        assert!(all.iter().any(|x| matches!(x, Parsed::Usage(u) if u.input > u.output)));
        assert!(!all.iter().any(|x| matches!(x, Parsed::Error(_))));
    }

    #[test]
    fn a_damaged_text_delta_does_not_hide_the_whole_message() {
        let mut p = Parser::new(CliKind::ClaudeCode);
        let mut all = p.line(r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":{"a":1}}}}"#);
        all.extend(p.line(r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Here it is."}]}}"#));
        assert_eq!(texts(&all), "Here it is.");
    }

    #[test]
    fn the_errors_a_turn_keeps_are_bounded() {
        let mut failed = String::new();
        for _ in 0..10_000 {
            note_error(&mut failed, &"e".repeat(1_000));
        }
        assert!(failed.len() <= MAX_ERRORS + 8, "{}", failed.len());
        assert!(failed.ends_with('…'), "it says more was left out");
    }

    #[test]
    fn a_failed_claude_code_run_says_why() {
        let mut p = Parser::new(CliKind::ClaudeCode);
        let out = p.line(r#"{"type":"result","subtype":"error","is_error":true,"result":"Not logged in · Please run /login","usage":{}}"#);
        assert!(out.iter().any(|x| matches!(x, Parsed::Error(e) if e.contains("login"))));
    }

    #[test]
    fn opencode_parts_become_text_usage_and_a_session() {
        let mut p = Parser::new(CliKind::OpenCode);
        let mut all = Vec::new();
        for line in [
            r#"{"type":"step_start","sessionID":"ses_1","part":{"type":"step-start"}}"#,
            r#"{"type":"text","sessionID":"ses_1","part":{"type":"text","text":"First."}}"#,
            r#"{"type":"text","sessionID":"ses_1","part":{"type":"text","text":"Second."}}"#,
            r#"{"type":"step_finish","sessionID":"ses_1","part":{"tokens":{"input":70,"output":3,"reasoning":2,"cache":{"read":5,"write":0}}}}"#,
            "not json",
        ] {
            all.extend(p.line(line));
        }
        assert_eq!(texts(&all), "First.\n\nSecond.");
        assert!(all.contains(&Parsed::Session("ses_1".into())));
        assert!(all.iter().any(|x| matches!(x, Parsed::Usage(u) if u.input == 75 && u.output == 5)));
    }

    #[test]
    fn codex_messages_and_failures_are_read() {
        let mut p = Parser::new(CliKind::Codex);
        let mut all = Vec::new();
        for line in [
            r#"{"type":"thread.started","thread_id":"th-9"}"#,
            r#"{"type":"item.completed","item":{"id":"i0","type":"reasoning","text":"thinking"}}"#,
            r#"{"type":"item.completed","item":{"id":"i1","type":"agent_message","text":"Built it."}}"#,
            r#"{"type":"turn.completed","usage":{"input_tokens":20,"output_tokens":4}}"#,
            r#"{"type":"turn.failed","error":{"message":"usage limit reached"}}"#,
        ] {
            all.extend(p.line(line));
        }
        assert_eq!(texts(&all), "Built it.", "reasoning is not the answer");
        assert!(all.contains(&Parsed::Session("th-9".into())));
        assert!(all.iter().any(|x| matches!(x, Parsed::Error(e) if e.contains("limit"))));
    }

    #[test]
    fn claude_code_gets_only_the_apps_tools() {
        let dir = std::env::temp_dir();
        let turn = Turn {
            kind: CliKind::ClaudeCode,
            program: Path::new("claude"),
            model: "",
            session: Some("s-1"),
            prompt: "--dangerous-looking prompt",
            system: "rules",
            app: "figcraft",
            app_name: "FigCraft",
            mcp_url: "http://127.0.0.1:1/mcp",
            mcp_token: "t",
            workdir: &dir,
            images: &[],
        };
        let cmd = command(&turn, &[], Path::new("mcp.json"), false);
        let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        let at = |flag: &str| args.iter().position(|a| a == flag).map(|i| args[i + 1].clone());
        assert_eq!(at("--tools").as_deref(), Some(""), "no built-in tools");
        assert_eq!(at("--allowedTools").as_deref(), Some("mcp__figcraft"));
        assert!(args.contains(&"--strict-mcp-config".to_string()), "no other MCP servers");
        assert_eq!(at("--resume").as_deref(), Some("s-1"));
        assert!(!args.iter().any(|a| a == "--model"), "the default model");
        assert_eq!(at("--mcp-config").as_deref(), Some("mcp.json"), "the settings are a file");
        let config: Value = serde_json::from_str(&claude_config(&turn)).expect("json");
        assert_eq!(config.pointer("/mcpServers/figcraft/headers/Authorization").and_then(Value::as_str), Some("Bearer t"));
    }

    #[test]
    fn no_program_gets_the_request_or_the_token_in_an_argument() {
        // Arguments are visible to other accounts and limited in length; a document's context
        // can be longer than one argument may be.
        let dir = std::env::temp_dir();
        let prompt = format!("--dangerous-looking\n{}", "context ".repeat(40_000));
        for kind in CliKind::ALL {
            let turn = Turn {
                kind,
                program: Path::new("program"),
                model: "",
                session: Some("s-1"),
                prompt: &prompt,
                system: "rules",
                app: "figcraft",
                app_name: "FigCraft",
                mcp_url: "http://127.0.0.1:1/mcp",
                mcp_token: "secret-token",
                workdir: &dir,
                images: &[],
            };
            let cmd = command(&turn, &[], Path::new("mcp.json"), false);
            let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
            assert!(args.iter().all(|a| !a.contains("context") && !a.contains("secret-token")), "{kind:?}");
            assert!(input(&turn).contains("--dangerous-looking"), "{kind:?}: the request goes on standard input");
        }
    }

    #[test]
    fn a_resumed_codex_turn_keeps_the_read_only_sandbox() {
        let dir = std::env::temp_dir();
        let turn = Turn {
            kind: CliKind::Codex,
            program: Path::new("codex"),
            model: "",
            session: Some("th-1"),
            prompt: "again",
            system: "rules",
            app: "figcraft",
            app_name: "FigCraft",
            mcp_url: "http://127.0.0.1:1/mcp",
            mcp_token: "t",
            workdir: &dir,
            images: &[],
        };
        let args: Vec<String> = command(&turn, &[], Path::new("mcp.json"), false).get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        let at = |a: &str| args.iter().position(|x| x == a);
        let resume = at("resume").expect("resumes");
        assert!(at("--sandbox").is_some_and(|i| i < resume && args[i + 1] == "read-only"), "{args:?}");
        assert!(at("--json").is_some_and(|i| i < resume));
    }

    #[test]
    fn codex_gets_the_app_under_a_name_of_its_own() {
        // A person's `config.toml` often has `[mcp_servers.figcraft]` with `command` and `args`;
        // Codex merges `-c` settings into it, and a `url` there fails as "not supported for stdio".
        let dir = std::env::temp_dir();
        let turn = Turn {
            kind: CliKind::Codex,
            program: Path::new("codex"),
            model: "",
            session: None,
            prompt: "hi",
            system: "rules",
            app: "figcraft",
            app_name: "FigCraft",
            mcp_url: "http://127.0.0.1:1/mcp",
            mcp_token: "t",
            workdir: &dir,
            images: &[],
        };
        let args: Vec<String> = command(&turn, &[], Path::new("mcp.json"), false).get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        let set: Vec<&String> = args.windows(2).filter(|w| w[0] == "-c").map(|w| &w[1]).collect();
        assert!(set.iter().all(|s| !s.starts_with("mcp_servers.figcraft.")), "{set:?}");
        assert!(set.contains(&&format!("mcp_servers.{}.url=\"http://127.0.0.1:1/mcp\"", codex_server("figcraft"))), "{set:?}");
        assert!(set.contains(&&format!("mcp_servers.{}.bearer_token_env_var=\"{TOKEN_ENV}\"", codex_server("figcraft"))), "{set:?}");
    }

    /// Lines a program could send that are not what its stream should carry: none may panic the
    /// parser or be read as an answer, a session or an error it did not send.
    const HOSTILE: &[&str] = &[
        "",
        "   ",
        "\u{feff}",
        "null",
        "[]",
        "42",
        "\"text\"",
        "{",
        "{\"type\":",
        "{\"type\":null}",
        "{\"type\":7,\"part\":{\"text\":9}}",
        "{\"type\":\"result\",\"is_error\":\"yes\",\"usage\":\"lots\",\"session_id\":[1]}",
        "{\"type\":\"result\",\"usage\":{\"input_tokens\":18446744073709551615,\"cache_read_input_tokens\":18446744073709551615,\"output_tokens\":-1}}",
        "{\"type\":\"step_finish\",\"part\":{\"tokens\":{\"input\":18446744073709551615,\"cache\":{\"read\":18446744073709551615,\"write\":1},\"output\":18446744073709551615,\"reasoning\":9}}}",
        "{\"type\":\"stream_event\",\"event\":null}",
        "{\"type\":\"stream_event\",\"event\":{\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":{\"a\":1}}}}",
        "{\"type\":\"assistant\",\"message\":{\"content\":\"not a list\"}}",
        "{\"type\":\"assistant\",\"message\":{\"content\":[null,1,{\"type\":\"text\"}]}}",
        "{\"type\":\"item.completed\",\"item\":{\"type\":\"agent_message\",\"text\":null}}",
        "{\"type\":\"turn.failed\",\"error\":\"flat\"}",
        "{\"type\":\"error\",\"error\":{\"data\":{\"message\":5}}}",
        "{\"sessionID\":{\"nested\":true},\"type\":\"text\"}",
    ];

    #[test]
    fn the_parser_takes_any_line_without_panicking() {
        let deep = format!("{}{}", "[".repeat(10_000), "]".repeat(10_000));
        let long = format!("{{\"type\":\"text\",\"part\":{{\"text\":\"{}\"}}}}", "x".repeat(100_000));
        for kind in CliKind::ALL {
            let mut p = Parser::new(kind);
            for line in HOSTILE.iter().copied().chain([deep.as_str(), long.as_str()]) {
                let parsed = p.line(line);
                assert!(
                    !parsed.iter().any(|x| matches!(x, Parsed::Text(t) if !t.trim().is_empty() && t.len() < 100_000)),
                    "{kind:?}: {line:.80}: {parsed:?}"
                );
            }
        }
        // Huge counts add up without wrapping.
        let mut p = Parser::new(CliKind::ClaudeCode);
        let big = p.line(HOSTILE[12]);
        assert!(big.iter().any(|x| matches!(x, Parsed::Usage(u) if u.input == u64::MAX)), "{big:?}");
    }

    #[test]
    fn a_line_longer_than_the_bound_is_passed_over_and_the_next_one_read() {
        let text = format!("first\r\n{}\nlast\ntail", "y".repeat(100));
        let (tx, rx) = std::sync::mpsc::sync_channel(16);
        read_lines(std::io::BufReader::with_capacity(8, text.as_bytes()), 16, &tx);
        drop(tx);
        let got: Vec<String> = rx.iter().collect();
        assert_eq!(got, ["first", "last", "tail"], "a line break and a carriage return before it are not part of a line");
    }

    /// A stand-in for the program that prints a recorded event stream, whatever it is asked, and
    /// exits; named like the real one (an OpenCode stand-in answers `run --help` with nothing).
    fn replaying(kind: CliKind, stream: &[&str]) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("craft-agent-cli-replay-{}-{}", kind.program(), std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::write(dir.join("stream.jsonl"), stream.join("\n") + "\n").expect("write");
        #[cfg(windows)]
        let program = {
            let p = dir.join(format!("{}.cmd", kind.program()));
            let help = if kind == CliKind::OpenCode { "@if \"%2\"==\"--help\" exit /b 0\n" } else { "" };
            std::fs::write(&p, format!("{help}@type \"%~dp0stream.jsonl\"\n").replace('\n', "\r\n")).expect("write");
            p
        };
        #[cfg(not(windows))]
        let program = {
            use std::os::unix::fs::PermissionsExt as _;
            let p = dir.join(kind.program());
            std::fs::write(&p, "#!/bin/sh\ncat \"$(dirname \"$0\")/stream.jsonl\"\n").expect("write");
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).expect("chmod");
            p
        };
        (program, dir)
    }

    #[test]
    fn a_recorded_stream_reaches_the_panel_with_its_session_and_usage() {
        // Our own recordings of each program's stream for a one-line answer.
        let recorded: &[(CliKind, &[&str], &str)] = &[
            (
                CliKind::ClaudeCode,
                &[
                    r#"{"type":"system","subtype":"init","session_id":"s-7"}"#,
                    r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}}"#,
                    r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Layer added."}}}"#,
                    r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Layer added."}]}}"#,
                    r#"{"type":"result","subtype":"success","is_error":false,"session_id":"s-7","usage":{"input_tokens":12,"output_tokens":3}}"#,
                ],
                "s-7",
            ),
            (
                CliKind::Codex,
                &[
                    r#"{"type":"thread.started","thread_id":"th-7"}"#,
                    r#"{"type":"item.completed","item":{"id":"i1","type":"agent_message","text":"Layer added."}}"#,
                    r#"{"type":"turn.completed","usage":{"input_tokens":12,"output_tokens":3}}"#,
                ],
                "th-7",
            ),
            (
                CliKind::OpenCode,
                &[
                    r#"{"type":"text","sessionID":"ses_7","part":{"type":"text","text":"Layer added."}}"#,
                    r#"{"type":"step_finish","sessionID":"ses_7","part":{"tokens":{"input":12,"output":3,"reasoning":0,"cache":{"read":0,"write":0}}}}"#,
                ],
                "ses_7",
            ),
        ];
        for (kind, stream, session) in recorded {
            // Claude Code's rules don't fit a Windows batch command line ([`file_names`]).
            if cfg!(windows) && *kind == CliKind::ClaudeCode {
                continue;
            }
            let (program, dir) = replaying(*kind, stream);
            let turn = Turn {
                kind: *kind,
                program: &program,
                model: "",
                session: None,
                prompt: "add a layer",
                system: "rules",
                app: "photocraft",
                app_name: "PhotoCraft",
                mcp_url: "http://127.0.0.1:1/mcp",
                mcp_token: "t",
                workdir: &dir,
                images: &[],
            };
            let mut text = String::new();
            let outcome = run(&turn, &mut |t| text.push_str(t), &Arc::new(AtomicBool::new(false)));
            assert_eq!(outcome.error, None, "{kind:?}");
            assert_eq!(text, "Layer added.", "{kind:?}");
            assert_eq!(outcome.session.as_deref(), Some(*session), "{kind:?}: the next turn resumes it");
            assert!(outcome.usage.input > outcome.usage.output && outcome.usage.output > 0, "{kind:?}: {:?}", outcome.usage);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn the_app_id_becomes_a_name_every_program_takes() {
        assert_eq!(server_name("photocraft"), "photocraft");
        assert_eq!(server_name("Vector-Craft 2"), "vector_craft_2");
        assert!(!server_name("").is_empty() && !server_name("--").is_empty());
        assert!(server_name("a.b/c").chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'));
    }

    #[test]
    fn a_failed_program_says_the_whole_reason() {
        let codex =
            "Error: failed to load bootstrap configuration\n\nCaused by:\n    url is not supported for stdio\n    in `mcp_servers.figcraft`\n";
        assert_eq!(failure(codex), "failed to load bootstrap configuration: url is not supported for stdio in `mcp_servers.figcraft`");
        assert_eq!(failure("warming up\nERROR: no network\n"), "no network");
        assert_eq!(failure("starting\nsomething went wrong\n\n"), "something went wrong", "no Error: line keeps the last line");
        assert_eq!(failure("Error: first\nretrying\nError: second\n"), "second", "the last report");
        assert_eq!(failure(""), "");
        assert_eq!(failure(&format!("Error: {}", "é".repeat(500))).chars().count(), 400);
    }

    #[test]
    fn attached_images_reach_each_program_its_own_way() {
        let dir = std::env::temp_dir();
        let images = [Image { mime: "image/png".into(), data: "AAAA".into() }];
        let mut turn = Turn {
            kind: CliKind::ClaudeCode,
            program: Path::new("claude"),
            model: "",
            session: None,
            prompt: "like this",
            system: "rules",
            app: "figcraft",
            app_name: "FigCraft",
            mcp_url: "http://127.0.0.1:1/mcp",
            mcp_token: "t",
            workdir: &dir,
            images: &images,
        };
        let args = |c: &Command| c.get_args().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>();
        let claude = args(&command(&turn, &[], Path::new("mcp.json"), false));
        assert!(claude.windows(2).any(|w| w == ["--input-format", "stream-json"]), "Claude Code reads the request from its input");
        assert!(!claude.contains(&"like this".to_string()), "the prompt is in the message, not an argument");
        let message: Value = serde_json::from_str(&stdin_message(&turn)).expect("json");
        assert_eq!(message.pointer("/message/content/1/type").and_then(Value::as_str), Some("image"));
        turn.kind = CliKind::OpenCode;
        let file = PathBuf::from("/tmp/a.png");
        assert!(args(&command(&turn, std::slice::from_ref(&file), Path::new("mcp.json"), false)).windows(2).any(|w| w == ["--file", "/tmp/a.png"]));
        turn.kind = CliKind::Codex;
        assert!(args(&command(&turn, std::slice::from_ref(&file), Path::new("mcp.json"), false)).windows(2).any(|w| w == ["--image", "/tmp/a.png"]));
    }

    #[test]
    fn staged_files_are_found_from_inside_a_relative_working_folder() {
        // The program runs in the working folder: a path relative to the app's folder would miss.
        let top = format!("craft-agent-staged-{}", std::process::id());
        let workdir = Path::new(&top).join("cli");
        let mut staged = Staged(None);
        let path = staged.write(&workdir, "mcp.json", b"{}").expect("staged");
        assert!(path.is_absolute(), "{}", path.display());
        assert!(path.is_file());
        drop(staged);
        let _ = std::fs::remove_dir_all(&top);
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn a_runs_folder_and_the_token_in_it_are_readable_only_by_the_person() {
        let workdir = std::env::temp_dir().join(format!("craft-agent-run-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&workdir);
        crate::tests::shared_folder(&workdir);
        let mut staged = Staged(None);
        let settings = staged.write(&workdir, "mcp.json", b"{}").expect("staged");
        crate::tests::assert_private(settings.parent().expect("folder"));
        crate::tests::assert_private(&settings);
        // A name that is taken is an error, and the file there stays as it is.
        assert_eq!(staged.write(&workdir, "mcp.json", b"other").expect_err("taken").kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&settings).ok().as_deref(), Some(b"{}".as_slice()));
        drop(staged);
        assert!(!settings.exists());
        let _ = std::fs::remove_dir_all(&workdir);
    }

    #[test]
    fn opencode_runs_on_a_server_of_its_own_when_it_can() {
        let dir = std::env::temp_dir();
        let turn = Turn {
            kind: CliKind::OpenCode,
            program: Path::new("opencode"),
            model: "deepseek/deepseek-flash",
            session: Some("ses_1"),
            prompt: "hi",
            system: "rules",
            app: "figcraft",
            app_name: "FigCraft",
            mcp_url: "http://127.0.0.1:1/mcp",
            mcp_token: "t",
            workdir: &dir,
            images: &[],
        };
        let args = |standalone: bool| {
            command(&turn, &[], Path::new("mcp.json"), standalone).get_args().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>()
        };
        let own = args(true);
        assert_eq!(own[..2], ["run", "--standalone"], "{own:?}");
        assert!(own.windows(2).any(|w| w == ["--agent", "figcraft"]));
        assert!(own.windows(2).any(|w| w == ["--session", "ses_1"]), "the conversation still resumes");
        assert!(!own.contains(&"hi".to_string()), "the request goes on standard input");
        let shared = args(false);
        assert!(!shared.contains(&"--standalone".to_string()), "an OpenCode without the flag would refuse it");
        assert_eq!(shared, own.iter().filter(|a| *a != "--standalone").cloned().collect::<Vec<_>>());
        let config = command(&turn, &[], Path::new("mcp.json"), true)
            .get_envs()
            .find(|(k, _)| *k == "OPENCODE_CONFIG_CONTENT")
            .and_then(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
            .expect("the config goes with the turn");
        let config: Value = serde_json::from_str(&config).expect("json");
        assert!(config.pointer("/agent/figcraft").is_some() && config.pointer("/mcp/figcraft/url").is_some());
    }

    #[test]
    fn the_standalone_flag_is_read_from_opencodes_help() {
        let v2 = "opencode run [message..]\n\nOptions:\n      --standalone  run on a server of its own  [boolean]\n      --server      server URL  [string]";
        assert!(lists_standalone(v2));
        assert!(lists_standalone("  -s, --standalone  [boolean]"));
        let v1 = "opencode run [message..]\n\nOptions:\n      --share   share the session  [boolean]\n      --attach  attach to a running server  [string]";
        assert!(!lists_standalone(v1));
        assert!(!lists_standalone("--standalone-ish"));
        assert!(!lists_standalone(""));
    }

    #[test]
    fn a_failed_standalone_question_is_asked_again() {
        // The first `run --help` fails (as when OpenCode couldn't start); the next one answers.
        let dir = std::env::temp_dir().join(format!("craft-agent-cli-probe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        #[cfg(windows)]
        let program = {
            let p = dir.join("opencode.cmd");
            let body = "@echo off\nif not exist \"%~dp0asked\" (\n  type nul > \"%~dp0asked\"\n  exit /b 1\n)\necho       --standalone  run on a server of its own\n";
            std::fs::write(&p, body.replace('\n', "\r\n")).expect("write");
            p
        };
        #[cfg(not(windows))]
        let program = {
            use std::os::unix::fs::PermissionsExt as _;
            let p = dir.join("opencode");
            let body = "#!/bin/sh\nd=$(dirname \"$0\")\nif [ ! -e \"$d/asked\" ]; then : > \"$d/asked\"; exit 1; fi\necho '      --standalone  run on a server of its own'\n";
            std::fs::write(&p, body).expect("write");
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).expect("chmod");
            p
        };
        let cancel = AtomicBool::new(false);
        let asked = || opencode_standalone(&program, &cancel, &start_thread).expect("its threads start");
        assert!(!asked(), "the failed question");
        assert!(asked(), "asked again, not remembered as missing");
        std::fs::remove_file(&program).expect("remove");
        assert!(asked(), "an answer is remembered");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A stand-in named like OpenCode that leaves a mark beside itself whenever it is started, in a
    /// folder of its own for the test `name`.
    fn marking(name: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("craft-agent-cli-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        #[cfg(windows)]
        let program = {
            let p = dir.join("opencode.cmd");
            std::fs::write(&p, "@type nul > \"%~dp0ran\"\r\n").expect("write");
            p
        };
        #[cfg(not(windows))]
        let program = {
            use std::os::unix::fs::PermissionsExt as _;
            let p = dir.join("opencode");
            std::fs::write(&p, "#!/bin/sh\n: > \"$(dirname \"$0\")/ran\"\n").expect("write");
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).expect("chmod");
            p
        };
        (program, dir)
    }

    /// When the system has no thread to give, the turn ends with that error and runs no program,
    /// whichever of its threads is the one that can't start. The ones already started end too.
    #[test]
    fn a_turn_without_its_threads_fails_and_starts_nothing() {
        let (program, dir) = marking("threadless");
        // Asked for its flags or started, this program would leave its mark. The other one doesn't
        // exist, so a turn that went on to start it would fail with that error instead.
        let missing = dir.join("no-such-program");
        for (kind, program, can_start) in [
            (CliKind::OpenCode, &program, 0),
            (CliKind::OpenCode, &program, 1),
            (CliKind::OpenCode, &program, 2),
            // Its own three threads start, and those of the question about its flags don't.
            (CliKind::OpenCode, &program, 3),
            (CliKind::OpenCode, &program, 4),
            (CliKind::Codex, &missing, 0),
            (CliKind::Codex, &missing, 1),
            (CliKind::Codex, &missing, 2),
        ] {
            let turn = Turn {
                kind,
                program,
                model: "",
                session: None,
                prompt: "hi",
                system: "rules",
                app: "figcraft",
                app_name: "FigCraft",
                mcp_url: "http://127.0.0.1:1/mcp",
                mcp_token: "t",
                workdir: &dir,
                images: &[],
            };
            let (ended_tx, ended) = channel::<()>();
            let left = std::cell::Cell::new(can_start);
            let start = move |work: Box<dyn FnOnce() + Send>| {
                if left.get() == 0 {
                    return Err(std::io::Error::other("no thread left"));
                }
                left.set(left.get() - 1);
                let ended = ended_tx.clone();
                start_thread(Box::new(move || {
                    work();
                    let _ = ended.send(());
                }))
            };
            let outcome = run_on(&turn, &mut |_| {}, &Arc::new(AtomicBool::new(false)), &start);
            assert!(outcome.error.as_ref().is_some_and(|e| e.contains("no thread left")), "{can_start} started: {:?}", outcome.error);
            for _ in 0..can_start {
                ended.recv_timeout(Duration::from_secs(20)).expect("a started thread ends");
            }
        }
        assert!(!dir.join("ran").exists(), "OpenCode was not even asked about its flags");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Stop pressed while the turn's threads start ends the turn before the program starts.
    #[test]
    fn stop_while_the_threads_start_starts_nothing() {
        let dir = std::env::temp_dir().join(format!("craft-agent-cli-stopped-late-{}", std::process::id()));
        // It doesn't exist, so a turn that went on to start it would fail instead of being stopped.
        let program = dir.join("no-such-program");
        let turn = Turn {
            kind: CliKind::Codex,
            program: &program,
            model: "",
            session: None,
            prompt: "hi",
            system: "rules",
            app: "figcraft",
            app_name: "FigCraft",
            mcp_url: "http://127.0.0.1:1/mcp",
            mcp_token: "t",
            workdir: &dir,
            images: &[],
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let pressed = Arc::clone(&cancel);
        let start = move |work: Box<dyn FnOnce() + Send>| {
            pressed.store(true, Ordering::Relaxed);
            start_thread(work)
        };
        let outcome = run_on(&turn, &mut |_| {}, &cancel, &start);
        assert!(outcome.stopped && outcome.error.is_none(), "{:?}", outcome.error);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stop_before_the_turn_starts_starts_nothing() {
        let (program, dir) = marking("stopped");
        let turn = Turn {
            kind: CliKind::OpenCode,
            program: &program,
            model: "",
            session: None,
            prompt: "hi",
            system: "rules",
            app: "figcraft",
            app_name: "FigCraft",
            mcp_url: "http://127.0.0.1:1/mcp",
            mcp_token: "t",
            workdir: &dir,
            images: &[],
        };
        let outcome = run(&turn, &mut |_| {}, &Arc::new(AtomicBool::new(true)));
        assert!(outcome.stopped, "stopped, not started");
        assert_eq!(outcome.error, None);
        assert!(!dir.join("ran").exists(), "OpenCode was not even asked about its flags");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn programs_start_without_a_console_window() {
        // `Command` can't report its creation flags, so the program tells whether its console has a
        // window on screen. Started as usual from a terminal it would share that terminal's visible
        // window, or get a new visible one when there is no terminal.
        let program =
            launcher_named("hidden", "probe.cmd", "@powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File \"%~dp0probe.ps1\"\n");
        let dir = program.parent().expect("dir").to_path_buf();
        let script = dir.join("probe.ps1");
        let body = r#"Add-Type -Name W -Namespace N -MemberDefinition '
[DllImport("kernel32.dll")] public static extern System.IntPtr GetConsoleWindow();
[DllImport("user32.dll")] public static extern bool IsWindowVisible(System.IntPtr h);'
$w = [N.W]::GetConsoleWindow()
"console=$w visible=$([N.W]::IsWindowVisible($w))"
"#;
        std::fs::write(&script, body.replace('\n', "\r\n")).expect("write");
        let out = output(&program, &[]).expect("the launcher ran");
        assert!(out.contains("console=") && out.contains("visible=False"), "no window on screen: {out}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An empty file that can be run (on Unix: with an execute bit).
    fn program_file(path: &Path) {
        std::fs::write(path, "").expect("write");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_plain_file_earlier_on_the_path_does_not_hide_the_program() {
        let root = std::env::temp_dir().join(format!("craft-agent-cli-exec-{}", std::process::id()));
        let (plain, bin) = (root.join("plain"), root.join("bin"));
        std::fs::create_dir_all(&plain).expect("dir");
        std::fs::create_dir_all(&bin).expect("dir");
        std::fs::write(plain.join("codex"), "notes").expect("write");
        program_file(&bin.join("codex"));
        let names = file_names(CliKind::Codex, false);
        assert_eq!(find_in([plain.clone(), bin.clone()], &names), Some(bin.join("codex")));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_package_manager_launcher_is_found_on_windows() {
        let root = std::env::temp_dir().join(format!("craft-agent-cli-locate-{}", std::process::id()));
        let (shims, native) = (root.join("pnpm"), root.join("native"));
        std::fs::create_dir_all(&shims).expect("dir");
        std::fs::create_dir_all(&native).expect("dir");
        for f in [shims.join("opencode.cmd"), shims.join("codex.cmd"), native.join("opencode.exe")] {
            program_file(&f);
        }
        let names = file_names(CliKind::OpenCode, true);
        assert_eq!(find_in([shims.clone()], &names), Some(shims.join("opencode.cmd")), "a launcher-only install");
        assert_eq!(find_in([shims.clone(), native.clone()], &names), Some(shims.join("opencode.cmd")), "the earlier folder wins");
        program_file(&shims.join("opencode.exe"));
        assert_eq!(find_in([shims.clone()], &names), Some(shims.join("opencode.exe")), "an .exe before a .cmd in one folder");
        assert_eq!(find_in([shims.clone()], &file_names(CliKind::Codex, true)), Some(shims.join("codex.cmd")), "Codex installed by pnpm or npm");
        program_file(&shims.join("claude.cmd"));
        assert_eq!(find_in([shims.clone()], &file_names(CliKind::ClaudeCode, true)), None, "its rules don't fit a batch command line");
        assert!(file_names(CliKind::OpenCode, false).iter().all(|n| !n.contains('.')), "no extension elsewhere");
        assert!(file_names(CliKind::Codex, false).iter().all(|n| !n.contains('.')), "no extension elsewhere");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn opencode_takes_the_request_on_its_input_through_a_launcher() {
        let dir = std::env::temp_dir();
        let long = "x".repeat(10_000);
        let mut turn = Turn {
            kind: CliKind::OpenCode,
            program: Path::new("C:/pnpm/opencode.cmd"),
            model: "",
            session: None,
            prompt: "first line\nsecond line",
            system: "rules",
            app: "figcraft",
            app_name: "FigCraft",
            mcp_url: "http://127.0.0.1:1/mcp",
            mcp_token: "t",
            workdir: &dir,
            images: &[],
        };
        let args =
            |t: &Turn<'_>| command(t, &[], Path::new("mcp.json"), false).get_args().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>();
        assert!(!args(&turn).iter().any(|a| a.contains('\n')), "a batch launcher can't pass a line break");
        turn.prompt = &long;
        assert!(!args(&turn).iter().any(|a| a.len() >= long.len()), "nor a command line that long");
        turn.program = Path::new("C:/bin/opencode.exe");
        assert!(!args(&turn).iter().any(|a| a.len() >= long.len()), "the program itself reads it from its input too");
    }

    #[test]
    fn codex_takes_the_request_on_its_input_through_a_launcher() {
        let dir = std::env::temp_dir();
        let mut turn = Turn {
            kind: CliKind::Codex,
            program: Path::new("C:/pnpm/codex.cmd"),
            model: "",
            session: None,
            prompt: "first line\nsecond line",
            system: "rules\nmore rules",
            app: "figcraft",
            app_name: "FigCraft",
            mcp_url: "http://127.0.0.1:1/mcp",
            mcp_token: "t",
            workdir: &dir,
            images: &[],
        };
        let args =
            |t: &Turn<'_>| command(t, &[], Path::new("mcp.json"), false).get_args().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>();
        let first = args(&turn);
        assert!(!first.iter().any(|a| a.contains('\n')), "a batch launcher can't pass a line break");
        assert!(first.ends_with(&["--".to_string(), "-".to_string()]), "{first:?}");
        assert_eq!(request(&turn), "rules\nmore rules\n\n---\n\nfirst line\nsecond line", "the first turn carries the rules");
        turn.session = Some("th-1");
        let resumed = args(&turn);
        assert!(resumed.ends_with(&["--".to_string(), "-".to_string()]), "{resumed:?}");
        assert_eq!(request(&turn), "first line\nsecond line");
        turn.program = Path::new("C:/bin/codex.exe");
        assert!(args(&turn).ends_with(&["--".to_string(), "-".to_string()]), "the program itself reads it from its input too");
    }

    /// A launcher named `file`, in a folder of its own, written from `body`.
    #[cfg(windows)]
    fn launcher_named(name: &str, file: &str, body: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("craft-agent-cli-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join(file);
        std::fs::write(&path, body.replace('\n', "\r\n")).expect("write");
        path
    }

    /// A launcher named like OpenCode's, in a folder of its own, written from `body`. It answers
    /// the `run --help` question a turn asks first ([`opencode_standalone`]) without running `body`.
    #[cfg(windows)]
    fn launcher(name: &str, body: &str) -> PathBuf {
        launcher_named(name, "opencode.cmd", &format!("@if \"%2\"==\"--help\" exit /b 0\n{body}"))
    }

    #[cfg(windows)]
    #[test]
    fn a_codex_launcher_receives_the_rules_and_the_whole_request() {
        // Writes its arguments and its input where the test can read them.
        let program = launcher_named("codex-input", "codex.cmd", "@echo %* > \"%~dp0args.txt\"\n@findstr \"^\" > \"%~dp0got.txt\"\n");
        let dir = program.parent().expect("dir").to_path_buf();
        let prompt = "make a card & a \"button\" at 100%\nthen a second line";
        let turn = Turn {
            kind: CliKind::Codex,
            program: &program,
            model: "",
            session: None,
            prompt,
            system: "rules\nmore rules",
            app: "figcraft",
            app_name: "FigCraft",
            mcp_url: "http://127.0.0.1:1/mcp",
            mcp_token: "t",
            workdir: &dir,
            images: &[],
        };
        let outcome = run(&turn, &mut |_| {}, &Arc::new(AtomicBool::new(false)));
        assert_eq!(outcome.error, None);
        let got = std::fs::read_to_string(dir.join("got.txt")).expect("the launcher ran");
        assert_eq!(got.lines().collect::<Vec<_>>(), request(&turn).lines().collect::<Vec<_>>());
        let args = std::fs::read_to_string(dir.join("args.txt")).expect("the launcher ran");
        assert!(args.contains("read-only") && args.trim_end().ends_with("-- -"), "{args}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn a_codex_that_cant_load_its_config_shows_why() {
        let program = launcher_named(
            "codex-config",
            "codex.cmd",
            "@echo Error: failed to load bootstrap configuration 1>&2\n@echo. 1>&2\n@echo Caused by: 1>&2\n@echo     url is not supported for stdio 1>&2\n@echo     in `mcp_servers.figcraft` 1>&2\n@exit /b 1\n",
        );
        let dir = program.parent().expect("dir").to_path_buf();
        let turn = Turn {
            kind: CliKind::Codex,
            program: &program,
            model: "",
            session: None,
            prompt: "hi",
            system: "rules",
            app: "figcraft",
            app_name: "FigCraft",
            mcp_url: "http://127.0.0.1:1/mcp",
            mcp_token: "t",
            workdir: &dir,
            images: &[],
        };
        let outcome = run(&turn, &mut |_| {}, &Arc::new(AtomicBool::new(false)));
        assert_eq!(
            outcome.error.as_deref(),
            Some("Codex: failed to load bootstrap configuration: url is not supported for stdio in `mcp_servers.figcraft`")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn a_launcher_receives_the_whole_request() {
        let program = launcher("input", "@findstr \"^\" > \"%~dp0got.txt\"\n");
        let dir = program.parent().expect("dir").to_path_buf();
        let prompt = format!("make a card & a \"button\" at 100%\n{}", "y".repeat(9_000));
        let turn = Turn {
            kind: CliKind::OpenCode,
            program: &program,
            model: "",
            session: None,
            prompt: &prompt,
            system: "rules",
            app: "figcraft",
            app_name: "FigCraft",
            mcp_url: "http://127.0.0.1:1/mcp",
            mcp_token: "t",
            workdir: &dir,
            images: &[],
        };
        let outcome = run(&turn, &mut |_| {}, &Arc::new(AtomicBool::new(false)));
        assert_eq!(outcome.error, None);
        let got = std::fs::read_to_string(dir.join("got.txt")).expect("the launcher ran");
        assert_eq!(got.lines().collect::<Vec<_>>(), prompt.lines().collect::<Vec<_>>());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn stop_ends_what_a_launcher_started() {
        // The launcher waits on one program of its own, which leaves a mark if it outlives Stop.
        let program = launcher(
            "stop",
            "@powershell -NoProfile -NonInteractive -Command \"Start-Sleep -Seconds 4; Set-Content -LiteralPath '%~dp0late.txt' -Value late\"\n",
        );
        let dir = program.parent().expect("dir").to_path_buf();
        let turn = Turn {
            kind: CliKind::OpenCode,
            program: &program,
            model: "",
            session: None,
            prompt: "go",
            system: "rules",
            app: "figcraft",
            app_name: "FigCraft",
            mcp_url: "http://127.0.0.1:1/mcp",
            mcp_token: "t",
            workdir: &dir,
            images: &[],
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let later = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(2));
            later.store(true, Ordering::Relaxed);
        });
        assert!(run(&turn, &mut |_| {}, &cancel).stopped);
        // test/sleep: allow(a program that outlived Stop leaves its mark only after this time)
        std::thread::sleep(Duration::from_secs(4));
        assert!(!dir.join("late.txt").exists(), "the program the launcher started kept running");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn stop_ends_what_the_program_started() {
        // The program starts a helper of its own that leaves a mark if it outlives Stop.
        let dir = std::env::temp_dir().join(format!("craft-agent-cli-group-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let program = {
            use std::os::unix::fs::PermissionsExt as _;
            let p = dir.join("opencode");
            let body = "#!/bin/sh\nd=$(dirname \"$0\")\ncase \"$2\" in --help) exit 0;; esac\n(sleep 4; : > \"$d/late\") &\nwait\n";
            std::fs::write(&p, body).expect("write");
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).expect("chmod");
            p
        };
        let turn = Turn {
            kind: CliKind::OpenCode,
            program: &program,
            model: "",
            session: None,
            prompt: "go",
            system: "rules",
            app: "figcraft",
            app_name: "FigCraft",
            mcp_url: "http://127.0.0.1:1/mcp",
            mcp_token: "t",
            workdir: &dir,
            images: &[],
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let later = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(1));
            later.store(true, Ordering::Relaxed);
        });
        assert!(run(&turn, &mut |_| {}, &cancel).stopped);
        // test/sleep: allow(a helper that outlived Stop leaves its mark only after this time)
        std::thread::sleep(Duration::from_secs(5));
        assert!(!dir.join("late").exists(), "the helper the program started kept running");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Runs the Codex installed on this computer, signed in, through the launcher pnpm or npm
    /// installed: `cargo test -p craft-agent --lib real_codex -- --ignored`.
    #[cfg(windows)]
    #[test]
    #[ignore = "needs Codex installed by pnpm or npm and signed in"]
    fn real_codex_signs_in_and_answers_a_multi_line_request_through_its_launcher() {
        let status = status(CliKind::Codex);
        let Status::Ready(program) = status else { panic!("Codex is not ready: {status:?}") };
        assert!(program.extension().is_some_and(|e| e.eq_ignore_ascii_case("cmd")), "not a launcher: {}", program.display());
        eprintln!("signed in; launcher: {}", program.display());
        let dir = std::env::temp_dir().join(format!("craft-agent-cli-real-codex-{}", std::process::id()));
        let mut turn = Turn {
            kind: CliKind::Codex,
            program: &program,
            model: "",
            session: None,
            prompt: "Reply with the two words on the next two lines, joined by one space, and nothing else:\nALPHA\nBRAVO",
            system: "This is a test of a Craft app.\nAnswer briefly; \"quotes\" & 100% stay as they are.",
            app: "figcraft",
            app_name: "FigCraft",
            mcp_url: "http://127.0.0.1:1/mcp",
            mcp_token: "t",
            workdir: &dir,
            images: &[],
        };
        let mut text = String::new();
        let first = run(&turn, &mut |t| text.push_str(t), &Arc::new(AtomicBool::new(false)));
        assert_eq!(first.error, None);
        assert!(text.contains("ALPHA BRAVO"), "{text:?}");
        let session = first.session.expect("a session to resume");
        turn.session = Some(&session);
        turn.prompt = "Which word came first?\nAnswer with that one word.";
        let mut again = String::new();
        let second = run(&turn, &mut |t| again.push_str(t), &Arc::new(AtomicBool::new(false)));
        assert_eq!(second.error, None);
        assert!(again.contains("ALPHA"), "{again:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn antigravity_models_parse_into_unique_base_ids_and_clean_labels() {
        let raw = "\
Fetching models...
gemini-helium-low\tGemini Helium (Low)
gemini-helium-medium\tGemini Helium (Medium)
gemini-helium-high\tGemini Helium (High)
gemini-pro-orchestrator-neon\tOrchestrator (Neon)
bad slug with spaces\tIgnored
\tMissing slug
claude-opus-5-5-xhigh\tClaude Opus 5.5 (XHigh)
";
        assert_eq!(
            parse_antigravity_models(raw),
            vec![
                ("gemini-helium".to_string(), "Gemini Helium".to_string()),
                ("gemini-pro-orchestrator-neon".to_string(), "Orchestrator (Neon)".to_string()),
                ("claude-opus-5-5".to_string(), "Claude Opus 5.5".to_string()),
            ]
        );
    }

    #[test]
    fn split_antigravity_model_separates_known_effort_suffixes() {
        assert_eq!(split_antigravity_model("gemini-helium-xhigh"), ("gemini-helium", Some("xhigh")));
        assert_eq!(split_antigravity_model("gemini-4-carbon-high"), ("gemini-4-carbon", Some("high")));
        assert_eq!(split_antigravity_model("gemini-4-carbon-medium"), ("gemini-4-carbon", Some("medium")));
        assert_eq!(split_antigravity_model("gemini-4-carbon-low"), ("gemini-4-carbon", Some("low")));
        assert_eq!(split_antigravity_model("gemini-pro-orchestrator-neon"), ("gemini-pro-orchestrator-neon", None));
        assert_eq!(split_antigravity_model("-high"), ("-high", None));
    }

    #[test]
    fn model_display_name_formats_known_and_fallback_antigravity_models() {
        assert_eq!(model_display_name(CliKind::Antigravity, "gemini-4-neon-high"), "Gemini Neon");
        assert_eq!(model_display_name(CliKind::Antigravity, "gemini-pro-orchestrator"), "Orchestrator (Carbon)");
        assert_eq!(model_display_name(CliKind::Antigravity, "claude-haiku-5-5-medium"), "Claude Haiku 5.5");
        assert_eq!(model_display_name(CliKind::Antigravity, ""), "");
        assert_eq!(model_display_name(CliKind::ClaudeCode, "sonnet"), "sonnet");
    }

    #[test]
    fn antigravity_command_uses_acp_process_per_session_without_telemetry_flag() {
        let dir = std::env::temp_dir();
        let turn = Turn {
            kind: CliKind::Antigravity,
            program: Path::new("agy"),
            model: "gemini-helium-high",
            session: None,
            prompt: "hi",
            system: "rules",
            app: "figcraft",
            app_name: "FigCraft",
            mcp_url: "http://127.0.0.1:1/mcp",
            mcp_token: "secret",
            workdir: &dir,
            images: &[],
        };
        let args: Vec<String> = command(&turn, &[], Path::new(""), false).get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(args, ["acp", "--process-per-session"]);
        assert!(!args.iter().any(|a| a.contains("telemetry")));
    }
}
