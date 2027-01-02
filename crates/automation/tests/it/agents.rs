//! Agents in the open window: the launcher's switch, the connection file, the link host and the
//! Agents page.

use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use craft_automation::agents::AgentLinkStatus;
use craft_automation::agents::{
    AgentLink, AgentSettings, AgentSwitch, CONNECTION_FILE, Connection, LinkProblem, PROBE_TIMEOUT, TOKEN_FILE, agents_allowed, probe,
    publish_connection_if_absent, read_connection, remove_connection, remove_stale_connection, write_connection,
};
use craft_automation::client::ControlClient;
use craft_automation::server;
use craft_automation::ui::agents::AgentsPage;
use craft_host::{AppInfo, Host, InlineJobs, ManualJobs, PickId, Picked, ScriptedFiles};
use craft_testkit::port::ReservedPort;
use craft_ui::contract::Role;
use craft_ui::patterns::preferences::SettingsDraft;
use craft_ui::runtime::windows::WindowHost;
use craft_ui::testing::Fixture;
use craft_ui::testing::trial;
use egui::Context;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

fn temp_dir(tag: &str) -> tempfile::TempDir {
    tempfile::Builder::new().prefix(&format!("craft-agents-{tag}-")).tempdir().expect("a temp dir")
}

/// The watch thread's poll clock, driven by the test: [`Self::poll`] lets one poll run and returns once the thread has
/// finished it and waits for the next.
struct Ticks {
    tick: mpsc::SyncSender<()>,
    waiting: mpsc::Receiver<()>,
}

impl Ticks {
    /// The clock and the `tick` to give [`AgentSwitch::watch_with`].
    fn new() -> (Self, impl FnMut() -> bool + Send + 'static) {
        let (tick, ticks) = mpsc::sync_channel(0);
        let (waits, waiting) = mpsc::channel();
        let wait = move || {
            let _ = waits.send(());
            ticks.recv().is_ok()
        };
        (Self { tick, waiting }, wait)
    }

    /// Blocks until the watch thread waits for its next poll; `false` once the thread has ended.
    fn waiting(&self) -> bool {
        // A hang guard only: the thread answers at once, so the limit is never reached by a run that works.
        match self.waiting.recv_timeout(Duration::from_secs(60)) {
            Ok(()) => true,
            Err(mpsc::RecvTimeoutError::Disconnected) => false,
            Err(mpsc::RecvTimeoutError::Timeout) => panic!("the watch thread hung"),
        }
    }

    /// Runs one poll; `false` when the thread ended in it instead of waiting for the next one.
    fn poll(&self) -> bool {
        self.tick.send(()).unwrap();
        self.waiting()
    }
}

/// With the `AI-MCP` flag only the launcher's switch decides; without it the app's earlier consent.
#[trial]
fn with_the_flag_only_the_launchers_switch_lets_agents_in() {
    assert!(agents_allowed(false, false, true), "without the flag, the app's earlier consent");
    assert!(!agents_allowed(false, true, false), "the launcher's list means nothing without the flag");
    assert!(agents_allowed(true, true, false));
    assert!(!agents_allowed(true, false, true), "no second switch in the app");
    assert!(AgentSwitch::fixed(true, true).allows(false));
    assert!(!AgentSwitch::fixed(false, true).allows(false));
}

/// The switch follows the launcher's list at the next poll, wakes the app once per change rather than once per poll,
/// and its thread ends at the first poll after the last clone is dropped.
#[trial]
fn the_switch_wakes_once_per_change() {
    let launcher = Arc::new(AtomicBool::new(false));
    let probes = Arc::new(AtomicUsize::new(0));
    let wakes = Arc::new(AtomicUsize::new(0));
    let probe = {
        let (launcher, probes) = (launcher.clone(), probes.clone());
        move || {
            probes.fetch_add(1, Ordering::Relaxed);
            launcher.load(Ordering::Relaxed)
        }
    };
    let wake = {
        let wakes = wakes.clone();
        move || {
            wakes.fetch_add(1, Ordering::Relaxed);
        }
    };
    let (ticks, tick) = Ticks::new();
    let switch = AgentSwitch::watch_with(true, probe, tick, wake);
    let clone = switch.clone();
    assert!(ticks.waiting());
    assert!(!switch.launcher());
    assert_eq!(probes.load(Ordering::Relaxed), 1, "asked once at the start");

    launcher.store(true, Ordering::Relaxed);
    assert!(ticks.poll());
    assert!(clone.launcher(), "the switch follows the launcher");
    assert!(switch.allows(false));
    // Many polls with nothing changed.
    for _ in 0..10 {
        assert!(ticks.poll());
    }
    assert_eq!(probes.load(Ordering::Relaxed), 12, "one probe per poll");
    assert_eq!(wakes.load(Ordering::Relaxed), 1, "one wake per change, not per poll");
    launcher.store(false, Ordering::Relaxed);
    assert!(ticks.poll());
    assert!(!switch.launcher());
    assert_eq!(wakes.load(Ordering::Relaxed), 2, "one wake per change, not per poll");

    drop(switch);
    assert!(ticks.poll(), "a clone keeps the watch");
    drop(clone);
    // The thread probes once more, sees the switch gone and ends, so nothing probes after it.
    assert!(!ticks.poll(), "the watch ended with the last switch");
    assert_eq!(probes.load(Ordering::Relaxed), 15, "one probe per poll, the last one before the watch ended");
    assert_eq!(wakes.load(Ordering::Relaxed), 2);
}

/// A published connection reads back in its documented shape, and only the process that wrote it removes it.
#[trial]
fn a_published_connection_reads_back_and_only_its_writer_removes_it() {
    let dir = temp_dir("conn");
    let dir = dir.path();
    assert_eq!(read_connection(dir).unwrap(), None, "no file");
    let c = Connection::new(7878, dir.join(TOKEN_FILE), "MyApp 1.2.3");
    write_connection(dir, &c).unwrap();
    assert_eq!(read_connection(dir).unwrap(), Some(c.clone()));
    assert_eq!(c.addr(), "127.0.0.1:7878");
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join(CONNECTION_FILE)).unwrap()).unwrap();
    let mut keys: Vec<_> = v.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    assert_eq!(keys, ["app", "pid", "port", "tokenFile", "version"]);
    assert_eq!((v["version"].as_u64(), v["port"].as_u64(), v["app"].as_str()), (Some(1), Some(7878), Some("MyApp 1.2.3")));

    remove_connection(dir, c.pid.wrapping_add(1));
    assert!(dir.join(CONNECTION_FILE).is_file(), "another process's file stays");
    remove_connection(dir, c.pid);
    assert!(!dir.join(CONNECTION_FILE).exists());
}

/// Publishing only when absent writes a missing file, keeps a file another instance published, keeps a file that
/// does not read as a connection, leaves no temporary file and reports a folder it cannot use.
#[trial]
fn publishing_if_absent_preserves_a_connection_published_after_the_read() {
    let dir = temp_dir("conn-absent");
    let dir = dir.path().join("settings");
    let first = Connection::new(7878, dir.join(TOKEN_FILE), "first");
    assert!(publish_connection_if_absent(&dir, &first).unwrap());
    assert_eq!(read_connection(&dir).unwrap(), Some(first.clone()));
    remove_connection(&dir, first.pid);
    assert_eq!(read_connection(&dir).unwrap(), None);

    let newer = Connection::new(7979, dir.join(TOKEN_FILE), "newer");
    write_connection(&dir, &newer).unwrap();
    let bytes = std::fs::read(dir.join(CONNECTION_FILE)).unwrap();
    assert!(!publish_connection_if_absent(&dir, &first).unwrap());
    assert_eq!(std::fs::read(dir.join(CONNECTION_FILE)).unwrap(), bytes);
    assert_eq!(read_connection(&dir).unwrap(), Some(newer));
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "temporary files are removed");

    std::fs::remove_file(dir.join(CONNECTION_FILE)).unwrap();
    std::fs::write(dir.join(CONNECTION_FILE), b"invalid connection").unwrap();
    assert!(!publish_connection_if_absent(&dir, &first).unwrap());
    assert_eq!(std::fs::read(dir.join(CONNECTION_FILE)).unwrap(), b"invalid connection");

    let blocked = dir.join(CONNECTION_FILE).join("not-a-folder");
    assert!(publish_connection_if_absent(&blocked, &first).is_err());
}

/// A damaged, foreign or port-0 file reads as none; a directory in its place is an error and is left alone; a file
/// nobody listens on is removed as stale and a live one kept.
#[trial]
fn a_damaged_foreign_or_stale_connection_file_counts_as_none() {
    let dir = temp_dir("bad-conn");
    let dir = dir.path();
    for text in [
        &b""[..],
        b"{not json",
        b"[]",
        br#"{"version":2,"pid":1,"port":7878,"tokenFile":"t","app":"x"}"#,
        br#"{"version":1,"pid":1,"port":0,"tokenFile":"t","app":"x"}"#,
        b"\xff\xfe not utf-8",
    ] {
        std::fs::write(dir.join(CONNECTION_FILE), text).unwrap();
        assert_eq!(read_connection(dir).unwrap(), None, "{}", String::from_utf8_lossy(text));
        remove_stale_connection(dir);
        assert!(!dir.join(CONNECTION_FILE).exists(), "an unreadable file is not a connection");
    }

    std::fs::create_dir(dir.join(CONNECTION_FILE)).unwrap();
    assert!(read_connection(dir).is_err());
    remove_stale_connection(dir);
    assert!(dir.join(CONNECTION_FILE).is_dir(), "anything but a regular file is left alone");
    std::fs::remove_dir(dir.join(CONNECTION_FILE)).unwrap();

    let reserved = reserved_port();
    let port = reserved.port();
    let live = reserved.listen().unwrap();
    write_connection(dir, &Connection { pid: 1, ..Connection::new(port, dir.join(TOKEN_FILE), "x") }).unwrap();
    remove_stale_connection(dir);
    assert!(dir.join(CONNECTION_FILE).is_file(), "something listens on {port}");
    drop(live);
    remove_stale_connection(dir);
    assert!(!dir.join(CONNECTION_FILE).exists(), "nothing listens on {port}");
}

fn host() -> WindowHost {
    WindowHost::of(&Context::default())
}

/// A link over the settings folder `dir` whose file work runs inside each sync, so a test reads its result at once.
fn link_in(dir: &std::path::Path, app: &str) -> AgentLink {
    AgentLink::new(Some(dir.to_path_buf()), app).jobs(Arc::new(InlineJobs))
}

/// A link over the settings folder `dir` whose file work waits until the test runs it.
fn held_link(dir: &std::path::Path) -> (AgentLink, Arc<ManualJobs>) {
    let jobs = Arc::new(ManualJobs::new());
    (AgentLink::new(Some(dir.to_path_buf()), "x").jobs(jobs.clone()), jobs)
}

fn on(port: u32) -> AgentSettings {
    let mut s = AgentSettings::default();
    s.control_port = port;
    s
}

/// A port nothing listens on, which no other test or program gets while the value lives.
fn reserved_port() -> ReservedPort {
    ReservedPort::new().unwrap()
}

/// Off publishes nothing; on publishes the port and this process, and something answers there; a folder-only
/// change keeps the port and gives no new channel; off removes the file and frees the port.
#[trial]
fn turning_agents_on_publishes_a_reachable_connection_and_off_removes_it() {
    let dir = temp_dir("link");
    let reserved = reserved_port();
    let wanted = on(u32::from(reserved.port()));
    let host = host();
    let mut link = link_in(dir.path(), "MyApp 1.0");
    let off = link.sync(None, &host);
    assert!(off.requests.is_none() && !off.stopped && !off.changed);
    assert_eq!(read_connection(dir.path()).unwrap(), None);

    let started = link.sync(Some(&wanted), &host);
    assert!(started.requests.is_some() && started.changed, "{:?}", link.status());
    let port = link.status().port.expect("listening");
    assert_eq!(port, reserved.port());
    let c = read_connection(dir.path()).unwrap().expect("published");
    assert_eq!((c.port, c.pid, c.app.as_str()), (port, std::process::id(), "MyApp 1.0"));
    assert!(probe(port, PROBE_TIMEOUT));
    let token = std::fs::read_to_string(dir.path().join(TOKEN_FILE)).unwrap();

    let mut folders = wanted;
    folders.read_root = "/in".into();
    let kept = link.sync(Some(&folders), &host);
    assert!(kept.requests.is_none() && !kept.stopped && kept.changed, "a folder change keeps the server");
    assert_eq!(link.status().port, Some(port));
    assert_eq!(std::fs::read_to_string(dir.path().join(TOKEN_FILE)).unwrap(), token);

    let stopped = link.sync(None, &host);
    assert!(stopped.stopped && stopped.changed);
    assert_eq!(link.status().port, None);
    assert!(!dir.path().join(CONNECTION_FILE).exists());
    reserved.listen().expect("the port is free");
}

/// Sync leaves every file to the jobs: a start writes nothing before they run and is taken in by the sync after them,
/// and a stop frees the port at once and leaves the connection file's removal to them.
#[trial]
fn sync_leaves_the_files_to_the_jobs() {
    let dir = temp_dir("link-jobs");
    let reserved = reserved_port();
    let wanted = on(u32::from(reserved.port()));
    let host = host();
    let (mut link, jobs) = held_link(dir.path());
    let asked = link.sync(Some(&wanted), &host);
    assert!(asked.changed && asked.requests.is_none());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0, "sync wrote a file on the calling thread");
    assert!(link.status().starting && link.status().port.is_none());
    assert!(!link.sync(Some(&wanted), &host).changed, "nothing new while the start waits");

    jobs.run_all();
    let started = link.sync(Some(&wanted), &host);
    assert!(started.changed && started.requests.is_some(), "{:?}", link.status());
    assert!(!link.status().starting);
    let port = link.status().port.expect("listening");
    assert_eq!(read_connection(dir.path()).unwrap().expect("published").port, port);

    assert!(link.sync(None, &host).stopped);
    reserved.listen().expect("the port is free before the jobs run");
    assert!(dir.path().join(CONNECTION_FILE).exists(), "sync removed the file on the calling thread");
    jobs.run_all();
    assert!(!dir.path().join(CONNECTION_FILE).exists());
}

/// A start the settings have overtaken gives the app nothing and leaves nothing behind, whether it had run or not: the
/// port is free for the next start, and the connection file names the last server asked for.
#[trial]
fn an_overtaken_start_leaves_nothing_behind() {
    let dir = temp_dir("link-overtaken");
    let reserved = reserved_port();
    let port = reserved.port();
    let host = host();
    let (mut link, jobs) = held_link(dir.path());
    // Turned off before it ran.
    link.sync(Some(&on(0)), &host);
    link.sync(None, &host);
    jobs.run_all();
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0, "a start that was turned off wrote a file");
    // It failed, and no sync has taken that in.
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    link.sync(Some(&on(u32::from(taken.local_addr().unwrap().port()))), &host);
    jobs.run_all();
    link.sync(None, &host);
    assert_eq!(link.status(), &AgentLinkStatus::default(), "the failure of a start that was turned off is shown");

    // It ran, and no sync has taken it in.
    link.sync(Some(&on(u32::from(port))), &host);
    jobs.run_all();
    assert_eq!(read_connection(dir.path()).unwrap().expect("published").port, port);
    let off = link.sync(None, &host);
    assert!(off.requests.is_none() && !off.stopped, "the app never had that server");
    assert_eq!(link.status(), &AgentLinkStatus::default());

    // Asked for again, then for any port, before the jobs run.
    link.sync(Some(&on(u32::from(port))), &host);
    link.sync(Some(&on(0)), &host);
    jobs.run_all();
    let last = link.sync(Some(&on(0)), &host);
    assert!(last.requests.is_some(), "{:?}", link.status());
    assert_eq!(read_connection(dir.path()).unwrap().expect("published").port, link.status().port.expect("listening"));

    // The same port right after a start on it that was overtaken.
    link.sync(Some(&on(u32::from(port))), &host);
    jobs.run_all();
    link.sync(None, &host);
    link.sync(Some(&on(u32::from(port))), &host);
    jobs.run_all();
    assert!(link.sync(Some(&on(u32::from(port))), &host).requests.is_some(), "{:?}", link.status());
    assert_eq!(read_connection(dir.path()).unwrap().expect("published").port, port);
}

/// A setting that is not the port leaves a start alone, whether it waits or has published its server.
#[trial]
fn another_setting_keeps_the_start_under_way() {
    let dir = temp_dir("link-start-kept");
    let host = host();
    let (mut link, jobs) = held_link(dir.path());
    let mut wanted = on(0);
    link.sync(Some(&wanted), &host);
    wanted.read_root = "in".to_owned();
    assert!(link.sync(Some(&wanted), &host).changed);
    assert!(link.status().starting);
    jobs.run_all();
    let published = read_connection(dir.path()).unwrap().expect("published").port;
    wanted.write_root = "out".to_owned();
    assert!(link.sync(Some(&wanted), &host).requests.is_some(), "the published server was given up: {:?}", link.status());
    assert_eq!(link.status().port, Some(published));
    assert_eq!(jobs.waiting(), 0, "a second start was asked for");
}

/// What the app notes while a start waits stays shown after the start succeeds, until the settings change.
#[trial]
fn an_app_note_outlasts_the_start_it_was_made_during() {
    let dir = temp_dir("link-note");
    let host = host();
    let (mut link, jobs) = held_link(dir.path());
    link.sync(Some(&on(0)), &host);
    link.note(LinkProblem::App("no such folder".to_owned()));
    jobs.run_all();
    assert!(link.sync(Some(&on(0)), &host).requests.is_some());
    assert_eq!(link.status().problem, Some(LinkProblem::App("no such folder".to_owned())), "the start hid the app's note");
    link.sync(None, &host);
    assert_eq!(link.status().problem, None);
}

/// A stopped server's removal that runs late keeps the file of another link that took its port in the meantime.
#[trial]
fn a_late_removal_keeps_the_file_of_the_next_server_on_the_port() {
    let dir = temp_dir("link-late-removal");
    let reserved = reserved_port();
    let port = reserved.port();
    let host = host();
    let (mut first, jobs) = held_link(dir.path());
    first.sync(Some(&on(u32::from(port))), &host);
    jobs.run_all();
    assert!(first.sync(Some(&on(u32::from(port))), &host).requests.is_some(), "{:?}", first.status());
    assert!(first.sync(None, &host).stopped);

    let mut second = link_in(dir.path(), "second");
    assert!(second.sync(Some(&on(u32::from(port))), &host).requests.is_some(), "{:?}", second.status());
    jobs.run_all();
    let published = read_connection(dir.path()).unwrap().expect("the first link removed the second one's file");
    assert_eq!(published.port, port);
    drop(second);
    assert!(!dir.path().join(CONNECTION_FILE).exists());
}

/// The same when the other link reaches the folder by another path.
#[cfg(unix)]
#[trial]
fn a_late_removal_keeps_the_next_file_behind_a_linked_folder() {
    let dir = temp_dir("link-late-removal-alias");
    let (folder, alias) = (dir.path().join("settings"), dir.path().join("alias"));
    std::fs::create_dir(&folder).unwrap();
    std::os::unix::fs::symlink(&folder, &alias).unwrap();
    let reserved = reserved_port();
    let port = reserved.port();
    let host = host();
    let (mut first, jobs) = held_link(&folder);
    first.sync(Some(&on(u32::from(port))), &host);
    jobs.run_all();
    assert!(first.sync(Some(&on(u32::from(port))), &host).requests.is_some(), "{:?}", first.status());
    assert!(first.sync(None, &host).stopped);
    let mut second = link_in(&alias, "second");
    assert!(second.sync(Some(&on(u32::from(port))), &host).requests.is_some(), "{:?}", second.status());
    jobs.run_all();
    assert_eq!(read_connection(&folder).unwrap().expect("the first link removed the second one's file").port, port);
}

/// Closing the app finishes the file work that waits: the connection file of a server that ran is gone, also when a
/// stop or a new start had not reached the jobs yet.
#[trial]
fn dropping_the_link_finishes_the_waiting_file_work() {
    for last in [Some(on(0)), None] {
        let dir = temp_dir("link-drop-waiting");
        let host = host();
        let (mut link, jobs) = held_link(dir.path());
        link.sync(Some(&on(0)), &host);
        jobs.run_all();
        assert!(link.sync(Some(&on(0)), &host).requests.is_some());
        assert!(dir.path().join(CONNECTION_FILE).exists());
        link.sync(last.as_ref(), &host);
        drop(link);
        assert!(!dir.path().join(CONNECTION_FILE).exists(), "the removal was dropped with the link: {last:?}");
    }
}

/// The jobs ask for a frame when their result changes what the link shows, and for none when a check finds the
/// connection file in place or fails as the last one did.
#[trial]
fn a_result_that_changes_nothing_asks_for_no_frame() {
    let dir = temp_dir("link-frames");
    let ctx = Context::default();
    let frames = Arc::new(AtomicUsize::new(0));
    let seen = frames.clone();
    ctx.set_repaint_observer(move |_| {
        seen.fetch_add(1, Ordering::Relaxed);
    });
    let host = WindowHost::of(&ctx);
    let (link, jobs) = held_link(dir.path());
    let mut link = link.retry_after(Duration::ZERO);
    let frames_of_a_run = |link: &mut AgentLink| {
        link.sync(Some(&on(0)), &host);
        frames.store(0, Ordering::Relaxed);
        assert_eq!(jobs.run_all(), 1, "each sync asks for one piece of work");
        frames.load(Ordering::Relaxed)
    };
    assert!(frames_of_a_run(&mut link) > 0, "a server started");
    assert!(link.sync(Some(&on(0)), &host).requests.is_some());
    assert_eq!(frames_of_a_run(&mut link), 0, "the connection file is there");

    std::fs::remove_file(dir.path().join(CONNECTION_FILE)).unwrap();
    std::fs::remove_file(dir.path().join(TOKEN_FILE)).unwrap();
    assert!(frames_of_a_run(&mut link) > 0, "the connection can't be published");
    assert_eq!(frames_of_a_run(&mut link), 0, "it still can't, for the same reason");
    assert!(matches!(link.status().problem, Some(LinkProblem::Publish(_))), "{:?}", link.status());
}

/// A frame before a failed start's retry is due asks again for the frame that runs it, so an idle window retries.
#[trial]
fn an_early_frame_keeps_the_retry_scheduled() {
    let dir = temp_dir("link-retry-frame");
    let ctx = Context::default();
    let later = Arc::new(AtomicUsize::new(0));
    let seen = later.clone();
    ctx.set_repaint_observer(move |info| {
        if !info.delay.is_zero() {
            seen.fetch_add(1, Ordering::Relaxed);
        }
    });
    let host = WindowHost::of(&ctx);
    let mut link = link_in(dir.path(), "x").retry_after(Duration::from_secs(24 * 3600));
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let wanted = on(u32::from(taken.local_addr().unwrap().port()));
    link.sync(Some(&wanted), &host);
    assert!(matches!(link.status().problem, Some(LinkProblem::Listen { .. })), "{:?}", link.status());
    later.store(0, Ordering::Relaxed);
    assert!(!link.sync(Some(&wanted), &host).changed);
    assert_eq!(later.load(Ordering::Relaxed), 1, "nothing wakes an idle window for the retry");
}

/// By default the work runs on a thread, which wakes the window once the server can be taken in.
#[trial]
fn the_link_starts_on_a_thread_by_default() {
    let dir = temp_dir("link-thread");
    let ctx = Context::default();
    let (woken, wakes) = mpsc::channel();
    ctx.set_repaint_observer(move |info| {
        if info.delay.is_zero() {
            let _ = woken.send(());
        }
    });
    let host = WindowHost::of(&ctx);
    let mut link = AgentLink::new(Some(dir.path().to_path_buf()), "x");
    link.sync(Some(&on(0)), &host);
    // A hang guard only: the thread wakes the window as soon as the server listens.
    wakes.recv_timeout(Duration::from_secs(60)).expect("the link woke the window");
    assert!(link.sync(Some(&on(0)), &host).requests.is_some(), "{:?}", link.status());
    drop(link);
    assert!(!dir.path().join(CONNECTION_FILE).exists());
}

/// The end of an agent's connection is reported for every server the link starts, each with an id of its own.
#[trial]
fn the_link_reports_an_ended_connection_of_each_server_it_starts() {
    let dir = temp_dir("link-disconnected");
    let reserved = reserved_port();
    let host = host();
    let (gone, disconnected) = mpsc::channel();
    let mut link = link_in(dir.path(), "x").disconnected(gone);
    let mut ended = Vec::new();
    for port in [0, reserved.port()] {
        let started = link.sync(Some(&on(u32::from(port))), &host);
        assert!(started.requests.is_some(), "{:?}", link.status());
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], link.status().port.expect("listening")));
        let token = std::fs::read_to_string(dir.path().join(TOKEN_FILE)).unwrap();
        let client = ControlClient::connect(addr, token.trim()).expect("signed in");
        assert!(disconnected.try_recv().is_err(), "the connection is open");
        drop(client);
        // Only stops a hung test.
        ended.push(disconnected.recv_timeout(Duration::from_secs(60)).expect("the end is reported"));
    }
    assert_ne!(ended[0], ended[1]);
}

/// A new port restarts the server with the same token; a taken port is named, publishes nothing, and is tried again
/// without a setting change until it is free.
#[trial]
fn a_new_port_restarts_with_the_same_token_and_a_taken_port_is_retried() {
    let dir = temp_dir("link-port");
    let (free, busy) = (reserved_port(), reserved_port());
    let (wanted, taken_port) = (free.port(), busy.port());
    let host = host();
    let mut link = link_in(dir.path(), "x").retry_after(Duration::ZERO);
    assert!(link.sync(Some(&on(0)), &host).requests.is_some());
    let token = std::fs::read_to_string(dir.path().join(TOKEN_FILE)).unwrap();

    let moved = link.sync(Some(&on(u32::from(wanted))), &host);
    assert!(moved.stopped && moved.requests.is_some(), "{:?}", link.status());
    assert_eq!(link.status().port, Some(wanted));
    assert_eq!(read_connection(dir.path()).unwrap().expect("published").port, wanted);
    assert_eq!(std::fs::read_to_string(dir.path().join(TOKEN_FILE)).unwrap(), token, "the token is kept across restarts");

    let taken = busy.listen().unwrap();
    let failed = link.sync(Some(&on(u32::from(taken_port))), &host);
    assert!(failed.stopped && failed.requests.is_none());
    assert!(matches!(link.status().problem, Some(LinkProblem::Listen { port, .. }) if port == taken_port), "{:?}", link.status());
    assert_eq!(link.status().port, None);
    assert_eq!(read_connection(dir.path()).unwrap(), None, "nothing listens without a file, and no file without a listener");

    // Still taken: the retry fails the same way and changes nothing.
    let again = link.sync(Some(&on(u32::from(taken_port))), &host);
    assert!(again.requests.is_none() && !again.changed);
    drop(taken);
    let retried = link.sync(Some(&on(u32::from(taken_port))), &host);
    assert!(retried.requests.is_some() && retried.changed, "freeing the port is enough");
    assert_eq!(link.status().port, Some(taken_port));
    assert_eq!(link.status().problem, None);
    assert_eq!(std::fs::read_to_string(dir.path().join(TOKEN_FILE)).unwrap(), token);

    // A port setting outside 0..=65535 is a problem, not a random port.
    let out = link.sync(Some(&on(70_000)), &host);
    assert!(out.requests.is_none());
    assert_eq!(link.status().problem, Some(LinkProblem::PortOutOfRange(70_000)));
    assert_eq!(link.status().port, None);
    assert_eq!(read_connection(dir.path()).unwrap(), None, "the listener stopped and no file is left");
}

/// Ten syncs with the same settings start one server.
#[trial]
fn an_unchanged_sync_starts_nothing() {
    let dir = temp_dir("link-same");
    let host = host();
    let mut link = link_in(dir.path(), "x");
    let updates: Vec<_> = (0..10).map(|_| link.sync(Some(&on(0)), &host)).collect();
    assert_eq!(updates.iter().filter(|u| u.requests.is_some()).count(), 1);
    assert_eq!(updates.iter().filter(|u| u.changed).count(), 1);
    assert!(updates.iter().all(|u| !u.stopped));
    assert!(link.status().port.is_some());
}

/// Two windows share one settings folder. Closing the one the connection file names leaves the
/// other one discoverable: its next sync publishes it again. Closing a window the file does not
/// name leaves the file alone.
#[trial]
fn closing_one_of_two_windows_keeps_the_other_discoverable() {
    let dir = temp_dir("link-two");
    let host = host();
    let mut first = link_in(dir.path(), "first").retry_after(Duration::ZERO);
    assert!(first.sync(Some(&on(0)), &host).requests.is_some());
    let first_port = first.status().port.expect("first listening");
    let second = {
        let mut link = link_in(dir.path(), "second");
        assert!(link.sync(Some(&on(0)), &host).requests.is_some());
        link
    };
    let second_port = second.status().port.expect("second listening");
    assert_eq!(read_connection(dir.path()).unwrap().expect("published").port, second_port);

    drop(second);
    let update = first.sync(Some(&on(0)), &host);
    assert!(update.requests.is_none() && !update.stopped, "the open window keeps its server");
    let c = read_connection(dir.path()).unwrap().expect("the open window is published again");
    assert_eq!((c.port, c.app.as_str()), (first_port, "first"));

    let mut third = link_in(dir.path(), "third");
    assert!(third.sync(Some(&on(0)), &host).requests.is_some());
    let third_port = third.status().port.expect("third listening");
    drop(first);
    let c = read_connection(dir.path()).unwrap().expect("closing an unnamed window keeps the file");
    assert_eq!(c.port, third_port);
}

/// The open window publishes itself again only while the token file holds its server's token: another token, a
/// missing file or a folder in its place is a publish problem that a folder change keeps, and the matching token
/// publishes it again and clears the problem.
#[trial]
fn recovery_requires_the_listeners_token_and_keeps_the_problem_across_folder_changes() {
    let dir = temp_dir("link-recovery-token");
    let host = host();
    let mut first = link_in(dir.path(), "first").retry_after(Duration::ZERO);
    assert!(first.sync(Some(&on(0)), &host).requests.is_some());
    let first_port = first.status().port.expect("first listening");
    let token_file = dir.path().join(TOKEN_FILE);
    let original = std::fs::read_to_string(&token_file).unwrap();
    let mut second = link_in(dir.path(), "second");
    assert!(second.sync(Some(&on(0)), &host).requests.is_some());
    assert_eq!(read_connection(dir.path()).unwrap().expect("published").port, second.status().port.unwrap());

    let replacement = if original.trim() == "0".repeat(64) { "1".repeat(64) } else { "0".repeat(64) };
    std::fs::write(&token_file, replacement).unwrap();
    drop(second);
    let failed = first.sync(Some(&on(0)), &host);
    assert!(failed.changed && failed.requests.is_none() && !failed.stopped);
    assert_eq!(first.status().port, Some(first_port));
    assert_eq!(read_connection(dir.path()).unwrap(), None);
    assert!(matches!(first.status().problem, Some(LinkProblem::Publish(_))), "{:?}", first.status());
    let problem = first.status().problem.clone();

    let mut folders = on(0);
    folders.read_root = "/in".into();
    let kept = first.sync(Some(&folders), &host);
    assert!(kept.changed && kept.requests.is_none() && !kept.stopped);
    assert_eq!(first.status().port, Some(first_port));
    assert_eq!(first.status().problem, problem);
    assert_eq!(read_connection(dir.path()).unwrap(), None);

    std::fs::remove_file(&token_file).unwrap();
    first.sync(Some(&folders), &host);
    assert!(matches!(first.status().problem, Some(LinkProblem::Publish(_))), "{:?}", first.status());
    assert!(!token_file.exists(), "recovery does not create a replacement token");
    assert_eq!(read_connection(dir.path()).unwrap(), None);

    std::fs::create_dir(&token_file).unwrap();
    first.sync(Some(&folders), &host);
    assert!(matches!(first.status().problem, Some(LinkProblem::Publish(_))), "{:?}", first.status());
    assert_eq!(read_connection(dir.path()).unwrap(), None);

    std::fs::remove_dir(&token_file).unwrap();
    // A file over the token file limit is refused even when it holds the token, as a client refuses it.
    write_private(&token_file, format!("{}{}", original.trim(), " ".repeat(8192)).as_bytes());
    first.sync(Some(&folders), &host);
    assert!(matches!(first.status().problem, Some(LinkProblem::Publish(_))), "{:?}", first.status());
    assert_eq!(read_connection(dir.path()).unwrap(), None);

    std::fs::write(&token_file, format!("  {}\n", original.trim().to_ascii_uppercase())).unwrap();
    let recovered = first.sync(Some(&folders), &host);
    assert!(recovered.changed && recovered.requests.is_none() && !recovered.stopped);
    assert_eq!(first.status().problem, None);
    assert_eq!(read_connection(dir.path()).unwrap().expect("republished").port, first_port);
}

/// Recovery checks the token file's permissions again only after the file changes: publishing the
/// open window again with the token file unchanged starts no permission check.
#[trial]
fn recovery_checks_an_unchanged_token_file_once() {
    let dir = temp_dir("link-recovery-check");
    let host = host();
    let mut link = link_in(dir.path(), "x").retry_after(Duration::ZERO);
    assert!(link.sync(Some(&on(0)), &host).requests.is_some());
    let port = link.status().port.expect("listening");
    for _ in 0..3 {
        std::fs::remove_file(dir.path().join(CONNECTION_FILE)).unwrap();
        link.sync(Some(&on(0)), &host);
        assert_eq!(read_connection(dir.path()).unwrap().expect("republished").port, port);
    }
    assert_eq!(link.token_checks(), 0, "the token file the start checked is not checked again");

    let token_file = dir.path().join(TOKEN_FILE);
    let token = std::fs::read_to_string(&token_file).unwrap();
    std::fs::remove_file(&token_file).unwrap();
    write_private(&token_file, format!("{}\n\n", token.trim()).as_bytes());
    for _ in 0..3 {
        std::fs::remove_file(dir.path().join(CONNECTION_FILE)).unwrap();
        link.sync(Some(&on(0)), &host);
        assert_eq!(read_connection(dir.path()).unwrap().expect("republished").port, port);
    }
    assert_eq!(link.token_checks(), 1, "a changed token file is checked once");
}

/// An access list that lets others read a token file recovery already accepted is seen, though the file's size, time,
/// mode and contents are as they were: macOS removes the list, and Windows refuses the file until the entry is gone.
#[cfg(any(target_os = "macos", windows))]
#[trial]
fn recovery_checks_a_token_file_whose_access_list_changed() {
    let dir = temp_dir("link-recovery-list");
    let host = host();
    let mut link = link_in(dir.path(), "x").retry_after(Duration::ZERO);
    assert!(link.sync(Some(&on(0)), &host).requests.is_some());
    let port = link.status().port.expect("listening");
    let token_file = dir.path().join(TOKEN_FILE);
    let run = |program: &str, before: &[&str], after: &[&str]| {
        let done = std::process::Command::new(program).args(before).arg(&token_file).args(after).output().unwrap();
        assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
    };
    let mut recover = || {
        let _ = std::fs::remove_file(dir.path().join(CONNECTION_FILE));
        link.sync(Some(&on(0)), &host);
        (read_connection(dir.path()).unwrap().map(|connection| connection.port), link.token_checks())
    };
    assert_eq!(recover(), (Some(port), 0));
    #[cfg(target_os = "macos")]
    {
        run("/bin/chmod", &["+a", "everyone allow read"], &[]);
        assert_eq!(recover(), (Some(port), 1));
        assert!(!craft_platform::owner_only::has_access_list(&token_file).unwrap());
        // The check changed the file, so one more looks at what it left.
        assert_eq!([recover(), recover()], [(Some(port), 2), (Some(port), 2)]);
    }
    #[cfg(windows)]
    {
        run("icacls", &[], &["/grant", "*S-1-5-32-545:R"]);
        assert_eq!([recover(), recover()], [(None, 1), (None, 1)]);
        run("icacls", &[], &["/remove", "*S-1-5-32-545"]);
        assert_eq!([recover(), recover()], [(Some(port), 2), (Some(port), 2)]);
    }
}

/// Recovery does not check an unchanged refused token file again at each retry, and publishes nothing for it; a
/// fixed file is checked and published at the next check.
#[trial]
fn recovery_checks_an_unchanged_refused_token_file_once() {
    let dir = temp_dir("link-recovery-refused");
    let host = host();
    let mut link = link_in(dir.path(), "x").retry_after(Duration::ZERO).refused_recheck_after(Duration::from_secs(24 * 3600));
    assert!(link.sync(Some(&on(0)), &host).requests.is_some());
    let port = link.status().port.expect("listening");
    let token_file = dir.path().join(TOKEN_FILE);
    let token = std::fs::read_to_string(&token_file).unwrap();
    std::fs::remove_file(&token_file).unwrap();
    write_private(&token_file, b"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\n");
    for _ in 0..3 {
        let _ = std::fs::remove_file(dir.path().join(CONNECTION_FILE));
        link.sync(Some(&on(0)), &host);
        assert!(matches!(link.status().problem, Some(LinkProblem::Publish(_))), "{:?}", link.status());
        assert_eq!(read_connection(dir.path()).unwrap(), None);
    }
    assert_eq!(link.token_checks(), 1, "an unchanged refused token file is checked once");

    std::fs::remove_file(&token_file).unwrap();
    write_private(&token_file, token.as_bytes());
    link.sync(Some(&on(0)), &host);
    assert_eq!(link.status().problem, None);
    assert_eq!(read_connection(dir.path()).unwrap().expect("republished").port, port);
    assert_eq!(link.token_checks(), 2, "the fixed file is checked");
}

/// A token path that is a symbolic link is stamped by its target: recovery checks a link to a refused file once, and a
/// link to the running server's token file is accepted.
#[trial]
fn recovery_checks_a_linked_refused_token_file_once() {
    let dir = temp_dir("link-recovery-symlink");
    let host = host();
    let mut link = link_in(dir.path(), "x").retry_after(Duration::ZERO).refused_recheck_after(Duration::from_secs(24 * 3600));
    assert!(link.sync(Some(&on(0)), &host).requests.is_some());
    let port = link.status().port.expect("listening");
    let token_file = dir.path().join(TOKEN_FILE);
    let good = dir.path().join("good-token");
    let bad = dir.path().join("bad-token");
    std::fs::rename(&token_file, &good).unwrap();
    write_private(&bad, b"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\n");
    let symlink = |target: &std::path::Path| {
        let _ = std::fs::remove_file(&token_file);
        #[cfg(unix)]
        return std::os::unix::fs::symlink(target, &token_file);
        #[cfg(windows)]
        return std::os::windows::fs::symlink_file(target, &token_file);
    };
    match symlink(&bad) {
        Ok(()) => {}
        // ERROR_PRIVILEGE_NOT_HELD: creating a symbolic link needs a privilege on some Windows setups.
        Err(e) if cfg!(windows) && e.raw_os_error() == Some(1314) => {
            let _ = craft_testkit::skip::skip(&format!("this account cannot make a link to a file: {e}"), craft_testkit::skip::REQUIRED_VAR);
            return;
        }
        Err(e) => panic!("symlink: {e}"),
    }
    for _ in 0..3 {
        let _ = std::fs::remove_file(dir.path().join(CONNECTION_FILE));
        link.sync(Some(&on(0)), &host);
        assert!(matches!(link.status().problem, Some(LinkProblem::Publish(_))), "{:?}", link.status());
        assert_eq!(read_connection(dir.path()).unwrap(), None);
    }
    assert_eq!(link.token_checks(), 1, "a link to an unchanged refused token file is checked once");

    // Another file with the same contents, size, time, mode and access list: only its path differs.
    let twin = dir.path().join("twin-token");
    write_private(&twin, &std::fs::read(&bad).unwrap());
    let modified = std::fs::metadata(&bad).unwrap().modified().unwrap();
    std::fs::File::options().write(true).open(&twin).unwrap().set_modified(modified).unwrap();
    symlink(&twin).unwrap();
    let _ = std::fs::remove_file(dir.path().join(CONNECTION_FILE));
    link.sync(Some(&on(0)), &host);
    assert_eq!(link.token_checks(), 2, "a link pointed at another file is checked");

    symlink(&good).unwrap();
    link.sync(Some(&on(0)), &host);
    assert_eq!(link.status().problem, None);
    assert_eq!(read_connection(dir.path()).unwrap().expect("republished").port, port);
    assert_eq!(link.token_checks(), 3, "the link to the good file is checked");
}

/// Once the refusal's recheck time has passed, recovery checks an unchanged refused token file again, so a refusal for a
/// passing reason (another program had the file open) ends.
#[trial]
fn recovery_checks_an_unchanged_refused_token_file_again_after_the_recheck_time() {
    let dir = temp_dir("link-recovery-recheck");
    let host = host();
    let mut link = link_in(dir.path(), "x").retry_after(Duration::ZERO).refused_recheck_after(Duration::ZERO);
    assert!(link.sync(Some(&on(0)), &host).requests.is_some());
    let token_file = dir.path().join(TOKEN_FILE);
    std::fs::remove_file(&token_file).unwrap();
    write_private(&token_file, b"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\n");
    for _ in 0..3 {
        let _ = std::fs::remove_file(dir.path().join(CONNECTION_FILE));
        link.sync(Some(&on(0)), &host);
        assert!(matches!(link.status().problem, Some(LinkProblem::Publish(_))), "{:?}", link.status());
    }
    assert_eq!(link.token_checks(), 3, "each check after the recheck time checks the file");
}

/// A settings change that keeps the server running still runs a due connection check, so a removed connection file is
/// published again without waiting for a later redraw.
#[trial]
fn a_settings_change_that_keeps_the_server_runs_a_due_connection_check() {
    let dir = temp_dir("link-change-check");
    let host = host();
    let mut link = link_in(dir.path(), "x").retry_after(Duration::ZERO);
    assert!(link.sync(Some(&on(0)), &host).requests.is_some());
    let port = link.status().port.expect("listening");
    std::fs::remove_file(dir.path().join(CONNECTION_FILE)).unwrap();
    let mut changed = on(0);
    changed.read_root = dir.path().display().to_string();
    let update = link.sync(Some(&changed), &host);
    assert!(update.requests.is_none() && !update.stopped);
    assert_eq!(read_connection(dir.path()).unwrap().expect("republished").port, port);
}

/// A retry of a taken port reuses its token without reading the token file, so recovery does not trust that file
/// until it has checked it: a file opened to others meanwhile is refused and no connection names it.
#[cfg(unix)]
#[trial]
fn recovery_checks_a_token_file_that_a_retry_did_not_read() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = temp_dir("link-retry-token");
    let reserved = reserved_port();
    let port = u32::from(reserved.port());
    let host = host();
    let mut link = link_in(dir.path(), "x").retry_after(Duration::ZERO);
    let taken = reserved.listen().unwrap();
    assert!(link.sync(Some(&on(port)), &host).requests.is_none());
    let token_file = dir.path().join(TOKEN_FILE);
    std::fs::set_permissions(&token_file, std::fs::Permissions::from_mode(0o644)).unwrap();
    drop(taken);
    assert!(link.sync(Some(&on(port)), &host).requests.is_some(), "{:?}", link.status());

    std::fs::remove_file(dir.path().join(CONNECTION_FILE)).unwrap();
    link.sync(Some(&on(port)), &host);
    assert!(matches!(link.status().problem, Some(LinkProblem::Publish(_))), "{:?}", link.status());
    assert!(read_connection(dir.path()).unwrap().is_none(), "no connection names a refused token file");
    assert_eq!(link.token_checks(), 1);
}

/// Creates `path` holding `bytes`, readable by its owner only, as the app creates a token file.
fn write_private(path: &std::path::Path, bytes: &[u8]) {
    #[cfg(windows)]
    {
        use craft_platform::owner_only;
        owner_only::create_private_file(path, &owner_only::current_user_sid().unwrap(), bytes).unwrap();
    }
    #[cfg(not(windows))]
    {
        use std::io::Write as _;
        use std::os::unix::fs::OpenOptionsExt as _;
        std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path).unwrap().write_all(bytes).unwrap();
    }
}

/// Allow Agent Control off, no settings folder and an unusable token file each keep agents out: no channel, no file,
/// and the port is free.
#[trial]
fn allow_agent_control_off_and_no_settings_folder_keep_agents_out() {
    let host = host();
    let dir = temp_dir("link-off");
    let reserved = reserved_port();
    let port = u32::from(reserved.port());
    let mut link = link_in(dir.path(), "x");
    assert!(link.sync(Some(&on(port)), &host).requests.is_some(), "{:?}", link.status());
    let mut off = on(port);
    off.allow_agent_control = false;
    let refused = link.sync(Some(&off), &host);
    assert!(refused.stopped && refused.requests.is_none());
    assert_eq!(link.status().problem, Some(LinkProblem::NotAllowed));
    assert!(!dir.path().join(CONNECTION_FILE).exists());
    reserved.listen().expect("the port is free");

    let mut homeless = AgentLink::new(None, "x");
    assert!(homeless.sync(Some(&on(0)), &host).requests.is_none());
    assert_eq!(homeless.status().problem, Some(LinkProblem::NoSettingsFolder));

    let bad = temp_dir("link-token");
    std::fs::create_dir(bad.path().join(TOKEN_FILE)).unwrap();
    let mut link = link_in(bad.path(), "x");
    assert!(link.sync(Some(&on(port)), &host).requests.is_none());
    assert!(matches!(link.status().problem, Some(LinkProblem::TokenFile(_))), "{:?}", link.status());
    assert!(!bad.path().join(CONNECTION_FILE).exists());
    reserved.listen().expect("nothing listens");
    let status = serde_json::to_value(link.status()).unwrap();
    assert!(status["error"].as_str().unwrap().starts_with("Agents can't connect: the token file"), "{status}");
}

/// A token file that can't be written (here the settings folder is a file) keeps agents out: the problem is reported,
/// nothing is published and the port is let go.
#[trial]
fn a_token_file_that_cannot_be_written_keeps_agents_out() {
    let dir = temp_dir("link-token-folder");
    let settings = dir.path().join("not-a-folder");
    std::fs::write(&settings, b"").unwrap();
    let reserved = reserved_port();
    let mut link = link_in(&settings, "x");
    assert!(link.sync(Some(&on(u32::from(reserved.port()))), &host()).requests.is_none());
    assert_eq!(link.status().port, None);
    assert!(matches!(link.status().problem, Some(LinkProblem::TokenFile(_))), "{:?}", link.status());
    reserved.listen().expect("the port was let go");
}

/// A refused token file is not tried again with the same settings: a retry can't succeed until someone changes the
/// file (photocraft#17006). Changing the settings tries again.
#[trial]
fn a_refused_token_file_is_not_retried_until_the_settings_change() {
    let dir = temp_dir("link-token-no-retry");
    std::fs::create_dir(dir.path().join(TOKEN_FILE)).unwrap();
    let reserved = reserved_port();
    let wanted = on(u32::from(reserved.port()));
    let host = host();
    let mut link = link_in(dir.path(), "x").retry_after(Duration::ZERO);
    assert!(link.sync(Some(&wanted), &host).requests.is_none());
    assert!(matches!(link.status().problem, Some(LinkProblem::TokenFile(_))), "{:?}", link.status());

    // The file is fixed, but the same settings don't look at it again.
    std::fs::remove_dir(dir.path().join(TOKEN_FILE)).unwrap();
    let same = link.sync(Some(&wanted), &host);
    assert!(same.requests.is_none() && !same.changed, "no retry with the same settings");
    assert!(matches!(link.status().problem, Some(LinkProblem::TokenFile(_))), "{:?}", link.status());

    let changed = link.sync(Some(&on(0)), &host);
    assert!(changed.requests.is_some(), "a settings change tries again");
    assert_eq!(link.status().problem, None);
}

/// A token file the check refuses as it is (here a damaged token; on Windows also one an older app wrote with its
/// folder's access list, open to Administrators) is the link's own: it is replaced with a new token, so agents can
/// connect instead of staying out until someone deletes the file (photocraft#17006).
#[trial]
fn a_refused_token_file_is_replaced_with_a_new_token() {
    let dir = temp_dir("link-token-refresh");
    let file = dir.path().join(TOKEN_FILE);
    std::fs::write(&file, "not a token\n").unwrap();
    let host = host();
    let mut link = link_in(dir.path(), "x");
    assert!(link.sync(Some(&on(0)), &host).requests.is_some(), "{:?}", link.status());
    assert_eq!(link.status().problem, None);
    let token = std::fs::read_to_string(&file).unwrap();
    assert_ne!(token.trim(), "not a token");
    assert_eq!(token.trim().len(), 64, "a new token: {token:?}");
    assert_eq!(read_connection(dir.path()).unwrap().expect("published").port, link.status().port.expect("listening"));
}

/// A retry of a taken port reuses the token its first try checked instead of reading the token file again
/// (photocraft#17006); a start that succeeded reads it afresh next time.
#[trial]
fn a_taken_port_retry_reuses_the_checked_token() {
    let dir = temp_dir("link-token-reuse");
    let reserved = reserved_port();
    let port = u32::from(reserved.port());
    let host = host();
    let mut link = link_in(dir.path(), "x").retry_after(Duration::ZERO);
    let taken = reserved.listen().unwrap();
    assert!(link.sync(Some(&on(port)), &host).requests.is_none());
    assert!(matches!(link.status().problem, Some(LinkProblem::Listen { .. })), "{:?}", link.status());

    // Reading the file now fails, so a retry that read it would report a token file problem.
    std::fs::remove_file(dir.path().join(TOKEN_FILE)).unwrap();
    std::fs::create_dir(dir.path().join(TOKEN_FILE)).unwrap();
    drop(taken);
    let retried = link.sync(Some(&on(port)), &host);
    assert!(retried.requests.is_some(), "{:?}", link.status());
    assert_eq!(link.status().problem, None);

    // Once a start succeeded, the next one reads the file again.
    let moved = link.sync(Some(&on(0)), &host);
    assert!(moved.requests.is_none());
    assert!(matches!(link.status().problem, Some(LinkProblem::TokenFile(_))), "{:?}", link.status());
}

/// The checked token is kept only for retries with the same settings: turning agents off and on again reads the token
/// file again, so a server never listens with a token the file no longer holds.
#[trial]
fn a_settings_change_reads_the_token_file_again() {
    let dir = temp_dir("link-token-settings");
    let host = host();
    let mut link = link_in(dir.path(), "x").retry_after(Duration::ZERO);
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = u32::from(taken.local_addr().unwrap().port());
    assert!(link.sync(Some(&on(port)), &host).requests.is_none());
    assert!(matches!(link.status().problem, Some(LinkProblem::Listen { .. })), "{:?}", link.status());

    assert!(!link.sync(None, &host).stopped, "nothing was running");
    // While agents are off the token file changes; here it can't be read at all, which the next start must report.
    std::fs::remove_file(dir.path().join(TOKEN_FILE)).unwrap();
    std::fs::create_dir(dir.path().join(TOKEN_FILE)).unwrap();
    drop(taken);
    let back = link.sync(Some(&on(port)), &host);
    assert!(back.requests.is_none(), "started with the token the file no longer holds");
    assert!(matches!(link.status().problem, Some(LinkProblem::TokenFile(_))), "{:?}", link.status());
}

/// Dropping the link stops its server and removes its connection file.
#[trial]
fn dropping_the_link_removes_its_connection_file() {
    let dir = temp_dir("link-drop");
    let reserved = reserved_port();
    let mut link = link_in(dir.path(), "x");
    assert!(link.sync(Some(&on(u32::from(reserved.port()))), &host()).requests.is_some(), "{:?}", link.status());
    drop(link);
    assert!(!dir.path().join(CONNECTION_FILE).exists());
    reserved.listen().expect("the port is free");
}

/// A server the launch options started is reported with its port, and the settings change nothing.
#[trial]
fn from_launch_reports_the_launch_flags() {
    let (_requests, server) = server::listen(0, "0".repeat(64), host()).expect("started");
    let port = server.addr.port();
    let mut link = AgentLink::from_launch(server);
    assert_eq!((link.status().port, link.status().launch_flags), (Some(port), true));
    let update = link.sync(None, &host());
    assert!(!update.stopped && !update.changed && update.requests.is_none());
    assert_eq!(link.status().port, Some(port));
    assert_eq!(serde_json::to_value(link.status()).unwrap(), serde_json::json!({"port": port, "launchFlags": true, "error": null}));
}

/// The page over a draft, in a fixture whose host is named `"Studio"` and answers picks when the test says.
struct Page {
    fixture: Fixture,
    draft: Rc<RefCell<SettingsDraft>>,
    files: Arc<ScriptedFiles>,
    browsing: Rc<Cell<Option<PickId>>>,
}

fn page(mcp_flag: bool, status: AgentLinkStatus) -> Page {
    let files = Arc::new(ScriptedFiles::held());
    let draft = Rc::new(RefCell::new(SettingsDraft::default()));
    let browsing = Rc::new(Cell::new(None));
    let (held, issued) = (Rc::clone(&draft), Rc::clone(&browsing));
    let mut fixture = Fixture::new(move |ui| {
        let out = AgentsPage::new("integrations", &mut held.borrow_mut(), &status).mcp_flag(mcp_flag).show(ui);
        if out.browsing.is_some() {
            issued.set(out.browsing);
        }
    });
    fixture.host(Arc::new(Host::builder(AppInfo { id: "studio", name: "Studio", version: "1.0" }).files(files.clone()).build()));
    fixture.settle();
    Page { fixture, draft, files, browsing }
}

fn shows(fixture: &Fixture, text: &str) -> bool {
    fixture.by_label(text).is_some()
}

/// With the flag the page names the launcher's switch, has no switch of its own, and says where the link stands.
#[trial]
fn with_the_flag_the_page_points_to_the_launcher() {
    let intro_part = "ArtCraft Launcher › Settings › AI agents › Let AI agents use Craft apps";
    let off = page(true, AgentLinkStatus::default());
    let intro = off
        .fixture
        .tree()
        .keys()
        .into_iter()
        .filter_map(|node| off.fixture.tree().name_of(node).map(str::to_owned))
        .find(|name| name.contains(intro_part));
    assert!(intro.is_some(), "the intro names the launcher's switch");
    assert!(shows(&off.fixture, "Off: turn on AI agents in ArtCraft Launcher › Settings › AI agents."));
    assert!(shows(&off.fixture, "Folder agents can open from") && shows(&off.fixture, "Folder agents can save to"));
    assert!(!shows(&off.fixture, "Allow Agent Control"), "no switch of its own");
    assert!(!shows(&off.fixture, "Let AI agents connect (MCP)"));

    let on = page(true, AgentLinkStatus { port: Some(4321), ..AgentLinkStatus::default() });
    assert!(shows(&on.fixture, "Agents can connect on 127.0.0.1:4321."));
    let starting = page(true, AgentLinkStatus { starting: true, ..AgentLinkStatus::default() });
    assert!(shows(&starting.fixture, "Starting the connection for agents…"), "a slow start is not shown as off");
}

/// A start that ends while the page is open is announced once; the line the page opens with is not.
#[trial]
fn a_changed_status_is_announced_once() {
    let status = Rc::new(RefCell::new(AgentLinkStatus { starting: true, ..AgentLinkStatus::default() }));
    let shown = Rc::clone(&status);
    let mut draft = SettingsDraft::default();
    let mut fixture = Fixture::new(move |ui| {
        AgentsPage::new("integrations", &mut draft, &shown.borrow()).mcp_flag(true).show(ui);
    });
    fixture.settle();
    let said = |fixture: &Fixture| craft_ui::runtime::frame::take_output(fixture.ctx()).announcements;
    assert_eq!(said(&fixture), Vec::<String>::new());

    *status.borrow_mut() = AgentLinkStatus { port: Some(4321), ..AgentLinkStatus::default() };
    fixture.settle();
    fixture.frame(Vec::new());
    assert_eq!(said(&fixture), ["Agents can connect on 127.0.0.1:4321."]);
}

/// Without the flag only the settings the app had before the switch show.
#[trial]
fn without_the_flag_only_the_earlier_settings_show() {
    let legacy = page(false, AgentLinkStatus::default());
    assert!(shows(&legacy.fixture, "Allow Agent Control") && shows(&legacy.fixture, "Control Port"));
    assert!(!shows(&legacy.fixture, "Folder agents can open from"));
    assert!(!shows(&legacy.fixture, "Off: turn on AI agents in ArtCraft Launcher › Settings › AI agents."));
}

/// The settings the Preferences search lists for the page are the ones it draws, under the same labels.
#[trial]
fn every_setting_the_search_lists_is_on_the_page() {
    use craft_ui::patterns::preferences::{PageInfo, PreferencesModel, SettingsDocument};
    for mcp_flag in [false, true] {
        let shown = page(mcp_flag, AgentLinkStatus::default());
        let listed = PageInfo::new("integrations", "Integrations").settings(AgentsPage::settings("integrations", "Studio", mcp_flag));
        let doc = SettingsDocument::new(AgentSettings::default()).expect("serializes").pages(vec![listed]).custom_page("integrations");
        let pages = PreferencesModel::pages(&doc);
        let settings = &pages.iter().find(|page| page.id == "integrations").expect("the page").settings;
        assert!(!settings.is_empty());
        for setting in settings {
            assert!(shows(&shown.fixture, setting.label), "{} with the flag {mcp_flag}", setting.label);
        }
    }
}

/// Browse on the open-from folder asks the host for a folder; the answer lands in that key of the draft only.
#[trial]
fn browse_puts_the_chosen_folder_in_the_draft() {
    let mut page = page(true, AgentLinkStatus::default());
    let browse: Vec<_> =
        page.fixture.by_role(Role::BUTTON).into_iter().filter(|button| page.fixture.tree().name_of(button.node) == Some("Browse…")).collect();
    assert_eq!(browse.len(), 2, "one Browse per folder");
    page.fixture.click(&browse[0]);
    page.fixture.settle();
    let id = page.browsing.get().expect("Browse filed a pick");
    assert!(page.files.answer_to(id, Picked::Paths(vec![PathBuf::from("/work/in")])), "the pick is open");
    page.fixture.idle(3);
    let draft = page.draft.borrow();
    assert_eq!(draft.get::<String>("integrations.readRoot").as_deref(), Some("/work/in"));
    assert_eq!(draft.get::<String>("integrations.writeRoot"), None, "the other folder is untouched");
}

/// The closed-app choice names the host's app, and a pick writes its saved name.
#[trial]
fn the_closed_app_choice_names_the_app() {
    let mut page = page(true, AgentLinkStatus::default());
    assert!(shows(&page.fixture, "When Studio is closed"));
    let field = page.fixture.by_role(Role::COMBO_BOX).first().copied().expect("the choice shows");
    assert_eq!(page.fixture.tree().value_of(field.node), Some("Open Studio"));
    page.fixture.click(&field);
    page.fixture.idle(3);
    assert!(shows(&page.fixture, "Ask to open Studio"));
    let headless = page.fixture.by_label("Work without a window").expect("the menu lists the choices");
    page.fixture.click(&headless);
    page.fixture.idle(3);
    assert_eq!(page.draft.borrow().get::<String>("integrations.whenAppClosed").as_deref(), Some("headless"));
}
