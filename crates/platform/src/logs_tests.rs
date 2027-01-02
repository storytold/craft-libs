//! Behaviour tests of `logs`.
// Unwrapping, expecting and panicking on failure is fine in tests, unlike in shipped code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;

const NAMES: LogNames = LogNames::new("photocraft");

#[cfg(not(target_arch = "wasm32"))]
fn temp_dir(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let d = std::env::temp_dir().join(format!("craft-logs-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&d);
    d
}

#[cfg(not(target_arch = "wasm32"))]
fn read(path: &Path) -> String {
    std::fs::read_to_string(path).expect("read log")
}

// Directives follow env_logger: the most specific matching one wins, at `::` boundaries or as a
// `*` prefix, a bare target turns everything on, levels are case-blind; a hostile spec never
// panics and an unusable part is skipped, leaving errors only for the targets it would have named.
#[test]
fn filter_directives_follow_env_logger_and_hostile_specs_never_panic() {
    let f = Filter::parse("info,wgpu_core=error,photocraft_pdf=trace,photocraft_pdf::fonts=off");
    assert_eq!(f.level_for("eframe"), LevelFilter::Info);
    assert_eq!(f.level_for("wgpu_core::instance"), LevelFilter::Error);
    assert_eq!(f.level_for("photocraft_pdf::images"), LevelFilter::Trace);
    assert_eq!(f.level_for("photocraft_pdf::fonts"), LevelFilter::Off, "the longer directive wins");
    assert_eq!(f.max(), LevelFilter::Trace);
    assert_eq!(f.level_for("wgpu_core_extra"), LevelFilter::Info, "a module name matches at `::` boundaries, not as a bare prefix");
    assert_eq!(Filter::parse("photocraft*=debug").level_for("photocraft_layout::lines"), LevelFilter::Debug);
    assert_eq!(Filter::parse("photocraft*=debug").level_for("eframe"), LevelFilter::Error);
    assert_eq!(Filter::parse("naga").level_for("naga::front"), LevelFilter::Trace, "a bare target turns everything from it on");
    assert_eq!(Filter::parse("naga").level_for("eframe"), LevelFilter::Error);
    assert_eq!(Filter::parse(" WARN , photocraft = Debug ").level_for("photocraft"), LevelFilter::Debug);
    assert_eq!(Filter::parse(" WARN , photocraft = Debug ").level_for("eframe"), LevelFilter::Warn);
    let defaults = Filter::parse(&NAMES.default_filter());
    assert_eq!(defaults.level_for("photocraft_gpu::device"), LevelFilter::Info);
    assert_eq!(defaults.level_for("craft_dialogs::native"), LevelFilter::Info, "how a file dialog ended");
    assert_eq!(defaults.level_for("wgpu_core::device"), LevelFilter::Warn);

    let long = "x".repeat(100_000);
    let many = "a=info,".repeat(10_000);
    for spec in
        ["", ",,,", "=", "==", "=debug", "photocraft=", "nonsense=loud", "🦀=info", "*", "*=", "=*", "a=b=c", "\0", "é::ü=trace", &long, &many]
    {
        let f = Filter::parse(spec);
        for target in ["", "photocraft", "🦀", "a::b", "*"] {
            let _ = f.level_for(target);
        }
        let _ = f.max();
    }
    assert_eq!(Filter::parse("warn,,photocraft=DEBUG").level_for("photocraft"), LevelFilter::Debug);
    assert_eq!(Filter::parse("nonsense=loud").level_for("nonsense"), LevelFilter::Error, "an unknown level is skipped");
    assert_eq!(Filter::parse("photocraft=").level_for("photocraft"), LevelFilter::Error);
    assert_eq!(Filter::parse("=debug").max(), LevelFilter::Error, "a directive without a target is skipped");
    assert_eq!(Filter::parse("🦀=info").level_for("🦀::claw"), LevelFilter::Info);
}

// At trace the HTTP client writes whole requests under these targets, so no filter lets them past
// debug, one that names them included.
#[test]
fn no_filter_records_the_http_clients_requests() {
    let specs = [
        ("trace", LevelFilter::Trace),
        ("ureq_proto", LevelFilter::Trace),
        ("ureq=trace", LevelFilter::Trace),
        ("warn,ureq*=trace", LevelFilter::Trace),
        ("ureq_proto::util=trace,ureq::util=trace", LevelFilter::Debug),
    ];
    for (spec, max) in specs {
        let filter = Filter::parse(spec);
        for target in ["ureq_proto::util", "ureq::util"] {
            assert!(filter.level_for(target) <= LevelFilter::Debug, "{spec}: {target}");
        }
        assert_eq!(filter.max(), max, "{spec}: the most any target can log");
    }
    assert_eq!(Filter::parse("ureq=trace").level_for("ureq::run"), LevelFilter::Trace);
    assert_eq!(Filter::parse("ureq=info").level_for("ureq::util"), LevelFilter::Info);
}

// Timestamps are UTC dates with milliseconds at the epoch, leap days (2000 is a leap year, 2100
// is not), year ends, years past 9999 and the turn of a 400-year cycle; a clock before 1970 reads
// as the epoch.
#[test]
fn timestamps_are_utc_with_milliseconds() {
    use craft_host::time::UNIX_EPOCH;
    use std::time::Duration;
    assert_eq!(timestamp(UNIX_EPOCH), "1970-01-01T00:00:00.000Z");
    assert_eq!(timestamp(UNIX_EPOCH + Duration::from_millis(1_791_446_357_728)), "2026-10-08T07:59:17.728Z");
    assert_eq!(timestamp(UNIX_EPOCH + Duration::from_secs(1_709_164_800)), "2024-02-29T00:00:00.000Z");
    assert_eq!(timestamp(UNIX_EPOCH + Duration::from_secs(1_709_251_199)), "2024-02-29T23:59:59.000Z");
    assert_eq!(timestamp(UNIX_EPOCH + Duration::from_secs(1_709_251_200)), "2024-03-01T00:00:00.000Z");
    assert_eq!(timestamp(UNIX_EPOCH + Duration::from_millis(1_735_689_599_999)), "2024-12-31T23:59:59.999Z");
    assert_eq!(timestamp(UNIX_EPOCH + Duration::from_secs(1_735_689_600)), "2025-01-01T00:00:00.000Z");
    assert_eq!(timestamp(UNIX_EPOCH + Duration::from_secs(951_782_400)), "2000-02-29T00:00:00.000Z");
    assert_eq!(timestamp(UNIX_EPOCH + Duration::from_secs(4_107_542_400)), "2100-03-01T00:00:00.000Z");
    assert_eq!(timestamp(UNIX_EPOCH - Duration::from_secs(5)), "1970-01-01T00:00:00.000Z");
    assert_eq!(timestamp(UNIX_EPOCH + Duration::from_secs(253_402_300_800)), "10000-01-01T00:00:00.000Z");
    // 146_097 days (one 400-year cycle) after the epoch is 2370-01-01: the last instant of the
    // first cycle and the first of the next.
    assert_eq!(timestamp(UNIX_EPOCH + Duration::from_millis(12_622_780_799_999)), "2369-12-31T23:59:59.999Z");
    assert_eq!(timestamp(UNIX_EPOCH + Duration::from_secs(12_622_780_800)), "2370-01-01T00:00:00.000Z");
}

// Before attach, lines up to MAX_PENDING are kept and written on attach, the overflow becomes one
// drop note, exactly a full buffer drops nothing, later lines follow, and once no file will come
// nothing is kept.
#[test]
fn the_pending_buffer_is_bounded_and_says_how_much_it_dropped() {
    let dir = temp_dir("bounded");
    let LogFile { path, file, .. } = rotate(&dir, NAMES).expect("rotate");
    let overflow = 5;
    let mut sink = Sink::new(MAX_FILE_BYTES);
    for i in 0..MAX_PENDING + overflow {
        sink.write(&format!("line {i}\n"));
    }
    sink.attach(file);
    sink.write("late\n");
    let text = read(&path);
    assert_eq!(text.lines().filter(|l| l.starts_with("line ")).count(), MAX_PENDING);
    assert_eq!(text.matches("earlier log lines were dropped").count(), 1, "{text}");
    assert!(text.contains(&format!("{overflow} earlier log lines were dropped")), "{text}");
    assert!(text.starts_with("line 0\n") && !text.contains(&format!("line {MAX_PENDING}\n")), "the first lines are kept");
    assert!(text.ends_with("late\n"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);

    let dir = temp_dir("full");
    let LogFile { path, file, .. } = rotate(&dir, NAMES).expect("rotate");
    let mut sink = Sink::new(MAX_FILE_BYTES);
    for i in 0..MAX_PENDING {
        sink.write(&format!("line {i}\n"));
    }
    sink.attach(file);
    let text = read(&path);
    assert_eq!(text.lines().count(), MAX_PENDING);
    assert!(!text.contains("dropped"), "exactly a full buffer drops nothing");
    let _ = std::fs::remove_dir_all(&dir);

    let mut sink = Sink::new(MAX_FILE_BYTES);
    sink.write("early\n");
    sink.close();
    for _ in 0..MAX_PENDING + 1 {
        sink.write("late\n");
    }
    assert!(sink.pending.is_empty() && sink.dropped == 0, "without a file nothing is kept");
}

// A sink attached to a file stops at max_bytes: the line that would pass it is replaced by one
// note and nothing follows.
#[test]
fn the_file_stops_at_its_size_cap_with_one_note() {
    let dir = temp_dir("cap");
    let LogFile { path, file, .. } = rotate(&dir, NAMES).expect("rotate");
    let mut sink = Sink::new(100);
    sink.attach(file);
    for i in 0..50 {
        sink.write(&format!("line {i:02} with some padding\n"));
    }
    let text = read(&path);
    let written: usize = text.lines().filter(|l| l.starts_with("line ")).map(|l| l.len() + 1).sum();
    assert!(written > 0 && written <= 100, "the lines before the note fit the cap: {text}");
    assert!(text.lines().filter(|l| l.starts_with("line ")).count() < 50, "the cap cut the writing off: {text}");
    assert_eq!(text.matches("log file reached").count(), 1, "{text}");
    let after_note = text.lines().skip_while(|l| !l.contains("log file reached")).skip(1).count();
    assert_eq!(after_note, 0, "nothing follows the note: {text}");
    let _ = std::fs::remove_dir_all(&dir);
}

// Eight threads logging through one AppLogger leave 800 whole lines in its file, none torn.
#[test]
fn records_from_many_threads_are_whole_lines() {
    use log::Log;
    let dir = temp_dir("threads");
    let logger = std::sync::Arc::new(AppLogger::new(NAMES, Filter::parse("info"), false));
    let path = logger.attach_dir(&dir).expect("attach");
    let workers: Vec<_> = (0..8)
        .map(|t| {
            let l = std::sync::Arc::clone(&logger);
            std::thread::spawn(move || {
                for i in 0..100 {
                    l.log(&log::Record::builder().level(log::Level::Info).target("photocraft").args(format_args!("thread {t} record {i}")).build());
                }
            })
        })
        .collect();
    for w in workers {
        w.join().expect("worker");
    }
    let text = read(&path);
    assert_eq!(text.lines().count(), 800);
    assert!(text.lines().all(|l| l.contains(" INFO  [") && l.contains(" photocraft: thread ") && l.contains(" record ")), "{text}");
    for t in 0..8 {
        assert_eq!(text.matches(&format!(": thread {t} record ")).count(), 100, "thread {t}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

// Each start shifts app.log to app.1.log and app.2.log; while another instance holds the owner lock, a start writes app-<pid>.log and leaves the chain alone.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn rotation_keeps_previous_logs_and_a_running_instance_log() {
    let dir = temp_dir("rotate");
    for run in 1..=4 {
        let LogFile { path, .. } = rotate(&dir, NAMES).expect("rotate");
        assert_eq!(path, dir.join("photocraft.log"));
        assert_eq!(read(&path), "");
        std::fs::write(&path, format!("run {run}")).expect("write");
    }
    assert_eq!(read(&dir.join("photocraft.log")), "run 4");
    assert_eq!(read(&dir.join("photocraft.1.log")), "run 3");
    assert_eq!(read(&dir.join("photocraft.2.log")), "run 2");
    assert!(!dir.join("photocraft.3.log").exists(), "only {KEEP} old logs are kept");

    // A start while the first instance runs leaves its log in place.
    let mut first = rotate(&dir, NAMES).expect("first start");
    first.file.write_all(b"before\n").expect("write");
    for _ in 0..=KEEP {
        let second = rotate(&dir, NAMES).expect("second start");
        assert_eq!(second.path, dir.join(format!("photocraft-{}.log", std::process::id())));
    }
    first.file.write_all(b"after\n").expect("write");
    assert_eq!(read(&dir.join("photocraft.log")), "before\nafter\n");
    assert_eq!(read(&dir.join("photocraft.1.log")), "run 4", "the chain did not move");

    // Once it has exited, the next start rotates again.
    drop(first);
    let third = rotate(&dir, NAMES).expect("third start");
    assert_eq!(third.path, dir.join("photocraft.log"));
    assert_eq!(read(&dir.join("photocraft.1.log")), "before\nafter\n");

    assert_eq!(NAMES.instance_pid("photocraft-123.log"), Some(123));
    assert_eq!(NAMES.instance_pid("photocraft-12a.log"), None);
    assert_eq!(NAMES.instance_pid("photocraft.1.log"), None);
    let _ = std::fs::remove_dir_all(&dir);

    // A file where the directory should be is an error.
    let blocked = temp_dir("blocked");
    std::fs::write(&blocked, "a file").expect("block");
    assert!(rotate(&blocked, NAMES).is_err());
    let _ = std::fs::remove_file(&blocked);
}

// RUST_LOG is user input: the longest matching directive decides, `a` covers `a::b` but not
// `ab`, `a*` covers every target starting with `a`, unknown levels and empty parts are skipped,
// and a hostile spec never panics and leaves the default.
#[test]
fn filter_directives_pick_the_most_specific_match_and_hostile_specs_fall_back() {
    for spec in ["warn,a=info,a::b=trace,c*=debug,d=bogus,,=error,e=,zz", "zz , a::b=trace ,a=info,warn, c*=debug"] {
        let filter = Filter::parse(spec);
        assert_eq!(filter.level_for("a::b::c"), LevelFilter::Trace, "{spec}: the longer directive wins");
        assert_eq!(filter.level_for("a::x"), LevelFilter::Info, "{spec}");
        assert_eq!(filter.level_for("a"), LevelFilter::Info, "{spec}");
        assert_eq!(filter.level_for("ab"), LevelFilter::Warn, "{spec}: `a` does not match `ab`");
        assert_eq!(filter.level_for("a::bc"), LevelFilter::Info, "{spec}: `a::b` does not match `a::bc`");
        assert_eq!((filter.level_for("c"), filter.level_for("cat::x")), (LevelFilter::Debug, LevelFilter::Debug), "{spec}");
        assert_eq!(filter.level_for("zz::q"), LevelFilter::Trace, "{spec}: a bare target turns everything on");
        assert!(filter.level_for("a::b") > filter.level_for("a") && filter.level_for("a") > filter.level_for("other"), "{spec}");
        assert_eq!(filter.max(), LevelFilter::Trace, "{spec}");
    }
    let skipped = Filter::parse("warn,d=bogus,e=,=error");
    assert_eq!((skipped.level_for("d"), skipped.level_for("e"), skipped.level_for("")), (LevelFilter::Warn, LevelFilter::Warn, LevelFilter::Warn));
    let default = Filter::parse("");
    for hostile in ["", "=", ",,", "x=bogus", " = , = ", "=trace"] {
        let filter = Filter::parse(hostile);
        assert_eq!(filter, default, "{hostile:?}");
        assert_eq!((filter.level_for("x"), filter.max()), (LevelFilter::Error, LevelFilter::Error), "{hostile:?}");
    }
}

// Dates whose mistakes look plausible: leap days, a century year without one, the epoch (and a
// clock before it), and the milliseconds of the instant.
#[test]
fn timestamps_are_utc_with_milliseconds_across_leap_days() {
    use std::time::Duration;
    let at = |millis: u64| timestamp(craft_host::time::UNIX_EPOCH + Duration::from_millis(millis));
    // 2024-02-29T00:00:00Z is 1_709_164_800 s after the epoch.
    assert_eq!(at(1_709_164_800_250), "2024-02-29T00:00:00.250Z");
    assert_eq!(at(1_709_251_199_999), "2024-02-29T23:59:59.999Z");
    assert_eq!(at(1_709_251_200_000), "2024-03-01T00:00:00.000Z", "the day after a leap day is 1 March");
    // 2000 is divisible by 400 and has a 29 February; 2100 is a century year that has none.
    assert_eq!(at(951_782_400_000), "2000-02-29T00:00:00.000Z");
    assert_eq!(at(4_107_542_399_000), "2100-02-28T23:59:59.000Z");
    assert_eq!(at(4_107_542_400_000), "2100-03-01T00:00:00.000Z", "2100 has no 29 February");
    assert_eq!(at(0), "1970-01-01T00:00:00.000Z");
    assert_eq!(at(1), "1970-01-01T00:00:00.001Z");
    let before = craft_host::time::UNIX_EPOCH.checked_sub(Duration::from_secs(5)).unwrap();
    assert_eq!(timestamp(before), "1970-01-01T00:00:00.000Z", "a clock before the epoch reads as the epoch");
}

// Lines logged before the file opens reach it in order, a flood before then keeps its first
// MAX_PENDING lines plus one note that the rest were dropped, and a runaway log stops at its size
// cap with one note and adds nothing after it.
#[test]
fn a_sink_keeps_early_lines_bounded_and_stops_at_its_size_cap() {
    let dir = temp_dir("sink");
    std::fs::create_dir_all(&dir).unwrap();
    let early = dir.join("early.log");
    let mut sink = Sink::new(MAX_FILE_BYTES);
    let extra = 3;
    for i in 0..MAX_PENDING + extra {
        sink.write(&format!("line {i}\n"));
    }
    sink.attach(std::fs::File::create(&early).unwrap());
    sink.write("after\n");
    let text = read(&early);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), MAX_PENDING + 2, "the kept lines, one note, the line after attaching");
    let kept: Vec<String> = (0..MAX_PENDING).map(|i| format!("line {i}")).collect();
    assert_eq!(lines[..MAX_PENDING], kept[..]);
    assert_eq!(lines.iter().filter(|line| line.contains("dropped")).count(), 1);
    assert!(lines[MAX_PENDING].starts_with(&format!("{extra} ")), "{}", lines[MAX_PENDING]);
    assert_eq!(lines[MAX_PENDING + 1], "after");

    let capped = dir.join("capped.log");
    let line = "0123456789\n";
    let max_bytes = u64::try_from(line.len() * 3 / 2).unwrap();
    let mut sink = Sink::new(max_bytes);
    sink.attach(std::fs::File::create(&capped).unwrap());
    sink.write(line);
    sink.write(line);
    let at_cap = read(&capped);
    let lines: Vec<&str> = at_cap.lines().collect();
    assert_eq!(lines.len(), 2, "{at_cap}");
    assert_eq!(lines[0], line.trim_end());
    assert!(lines[1].contains(&max_bytes.to_string()), "one note naming the cap: {at_cap}");
    for _ in 0..3 {
        sink.write(line);
    }
    assert_eq!(read(&capped), at_cap, "nothing follows the note");
    let _ = std::fs::remove_dir_all(&dir);
}

// An attachment failure must report the path, stop buffering for a file, and leave stderr usable.
#[test]
fn attaching_to_an_unusable_directory_reports_an_error_and_keeps_logging() {
    use log::Log;

    const CHILD: &str = "CRAFT_LOG_ATTACH_TRIAL_CHILD";
    const MESSAGE: &str = "logging survives an unusable directory";
    if std::env::var_os(CHILD).is_none() {
        // A child process makes the real stderr write observable without replacing the logger's sink.
        let output = std::process::Command::new(std::env::current_exe().expect("test executable"))
            .args(["--exact", "logs::logs_tests::attaching_to_an_unusable_directory_reports_an_error_and_keeps_logging", "--nocapture"])
            .env(CHILD, "1")
            .output()
            .expect("child trial ran");
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        assert!(String::from_utf8_lossy(&output.stderr).contains(MESSAGE), "later records still reach standard error");
        return;
    }
    let blocked = temp_dir("unusable");
    std::fs::write(&blocked, "not a directory").expect("block the log directory");
    let logger = AppLogger::new(NAMES, Filter::parse("info"), true);
    logger.log(&log::Record::builder().level(log::Level::Info).target("craft_logs_trial").args(format_args!("early record")).build());
    let error = logger.attach_dir(&blocked).expect_err("a file cannot be a log directory");
    assert!(error.starts_with(&format!("{}:", blocked.display())), "{error}");
    logger.log(&log::Record::builder().level(log::Level::Error).target("craft_logs_trial").args(format_args!("{MESSAGE}")).build());
    let sink = logger.sink.lock().expect("sink");
    assert!(sink.file.is_none() && sink.pending.is_empty(), "no records wait for a file that cannot open");
    drop(sink);
    std::fs::remove_file(blocked).expect("remove the blocked path");
}

// A clock far past chrono's year range keeps its full year through the 400-year cycle, never a
// reset to the epoch. Windows' SystemTime holds only up to about year 30828, so the test runs on
// the other native targets.
#[cfg(all(not(windows), not(target_arch = "wasm32")))]
#[test]
fn timestamps_far_past_year_9999_keep_their_full_year() {
    use std::time::Duration;
    // `u64::MAX / 2` seconds is `i64::MAX` seconds.
    let at = |secs: u64| craft_host::time::UNIX_EPOCH.checked_add(Duration::from_secs(secs)).expect("representable on this target");
    assert_eq!(timestamp(at(u64::MAX / 2)), "292277026596-12-04T15:30:07.000Z");
    assert_eq!(timestamp(at(10_000_000_000_000)), "318857-05-20T17:46:40.000Z");
}

// A line carries the time, the padded level, the thread, the target and the message; a message's
// own trailing line break is dropped.
#[test]
fn a_line_carries_time_level_thread_target_and_message() {
    assert_eq!(
        format_line("2026-10-08T07:59:17.728Z", log::Level::Info, "main", "photocraft", "rendering with Mesa (Vulkan, IntegratedGpu)"),
        "2026-10-08T07:59:17.728Z INFO  [main] photocraft: rendering with Mesa (Vulkan, IntegratedGpu)\n"
    );
    assert_eq!(format_line("t", log::Level::Error, "w", "x", "a\tb\n"), "t ERROR [w] x: a\tb\n");
    assert_eq!(format_line("t", log::Level::Error, "w", "x", "a\r\n"), "t ERROR [w] x: a\n");
}

// A record escapes line breaks and other control characters in all its text fields.
#[test]
fn a_record_is_one_line_without_control_characters() {
    let line = format_line("t\n\u{1b}", log::Level::Info, "w\nx", "y\r", "ok\nt ERROR [w] x: forged\u{1b}[2J\0\u{85}\u{2028}é");
    assert_eq!(line, "t\\n\\u{1b} INFO  [w\\nx] y\\r: ok\\nt ERROR [w] x: forged\\u{1b}[2J\\u{0}\\u{85}\\u{2028}é\n");
}

// The paths of this run's log and of the earlier ones, latest first, without the log of an instance that still runs.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_log_paths_are_this_runs_and_the_earlier_ones() {
    let dir = temp_dir("paths");
    let logger = AppLogger::new(NAMES, Filter::parse("info"), false);
    assert_eq!(logger.log_paths(), LogPaths::default(), "no directory yet");
    std::fs::create_dir_all(&dir).expect("make the directory");
    let at = |secs| std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs);
    let write = |name: &str, secs| {
        let path = dir.join(name);
        std::fs::write(&path, "x").expect("write a log");
        File::options().write(true).open(&path).and_then(|f| f.set_modified(at(secs))).expect("date it");
        path
    };
    // Rotating makes them `.1` and `.2`.
    write("photocraft.log", 400);
    write("photocraft.1.log", 200);
    let ended = write("photocraft-4000000001.log", 300);
    let retired = write("photocraft-4000000002.1.log", 100);
    write("photocraft-4000000003.log", 500);
    write("crash-20000.log", 600);
    std::fs::create_dir(dir.join("photocraft-4000000004.1.log")).expect("make a folder with a log's name");
    let running = HeldFile(craft_atomic::open_lock_file(&dir.join("photocraft-4000000003.lock")).expect("open the lock"));
    assert!(try_hold(&running.0).expect("lock"));
    let current = logger.attach_dir(&dir).expect("attach");
    let paths = logger.log_paths();
    assert_eq!(paths.current, Some(current));
    assert_eq!(paths.earlier, [dir.join("photocraft.1.log"), ended, dir.join("photocraft.2.log"), retired]);
    // A second instance: the first one's log is no earlier run while the first one runs.
    let second = AppLogger::new(NAMES, Filter::parse("info"), false);
    let own = second.attach_dir(&dir).expect("attach");
    assert_eq!(second.log_paths().current, Some(own.clone()));
    assert!(!second.log_paths().earlier.contains(&dir.join("photocraft.log")));
    assert!(!logger.log_paths().earlier.contains(&own));
    // Handed over, its log can be renamed by the new instance at any time.
    logger.hand_over();
    assert_eq!(logger.log_paths().current, None);
    assert!(logger.take_back());
    assert_eq!(logger.log_paths().current, Some(dir.join("photocraft.log")));
    // Once the first one has ended, its log is an earlier run's.
    drop(logger);
    assert!(second.log_paths().earlier.contains(&dir.join("photocraft.log")));
    drop((second, running));
    let _ = std::fs::remove_dir_all(&dir);
}

// The logger applies its filter before anything is kept: a record logged before the directory is
// known reaches the file first, a filtered-out record never does, and later records follow.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_logger_filters_records_and_writes_them_to_the_attached_file() {
    use log::Log;
    let dir = temp_dir("logger");
    let logger = AppLogger::new(NAMES, Filter::parse(&NAMES.default_filter()), false);
    let record = |level, target: &'static str, msg: &'static str| {
        logger.log(&log::Record::builder().level(level).target(target).args(format_args!("{msg}")).build());
    };
    record(log::Level::Info, "photocraft", "before the settings directory");
    record(log::Level::Info, "wgpu_core::device", "too chatty");
    let path = logger.attach_dir(&dir).expect("attach");
    assert_eq!(path, dir.join(NAMES.file()));
    record(log::Level::Warn, "wgpu_hal::vulkan", "a real warning");
    record(log::Level::Error, "photocraft_gpu::guard", "recovered from a panic: boom");
    record(log::Level::Debug, "photocraft", "below info");
    let text = read(&path);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 3, "{text}");
    assert!(lines[0].contains(" INFO  [") && lines[0].ends_with("photocraft: before the settings directory"), "{text}");
    assert!(lines[1].ends_with("wgpu_hal::vulkan: a real warning"), "{text}");
    assert!(lines[2].contains(" ERROR [") && lines[2].ends_with("photocraft_gpu::guard: recovered from a panic: boom"), "{text}");
    assert!(logger.enabled(&log::Metadata::builder().level(log::Level::Info).target("photocraft_ui").build()));
    assert!(!logger.enabled(&log::Metadata::builder().level(log::Level::Info).target("naga").build()));
    drop(logger);
    let _ = std::fs::remove_dir_all(&dir);
}

// The HTTP client writes whole requests, tokens among them, at trace level. The logger keeps them out
// of the file under the widest filters, also when it is handed the record without being asked first.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_logger_writes_no_request_of_the_http_client() {
    use log::Log;
    for spec in ["trace", "ureq_proto::util=trace,ureq::util=trace"] {
        let dir = temp_dir("http");
        let logger = AppLogger::new(NAMES, Filter::parse(spec), false);
        let path = logger.attach_dir(&dir).expect("attach");
        for target in ["ureq_proto::util", "ureq::util"] {
            for (level, message) in [(log::Level::Trace, "Authorization: Bearer needle"), (log::Level::Debug, "a line without a request")] {
                let metadata = log::Metadata::builder().level(level).target(target).build();
                assert_eq!(logger.enabled(&metadata), level == log::Level::Debug, "{spec}: {target} at {level}");
                logger.log(&log::Record::builder().metadata(metadata).args(format_args!("{message}")).build());
            }
        }
        let text = read(&path);
        assert!(!text.contains("needle"), "{spec}: {text}");
        assert_eq!(text.matches("a line without a request").count(), 2, "{spec}: {text}");
        drop(logger);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// A run that hands its log over to the instance it starts in its place (a restart) keeps running,
// yet the new instance rotates that run's log to app.1.log instead of writing app-<pid>.log.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_handed_over_log_rotates_on_the_next_start() {
    use log::Log;
    let dir = temp_dir("hand-over");
    let first = AppLogger::new(NAMES, Filter::parse("info"), false);
    let record = |logger: &AppLogger, msg: &'static str| {
        logger.log(&log::Record::builder().level(log::Level::Info).target("photocraft").args(format_args!("{msg}")).build());
    };
    assert_eq!(first.attach_dir(&dir).expect("attach"), dir.join(NAMES.file()));
    record(&first, "the run that failed");
    first.hand_over();
    record(&first, "after the hand-over");
    let current = read(&dir.join(NAMES.file()));
    assert!(current.contains("photocraft: the run that failed\n"), "{current}");
    assert!(current.ends_with("photocraft: after the hand-over\n"), "{current}");
    let next = AppLogger::new(NAMES, Filter::parse("info"), false);
    assert_eq!(next.attach_dir(&dir).expect("attach again"), dir.join(NAMES.file()));
    let previous = read(&dir.join("photocraft.1.log"));
    assert!(previous.contains("photocraft: the run that failed\n"), "{previous}");
    assert!(previous.ends_with("photocraft: after the hand-over\n"), "{previous}");
    record(&first, "after the next attach");
    let previous = read(&dir.join("photocraft.1.log"));
    assert!(previous.ends_with("photocraft: after the next attach\n"), "{previous}");
    record(&next, "the replacement run");
    let current = read(&dir.join(NAMES.file()));
    assert!(!current.contains("photocraft: after the next attach\n"), "{current}");
    assert!(current.ends_with("photocraft: the replacement run\n"), "{current}");
    assert!(!dir.join(format!("photocraft-{}.log", std::process::id())).exists());
    drop((first, next));
    let _ = std::fs::remove_dir_all(&dir);
}

// A log that was handed over is no ended run's while its run goes on, whatever name later starts give it. Taking it back
// fails once another start has moved it, also when that start's run has ended.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_handed_over_log_is_no_earlier_one_while_its_run_goes_on() {
    use log::Log;
    let dir = temp_dir("hand-over-paths");
    let start = || {
        let logger = AppLogger::new(NAMES, Filter::parse("info"), false);
        assert_eq!(logger.attach_dir(&dir).expect("attach"), dir.join(NAMES.file()));
        logger
    };
    let numbered = |n: usize| dir.join(NAMES.numbered(n));
    let first = start();
    first.hand_over();
    assert_eq!(first.log_paths(), LogPaths { current: None, earlier: Vec::new() }, "before the next start");
    let second = start();
    assert_eq!(second.log_paths(), LogPaths { current: Some(numbered(0)), earlier: Vec::new() }, "after it");
    drop(second);
    assert!(!first.take_back(), "the second run's log has the name");
    assert_eq!(first.log_paths(), LogPaths { current: None, earlier: vec![numbered(0)] });
    first.log(&log::Record::builder().level(log::Level::Info).target("photocraft").args(format_args!("still here")).build());
    assert!(read(&numbered(1)).ends_with("photocraft: still here\n"));
    let third = start();
    assert_eq!(third.log_paths().earlier, [numbered(1)], "the first run's log is the second one now");
    drop(first);
    let mut earlier = third.log_paths().earlier;
    earlier.sort_unstable();
    assert_eq!(earlier, [numbered(1), numbered(2)], "the first run has ended");
    drop(third);
    drop(start());
    let left = (0..=KEEP).filter(|&n| dir.join(NAMES.writer_lock(n)).exists()).count();
    assert_eq!(left, 0, "a start removes the locks of ended runs");
    let _ = std::fs::remove_dir_all(&dir);
}

// A log that is still written does not move without the lock that says so, or it would pass for one of an ended run.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_handed_over_log_stays_when_its_lock_cannot_move() {
    let dir = temp_dir("hand-over-blocked");
    let logger = || AppLogger::new(NAMES, Filter::parse("info"), false);
    let numbered = |n: usize| dir.join(NAMES.numbered(n));
    let first = logger();
    assert_eq!(first.attach_dir(&dir).expect("attach"), numbered(0));
    first.hand_over();
    let second = logger();
    assert_eq!(second.attach_dir(&dir).expect("attach"), numbered(0));
    drop(second);
    std::fs::write(numbered(2), "older").expect("write the oldest log");
    let in_the_way = dir.join(NAMES.writer_lock(2));
    std::fs::create_dir(&in_the_way).expect("block the name of the moved lock");
    let third = logger();
    third.attach_dir(&dir).expect_err("the lock cannot move");
    assert!(is_held(&dir.join(NAMES.writer_lock(1))), "the first run's log keeps its lock");
    assert_eq!(read(&numbered(2)), "older", "no log is lost");
    let mut paths = third.log_paths();
    paths.earlier.sort_unstable();
    let mut ended = vec![numbered(0), numbered(2)];
    ended.sort_unstable();
    assert_eq!(paths, LogPaths { current: None, earlier: ended }, "the first run goes on");
    std::fs::remove_dir(&in_the_way).expect("free the name");
    assert_eq!(third.attach_dir(&dir).expect("attach"), numbered(0));
    assert_eq!(third.log_paths(), LogPaths { current: Some(numbered(0)), earlier: vec![numbered(1)] });
    assert!(is_held(&dir.join(NAMES.writer_lock(2))), "the lock moved with the log");
    drop((first, third));
    let _ = std::fs::remove_dir_all(&dir);
}

// Two runs still write their logs, and the older log cannot be replaced: each log keeps the lock of its own run.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn both_writer_locks_stay_when_a_log_cannot_move() {
    let dir = temp_dir("locks-stay");
    std::fs::create_dir_all(&dir).expect("create the folder");
    let [newer, older] = [1, 2].map(|n| dir.join(NAMES.writer_lock(n)));
    let hold = |path: &Path| {
        let lock = HeldFile(craft_atomic::open_lock_file(path).expect("open the lock"));
        assert!(try_hold(&lock.0).expect("lock"));
        lock
    };
    let locks = [hold(&newer), hold(&older)];
    std::fs::write(dir.join(NAMES.numbered(1)), "newer").expect("write the log");
    // No file can take the name of a folder.
    std::fs::create_dir(dir.join(NAMES.numbered(2))).expect("block the name of the moved log");
    move_log(&dir, NAMES, 2).expect_err("the log cannot move");
    assert_eq!([is_held(&newer), is_held(&older)], [true, true]);
    let [first, second] = locks;
    drop(second);
    assert_eq!([is_held(&newer), is_held(&older)], [true, false], "each lock has its own name again");
    drop(first);
    assert!(!is_held(&newer));
    let _ = std::fs::remove_dir_all(&dir);
}

// A run that cannot mark its log as still written keeps it, and the next start writes a log of its own.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_log_without_a_writer_lock_is_not_handed_over() {
    let dir = temp_dir("hand-over-no-lock");
    let first = AppLogger::new(NAMES, Filter::parse("info"), false);
    let path = first.attach_dir(&dir).expect("attach");
    assert_eq!(path, dir.join(NAMES.file()));
    std::fs::create_dir(dir.join(NAMES.writer_lock(0))).expect("block the lock's name");
    first.hand_over();
    let next = AppLogger::new(NAMES, Filter::parse("info"), false);
    let own = dir.join(NAMES.instance_log(std::process::id()));
    assert_eq!(next.attach_dir(&dir).expect("attach the next run"), own);
    assert_eq!(next.log_paths(), LogPaths { current: Some(own), earlier: Vec::new() }, "the first run goes on");
    assert_eq!(first.log_paths(), LogPaths { current: Some(path), earlier: Vec::new() });
    assert!(first.take_back(), "it was not given away");
    drop((first, next));
    let _ = std::fs::remove_dir_all(&dir);
}

// A run whose file was closed after the hand-over still finds that its log was moved.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_moved_log_is_not_taken_back_without_its_file() {
    let dir = temp_dir("take-back-closed");
    let first = AppLogger::new(NAMES, Filter::parse("info"), false);
    assert_eq!(first.attach_dir(&dir).expect("attach"), dir.join(NAMES.file()));
    first.hand_over();
    first.sink.lock().expect("lock the sink").close();
    drop(rotate(&dir, NAMES).expect("next start"));
    assert!(!first.take_back(), "the next start's log has the name");
    assert_eq!(first.log_paths().current, None);
    drop(first);
    let _ = std::fs::remove_dir_all(&dir);
}

// Without a file, this run has no log to attach to a report, and the directory's earlier logs are still listed.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_run_on_standard_error_only_has_no_current_log() {
    let dir = temp_dir("stderr-only-paths");
    std::fs::create_dir_all(&dir).expect("make the directory");
    std::fs::write(dir.join(NAMES.file()), "x").expect("write a log");
    let logger = AppLogger::new(NAMES, Filter::parse("info"), false);
    let path = logger.attach_dir(&dir).expect("attach");
    assert_eq!(logger.log_paths().current, Some(path));
    logger.stderr_only();
    assert_eq!(logger.log_paths(), LogPaths { current: None, earlier: vec![dir.join("photocraft.1.log")] });
    drop(logger);
    let _ = std::fs::remove_dir_all(&dir);
}

// A side-by-side instance that hands over keeps its pid log's lock, so another start does not prune
// that log while it is written, and a replacement with the same pid (a Unix restart) appends to
// the log instead of truncating the failed run's records.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_restart_under_the_same_pid_keeps_the_instance_log() {
    use log::Log;
    let dir = temp_dir("pid-restart");
    let record = |logger: &AppLogger, msg: &'static str| {
        logger.log(&log::Record::builder().level(log::Level::Info).target("photocraft").args(format_args!("{msg}")).build());
    };
    let primary = rotate(&dir, NAMES).expect("primary start");
    let instance = dir.join(format!("photocraft-{}.log", std::process::id()));
    let second = AppLogger::new(NAMES, Filter::parse("info"), false);
    assert_eq!(second.attach_dir(&dir).expect("attach"), instance);
    record(&second, "the run that failed");
    second.hand_over();

    // Finished instance logs newer than the handed-over one: pruning keeps only KEEP of them.
    let old = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1);
    File::options().write(true).open(&instance).expect("open").set_modified(old).expect("age");
    for n in 1..=KEEP + 1 {
        std::fs::write(dir.join(format!("photocraft-{}.log", u32::MAX - u32::try_from(n).expect("n"))), "done").expect("write");
    }
    let lock = File::options().read(true).write(true).open(dir.join(format!("photocraft-{}.lock", std::process::id()))).expect("lock");
    assert!(!try_hold(&lock).expect("try lock"), "a handed-over instance log stays locked, so no other start prunes it");
    drop(lock);
    // An `exec` closes the old image's lock before the replacement reopens the log; a start
    // pruning in between leaves this process's log alone.
    drop(second);
    prune_instance_logs(&dir, NAMES, None);
    assert!(instance.exists(), "this process's own instance log is not pruned");

    let replacement = AppLogger::new(NAMES, Filter::parse("info"), false);
    assert_eq!(replacement.attach_dir(&dir).expect("attach again"), instance);
    record(&replacement, "the replacement run");
    let text = read(&instance);
    // Without a process identity (Windows, which has no `exec`) the log starts over.
    assert_eq!(text.contains("photocraft: the run that failed\n"), process_start().is_some(), "{text}");
    assert!(text.ends_with("photocraft: the replacement run\n"), "{text}");
    drop((primary, replacement));
    let _ = std::fs::remove_dir_all(&dir);
}

// Another process's instance log whose lock is released for an `exec` restart, marked by its
// restart marker, is not pruned before the replacement reopens it.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn pruning_keeps_another_instance_log_that_is_restarting() {
    let dir = temp_dir("prune-restarting");
    std::fs::create_dir_all(&dir).expect("dir");
    let pid = u32::MAX - 100;
    let restarting = dir.join(format!("photocraft-{pid}.log"));
    std::fs::write(&restarting, "before exec").expect("write");
    let old = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1);
    File::options().write(true).open(&restarting).expect("open").set_modified(old).expect("age");
    std::fs::write(dir.join(format!("photocraft-{pid}.restart")), "").expect("marker");
    for n in 1..=KEEP + 1 {
        std::fs::write(dir.join(format!("photocraft-{}.log", u32::MAX - u32::try_from(n).expect("n"))), "done").expect("write");
    }
    prune_instance_logs(&dir, NAMES, None);
    assert!(restarting.exists(), "a log with a restart marker is not pruned");
    let others = (1..=KEEP + 1).filter(|&n| dir.join(format!("photocraft-{}.log", u32::MAX - u32::try_from(n).expect("n"))).exists()).count();
    assert_eq!(others, KEEP, "finished logs past KEEP are still pruned");

    // A marker left by a handover whose replacement never started stops protecting the log.
    File::options().write(true).open(dir.join(format!("photocraft-{pid}.restart"))).expect("open").set_modified(old).expect("age");
    prune_instance_logs(&dir, NAMES, None);
    assert!(!restarting.exists(), "a log with a stale restart marker is pruned");
    let _ = std::fs::remove_dir_all(&dir);
}

// An instance can hold a lock file that can be written but not read, and its log stays.
#[cfg(unix)]
#[test]
fn pruning_keeps_the_log_of_an_instance_whose_lock_cannot_be_read() {
    use std::os::unix::fs::PermissionsExt;
    let dir = temp_dir("prune-write-only-lock");
    std::fs::create_dir_all(&dir).expect("dir");
    let pid = u32::MAX - 100;
    let (running, lock_path) = (dir.join(format!("photocraft-{pid}.log")), dir.join(format!("photocraft-{pid}.lock")));
    std::fs::write(&running, "running").expect("write");
    let old = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1);
    File::options().write(true).open(&running).expect("open").set_modified(old).expect("age");
    std::fs::write(&lock_path, "").expect("lock file");
    std::fs::set_permissions(&lock_path, std::fs::Permissions::from_mode(0o222)).expect("mode");
    if File::open(&lock_path).is_ok() {
        // This process bypasses file modes (root), so the unreadable lock cannot be made here.
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }
    let lock = craft_atomic::open_lock_file(&lock_path).expect("open lock");
    assert!(try_hold(&lock).expect("lock"));
    for n in 1..=KEEP + 1 {
        std::fs::write(dir.join(format!("photocraft-{}.log", u32::MAX - u32::try_from(n).expect("n"))), "done").expect("write");
    }
    prune_instance_logs(&dir, NAMES, None);
    assert!(running.exists(), "the log of a running instance is not pruned");
    drop(lock);
    let _ = std::fs::remove_dir_all(&dir);
}

// A lock file that this process may not open can be held, so its log stays. Something that is no file
// has the name of the other lock: nobody holds it, and its log goes.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn pruning_keeps_the_log_of_an_instance_whose_lock_cannot_be_opened() {
    let dir = temp_dir("prune-refused-lock");
    std::fs::create_dir_all(&dir).expect("dir");
    let (denied, no_file) = (u32::MAX - 100, u32::MAX - 101);
    let log = |pid: u32| dir.join(format!("photocraft-{pid}.log"));
    let lock = |pid: u32| dir.join(format!("photocraft-{pid}.lock"));
    let old = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1);
    for pid in [denied, no_file] {
        std::fs::write(log(pid), "old").expect("write");
        File::options().write(true).open(log(pid)).expect("open").set_modified(old).expect("age");
    }
    std::fs::create_dir(lock(no_file)).expect("folder");
    std::fs::write(lock(denied), "").expect("lock file");
    let writable = std::fs::metadata(lock(denied)).expect("lock file").permissions();
    let mut read_only = writable.clone();
    read_only.set_readonly(true);
    std::fs::set_permissions(lock(denied), read_only).expect("mode");
    // A process that bypasses file modes (root) can open the file, so the refusal cannot be made here.
    let refused = File::options().write(true).open(lock(denied)).is_err();
    for n in 1..=KEEP + 1 {
        std::fs::write(log(u32::MAX - u32::try_from(n).expect("n")), "done").expect("write");
    }
    prune_instance_logs(&dir, NAMES, None);
    assert!(!refused || log(denied).exists(), "the log of an instance that may be running is not pruned");
    assert!(!log(no_file).exists(), "the log of a finished instance is pruned");
    if lock(denied).exists() {
        std::fs::set_permissions(lock(denied), writable).expect("mode");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

// A fresh start whose pid matches a finished instance's log (the operating system reused the pid)
// starts that log over instead of appending to an unrelated run; so does a start after a
// hand-over that was taken back.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_reused_pid_starts_its_instance_log_over() {
    use log::Log;
    let dir = temp_dir("pid-reuse");
    let record = |logger: &AppLogger, msg: &'static str| {
        logger.log(&log::Record::builder().level(log::Level::Info).target("photocraft").args(format_args!("{msg}")).build());
    };
    let primary = rotate(&dir, NAMES).expect("primary start");
    let instance = dir.join(format!("photocraft-{}.log", std::process::id()));
    std::fs::write(&instance, "an unrelated finished run\n").expect("write");

    let fresh = AppLogger::new(NAMES, Filter::parse("info"), false);
    assert_eq!(fresh.attach_dir(&dir).expect("attach"), instance);
    record(&fresh, "the new run");
    assert_eq!(read(&instance).lines().map(|l| l.ends_with("photocraft: the new run")).collect::<Vec<_>>(), [true]);

    fresh.hand_over();
    assert!(fresh.take_back(), "an instance log keeps its own lock");
    drop(fresh);
    let after = AppLogger::new(NAMES, Filter::parse("info"), false);
    assert_eq!(after.attach_dir(&dir).expect("attach again"), instance);
    record(&after, "after a taken-back hand-over");
    let text = read(&instance);
    assert!(!text.contains("the new run"), "{text}");
    assert!(text.ends_with("photocraft: after a taken-back hand-over\n"), "{text}");
    drop(after);

    // A marker left by an instance that ended between its hand-over and its `exec`: where the
    // process identity is known, one holding another process's identity (or an oversized one),
    // and elsewhere any marker, fresh or old. A marker holding this process's
    // identity is a delayed restart and is appended to at any age.
    let marker = dir.join(format!("photocraft-{}.restart", std::process::id()));
    let start_with_marker = |contents: &str, old: bool, kept: bool| {
        std::fs::write(&instance, "the run that left the marker\n").expect("write");
        std::fs::write(&marker, contents).expect("marker");
        if old {
            let at = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1);
            File::options().write(true).open(&marker).expect("open").set_modified(at).expect("age");
        }
        let next = AppLogger::new(NAMES, Filter::parse("info"), false);
        assert_eq!(next.attach_dir(&dir).expect("attach after a marker"), instance);
        record(&next, "the next run");
        let text = read(&instance);
        assert_eq!(text.contains("the run that left the marker"), kept, "{contents:?} old={old}: {text}");
        assert!(text.ends_with("photocraft: the next run\n"), "{text}");
        assert!(!marker.exists(), "the marker is removed");
    };
    match process_start() {
        Some(identity) => {
            start_with_marker("another boot 1", false, false);
            start_with_marker(&format!("{identity}\n{}", " ".repeat(1024)), false, false);
            start_with_marker(&identity, true, true);
        }
        None => {
            start_with_marker("", false, false);
            start_with_marker("", true, false);
        }
    }
    drop(primary);
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_os = "linux")]
#[test]
fn a_process_whose_name_is_no_text_has_an_identity() {
    let identity = process_start();
    std::fs::write("/proc/self/comm", b"\xff) 1").expect("set the name");
    let stat = std::fs::read("/proc/self/stat").expect("read stat");
    assert!(stat.windows(6).any(|part| part == b"(\xff) 1)"), "the test needs a name that is not UTF-8");
    assert!(identity.is_some() && process_start() == identity);
}

// A restart whose marker could not be written, or holds no process identity (what a hand-over
// writes where `process_start` is `None`), starts a new instance log but keeps the earlier run's
// records in `<stem>-<pid>.<n>.log`, which pruning counts like other finished logs.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_restart_without_a_trusted_marker_keeps_the_earlier_records() {
    use log::Log;
    let dir = temp_dir("untrusted-marker");
    let record = |logger: &AppLogger, msg: &'static str| {
        logger.log(&log::Record::builder().level(log::Level::Info).target("photocraft").args(format_args!("{msg}")).build());
    };
    let primary = rotate(&dir, NAMES).expect("primary start");
    let pid = std::process::id();
    let instance = dir.join(format!("photocraft-{pid}.log"));
    let marker = dir.join(format!("photocraft-{pid}.restart"));
    let restart = |label: &'static str, before: &'static str, after: &'static str| {
        let next = AppLogger::new(NAMES, Filter::parse("info"), false);
        assert_eq!(next.attach_dir(&dir).expect("attach"), instance, "{label}");
        record(&next, after);
        let text = read(&instance);
        assert!(text.ends_with(&format!("photocraft: {after}\n")), "{label}: {text}");
        let mut kept = text;
        for entry in std::fs::read_dir(&dir).expect("list").flatten() {
            if entry.file_name().to_str().is_some_and(|n| NAMES.is_retired_log(n)) {
                kept.push_str(&read(&entry.path()));
            }
        }
        assert!(kept.contains(&format!("photocraft: {before}\n")), "{label}: the earlier records are kept: {kept}");
        next
    };

    // The marker cannot be written: a directory is in its place.
    let first = AppLogger::new(NAMES, Filter::parse("info"), false);
    assert_eq!(first.attach_dir(&dir).expect("attach"), instance);
    record(&first, "the run whose marker failed");
    std::fs::create_dir_all(&marker).expect("block the marker");
    first.hand_over();
    drop(first);
    let second = restart("failed marker", "the run whose marker failed", "after a failed marker");
    let _ = std::fs::remove_dir_all(&marker);
    second.hand_over();
    // The marker holds no process identity, as on a system where it cannot be read.
    std::fs::write(&marker, "").expect("empty marker");
    drop(second);
    drop(restart("no identity", "after a failed marker", "after an empty marker"));

    // Moved-aside logs are pruned to the newest KEEP, the one a start adds included.
    let old = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1);
    for n in 3..=u32::try_from(KEEP).expect("KEEP") + 4 {
        let path = dir.join(format!("photocraft-{pid}.{n}.log"));
        std::fs::write(&path, "done").expect("write");
        File::options().write(true).open(&path).expect("open").set_modified(old).expect("age");
    }
    // The log moved aside now is kept even when it was last written before the others.
    File::options().write(true).open(&instance).expect("open").set_modified(old).expect("age");
    drop(restart("pruning", "after an empty marker", "after pruning"));
    let retired =
        std::fs::read_dir(&dir).expect("list").flatten().filter(|e| e.file_name().to_str().is_some_and(|n| NAMES.is_retired_log(n))).count();
    assert_eq!(retired, KEEP, "moved-aside logs past KEEP are pruned");
    assert!(instance.exists(), "the live instance log is not a moved-aside log");
    drop(primary);
    let _ = std::fs::remove_dir_all(&dir);
}

// A dropped logger or log file unlocks its lock while another copy of the lock's descriptor is
// still open, as one is in a child process that another thread is starting, so the next start in
// this process takes the log instead of finding it in use.
#[cfg(unix)]
#[test]
fn a_dropped_lock_is_released_while_a_copy_of_its_descriptor_is_open() {
    let dir = temp_dir("lock-copy");
    let primary = rotate(&dir, NAMES).expect("primary start");
    let instance = dir.join(format!("photocraft-{}.log", std::process::id()));
    let first = AppLogger::new(NAMES, Filter::parse("info"), false);
    assert_eq!(first.attach_dir(&dir).expect("attach"), instance);
    let instance_copy = first.owner.lock().unwrap().as_ref().expect("instance lock").file.0.try_clone().expect("copy the instance lock");
    drop(first);
    let next = AppLogger::new(NAMES, Filter::parse("info"), false);
    assert_eq!(next.attach_dir(&dir).expect("attach while a copy of the earlier lock is open"), instance);
    drop(next);

    let owner_copy = primary.owner.as_ref().expect("owner lock").0.try_clone().expect("copy the owner lock");
    drop(primary);
    let again = rotate(&dir, NAMES).expect("start after the primary");
    assert_eq!(again.path, dir.join(NAMES.file()), "the owner lock is free, so this start writes the shared log");
    drop(again);
    drop(instance_copy);
    drop(owner_copy);
    let _ = std::fs::remove_dir_all(&dir);
}

// The log a start has just moved aside is kept when pruning, even against archives with newer or
// equal modification times; an older archive is removed instead.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn pruning_keeps_the_new_archive_when_modification_times_tie() {
    let dir = temp_dir("archive-ties");
    let primary = rotate(&dir, NAMES).expect("primary start");
    let pid = std::process::id();
    let instance = dir.join(NAMES.instance_log(pid));
    std::fs::write(&instance, "earlier run\n").expect("write instance");
    let future = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(4_102_444_800);
    for n in 2..=u32::try_from(KEEP).expect("KEEP") + 1 {
        let path = dir.join(NAMES.retired_log(pid, n));
        std::fs::write(&path, "older archive\n").expect("write archive");
        File::options().write(true).open(&path).expect("open").set_modified(future).expect("date archive");
    }
    let next = rotate(&dir, NAMES).expect("next start");
    let archived = dir.join(NAMES.retired_log(pid, 1));
    assert_eq!(read(&archived), "earlier run\n", "rotation protects its new archive even against future timestamps");
    assert!(!dir.join(NAMES.retired_log(pid, 2)).exists(), "an older archive is evicted instead");

    for n in 1..=u32::try_from(KEEP).expect("KEEP") + 1 {
        let path = dir.join(NAMES.retired_log(pid, n));
        if n != 1 {
            std::fs::write(&path, "older archive\n").expect("write archive");
        }
        File::options().write(true).open(&path).expect("open").set_modified(future).expect("tie archive times");
    }
    prune_instance_logs(&dir, NAMES, Some(&archived));
    assert_eq!(read(&archived), "earlier run\n", "a path tie cannot evict the protected archive");
    let retired =
        std::fs::read_dir(&dir).expect("list").flatten().filter(|e| e.file_name().to_str().is_some_and(|n| NAMES.is_retired_log(n))).count();
    assert_eq!(retired, KEEP, "the protected archive counts toward KEEP");
    drop((primary, next));
    let _ = std::fs::remove_dir_all(&dir);
}

// A second logger leaves a held instance log alone and reports no current file.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_held_instance_log_is_not_shared_with_a_second_logger() {
    let dir = temp_dir("held-instance");
    let primary = rotate(&dir, NAMES).expect("primary start");
    let mut first = rotate(&dir, NAMES).expect("instance start");
    first.file.write_all(b"first logger\n").expect("write first");
    let error = rotate(&dir, NAMES).expect_err("a second logger cannot take the held instance log");
    assert_eq!(error.kind(), std::io::ErrorKind::WouldBlock);
    let next = AppLogger::new(NAMES, Filter::parse("info"), false);
    next.sink.lock().expect("sink").write("pending record\n");
    assert!(next.attach_dir(&dir).is_err(), "attaching reports file logging unavailable");
    assert_eq!(next.log_paths().current, None);
    let sink = next.sink.lock().expect("sink");
    assert!(sink.file.is_none() && sink.pending.is_empty() && sink.capped, "the logger switches to stderr only");
    drop(sink);
    assert_eq!(read(&first.path), "first logger\n", "the held file is not truncated or written");
    assert!(
        !std::fs::read_dir(&dir).expect("list").flatten().any(|e| e.file_name().to_str().is_some_and(|n| NAMES.is_retired_log(n))),
        "a held instance log is not archived"
    );
    drop((primary, first, next));
    let _ = std::fs::remove_dir_all(&dir);
}

// Reattaching a held instance log keeps the logger writing to it and reporting its path.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn reattaching_an_instance_log_keeps_writing_to_it() {
    use log::Log;
    let dir = temp_dir("reattach-instance");
    let primary = rotate(&dir, NAMES).expect("primary start");
    let logger = AppLogger::new(NAMES, Filter::parse("info"), false);
    let path = logger.attach_dir(&dir).expect("attach");
    assert!(logger.attach_dir(&dir).is_err(), "the second attach reports the held log");
    assert_eq!(logger.log_paths().current.as_deref(), Some(path.as_path()));
    let respelled = dir.join("..").join(dir.file_name().expect("name"));
    assert!(logger.attach_dir(&respelled).is_err(), "another spelling of the directory reports the held log");
    assert_eq!(logger.log_paths().current.as_deref(), Some(path.as_path()));
    logger.log(&log::Record::builder().level(log::Level::Info).target("photocraft").args(format_args!("after reattach")).build());
    assert!(read(&path).ends_with("photocraft: after reattach\n"), "records still reach the file");
    drop((primary, logger));
    let _ = std::fs::remove_dir_all(&dir);
}

// Failing to attach a held instance log elsewhere ends file logging and clears the current path.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_held_instance_log_elsewhere_ends_file_logging() {
    let (one, two) = (temp_dir("held-elsewhere-a"), temp_dir("held-elsewhere-b"));
    let primaries = (rotate(&one, NAMES).expect("primary one"), rotate(&two, NAMES).expect("primary two"));
    let other = rotate(&two, NAMES).expect("instance two");
    let logger = AppLogger::new(NAMES, Filter::parse("info"), false);
    let path = logger.attach_dir(&one).expect("attach one");
    assert_eq!(logger.log_paths().current, Some(path));
    assert!(logger.attach_dir(&two).is_err(), "the other directory's instance log is held");
    assert_eq!(logger.log_paths().current, None);
    let sink = logger.sink.lock().expect("sink");
    assert!(sink.file.is_none() && sink.capped, "the logger switches to stderr only");
    drop(sink);
    // The failed attach releases the first directory's instance lock, so attaching that
    // directory again writes records there.
    use log::Log;
    let again = logger.attach_dir(&one).expect("attach one again");
    logger.log(&log::Record::builder().level(log::Level::Info).target("photocraft").args(format_args!("back in one")).build());
    assert!(read(&again).ends_with("photocraft: back in one\n"), "records reach the first directory's file again");
    // A later attach to a usable directory writes records again.
    let three = temp_dir("held-elsewhere-c");
    let path = logger.attach_dir(&three).expect("attach three");
    logger.log(&log::Record::builder().level(log::Level::Info).target("photocraft").args(format_args!("after retry")).build());
    assert!(read(&path).ends_with("photocraft: after retry\n"), "records reach the new file");
    drop((primaries, other, logger));
    for dir in [one, two, three] {
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// A sink reports that it did not install a file that is already capped.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn attaching_a_capped_file_reports_it() {
    let dir = temp_dir("attach-capped");
    std::fs::create_dir_all(&dir).expect("dir");
    let path = dir.join("photocraft-1.log");
    std::fs::write(&path, cap_note(32)).expect("write");
    let mut sink = Sink::new(32);
    assert!(!sink.attach(File::options().read(true).append(true).open(&path).expect("open")), "a capped file is not installed");
    std::fs::write(&path, "short\n").expect("write");
    let mut sink = Sink::new(32);
    assert!(sink.attach(File::options().read(true).append(true).open(&path).expect("open")), "a file with room is installed");
    let _ = std::fs::remove_dir_all(&dir);
}

// A read-only instance log moved aside still gets the current modification time.
#[cfg(unix)]
#[test]
fn a_read_only_log_moved_aside_is_dated_now() {
    use std::os::unix::fs::PermissionsExt;
    let dir = temp_dir("read-only-archive");
    std::fs::create_dir_all(&dir).expect("dir");
    let path = dir.join(NAMES.instance_log(1));
    std::fs::write(&path, "earlier run\n").expect("write");
    File::options().write(true).open(&path).expect("open").set_modified(SystemTime::UNIX_EPOCH).expect("age");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444)).expect("read only");
    if File::options().write(true).open(&path).is_ok() {
        // This process bypasses file modes (root), so the read-only case cannot be made here.
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }
    let archived = retire_instance_log(&dir, NAMES, 1, &path).expect("retire").expect("archived");
    let modified = std::fs::metadata(&archived).expect("metadata").modified().expect("modified");
    assert!(modified > SystemTime::UNIX_EPOCH, "the archive is dated now");
    let _ = std::fs::remove_dir_all(&dir);
}

// An earlier run's log that a start can only append to is full when it ends with the cap note,
// or when this run's first record would take it past the cap, with or without a note.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_full_append_fallback_reports_file_logging_unavailable() {
    let dir = temp_dir("capped-fallback");
    std::fs::create_dir_all(&dir).expect("dir");
    let path = dir.join("photocraft-1.log");
    let check = |text: &str, pending: Option<&str>| {
        std::fs::write(&path, text).expect("write");
        let file = File::options().read(true).append(true).open(&path).expect("open");
        let mut sink = Sink::new(32);
        if let Some(line) = pending {
            sink.write(line);
        }
        fallback_is_full(&file, u64::try_from(text.len()).expect("len"), &sink)
    };
    assert!(check(&cap_note(32), Some("x\n")), "a capped file is full");
    assert!(check("0123456789012345678901234567890\n", Some("pending record\n")), "no room for the first record and no note");
    assert!(check("01234567890123456789012345678901", None), "no room for any record");
    assert!(!check("short\n", Some("pending record\n")), "a file with room takes the records");
    let _ = std::fs::remove_dir_all(&dir);
}

// A temporary copy left by a run that stopped during the copy fallback does not block the next
// copy to the same archive name.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_leftover_temporary_copy_does_not_block_archiving() {
    let dir = temp_dir("leftover-tmp");
    std::fs::create_dir_all(&dir).expect("dir");
    let source = dir.join("photocraft-1.log");
    let free = dir.join("photocraft-1.1.log");
    std::fs::write(&source, "earlier run\n").expect("write source");
    std::fs::write(free.with_extension("log.tmp"), "partial").expect("leftover");
    copy_aside(&source, &free).expect("copy past the leftover temporary file");
    assert_eq!(read(&free), "earlier run\n");
    assert!(!free.with_extension("log.tmp").exists(), "the temporary file is gone");
    let _ = std::fs::remove_dir_all(&dir);
}

// A file appended to counts the bytes it already holds toward the size cap.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_appended_file_counts_its_bytes_toward_the_cap() {
    let dir = temp_dir("append-cap");
    std::fs::create_dir_all(&dir).expect("dir");
    let path = dir.join("photocraft-1.log");
    std::fs::write(&path, "12345678\n").expect("write");
    let mut sink = Sink::new(16);
    sink.attach(File::options().append(true).open(&path).expect("open"));
    sink.write("abcdefghij\n");
    assert_eq!(read(&path), "12345678\nlog file reached 16 bytes; later records go to standard error only\n");
    drop(sink);
    let _ = std::fs::remove_dir_all(&dir);
}

// A file capped by an earlier run gets no second cap note when a restart attaches it again, even
// when one oversized line capped it well below the size cap; a file below the cap still appends.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_capped_file_stays_capped_after_a_restart() {
    let dir = temp_dir("restart-capped");
    std::fs::create_dir_all(&dir).expect("dir");
    let open = |path: &Path| File::options().create(true).read(true).append(true).open(path).expect("open");
    let note = "log file reached 16 bytes; later records go to standard error only\n";

    let full = dir.join("photocraft-1.log");
    let mut first = Sink::new(16);
    first.attach(open(&full));
    first.write("12345678\n");
    first.write("abcdefghij\n");
    drop(first);
    let capped = read(&full);
    assert_eq!(capped, format!("12345678\n{note}"));
    for _ in 0..3 {
        let mut again = Sink::new(16);
        again.write("kept before attaching\n");
        again.attach(open(&full));
        again.write("x\n");
        drop(again);
    }
    assert_eq!(read(&full), capped, "one cap note and no growth");

    let oversized = dir.join("photocraft-2.log");
    let mut first = Sink::new(16);
    first.attach(open(&oversized));
    first.write("a line far longer than the cap\n");
    drop(first);
    assert_eq!(read(&oversized), note, "capped at 0 bytes of records");
    let mut again = Sink::new(16);
    again.attach(open(&oversized));
    again.write("x\n");
    drop(again);
    assert_eq!(read(&oversized), note);

    let below = dir.join("photocraft-3.log");
    std::fs::write(&below, "1234\n").expect("write");
    let mut again = Sink::new(16);
    again.attach(open(&below));
    again.write("5678\n");
    drop(again);
    assert_eq!(read(&below), "1234\n5678\n");

    // A write-only handle at the end of the file keeps its position through the check.
    let write_only = dir.join("photocraft-4.log");
    let earlier = format!("{}\n", "1".repeat(99));
    std::fs::write(&write_only, &earlier).expect("write");
    let mut file = File::options().write(true).open(&write_only).expect("open");
    std::io::Seek::seek(&mut file, std::io::SeekFrom::End(0)).expect("seek");
    let mut again = Sink::new(1000);
    again.attach(file);
    again.write("5678\n");
    drop(again);
    assert_eq!(read(&write_only), format!("{earlier}5678\n"));

    // A capped file past the cap stays unchanged through a write-only reopen.
    for _ in 0..2 {
        let mut again = Sink::new(16);
        again.attach(File::options().append(true).open(&full).expect("open"));
        again.write("x\n");
        drop(again);
    }
    assert_eq!(read(&full), capped);

    // A file past the cap but shorter than the cap note stays unchanged through a write-only
    // reopen.
    let short = dir.join("photocraft-6.log");
    let short_text = format!("{}\n", "2".repeat(19));
    std::fs::write(&short, &short_text).expect("write");
    let mut again = Sink::new(16);
    again.write("kept before attaching\n");
    again.attach(File::options().append(true).open(&short).expect("open"));
    again.write("x\n");
    drop(again);
    assert_eq!(read(&short), short_text);

    // One oversized first record caps a file well below a larger cap; a restart adds nothing.
    let below_cap = dir.join("photocraft-7.log");
    let big_note = "log file reached 1000 bytes; later records go to standard error only\n";
    let mut first = Sink::new(1000);
    first.attach(open(&below_cap));
    first.write(&format!("{}\n", "y".repeat(1200)));
    drop(first);
    assert_eq!(read(&below_cap), big_note);
    assert!(big_note.len() < 1000);
    let mut again = Sink::new(1000);
    again.write("kept before attaching\n");
    again.attach(open(&below_cap));
    again.write("x\n");
    drop(again);
    assert_eq!(read(&below_cap), big_note);

    // A readable file past the cap without a note gets one note, and no more after a restart.
    let unnoted = dir.join("photocraft-5.log");
    std::fs::write(&unnoted, &earlier).expect("write");
    for _ in 0..2 {
        let mut again = Sink::new(16);
        again.attach(open(&unnoted));
        again.write("x\n");
        drop(again);
    }
    assert_eq!(read(&unnoted), format!("{earlier}{note}"));
    let _ = std::fs::remove_dir_all(&dir);
}

// A restart that fails to start the replacement takes the owner lock back, so the next start
// writes its own pid log and leaves this run's live log in place.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_failed_restart_takes_the_log_back() {
    let dir = temp_dir("take-back");
    let first = AppLogger::new(NAMES, Filter::parse("info"), false);
    assert_eq!(first.attach_dir(&dir).expect("attach"), dir.join(NAMES.file()));
    first.hand_over();
    assert!(first.take_back(), "nobody else holds the lock");
    assert!(!dir.join(NAMES.writer_lock(0)).exists(), "the owner lock is enough again");
    let next = rotate(&dir, NAMES).expect("next start");
    assert_eq!(next.path, dir.join(format!("photocraft-{}.log", std::process::id())));
    assert!(!dir.join("photocraft.1.log").exists(), "the live log was not rotated away");
    drop((first, next));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Runs `call` on `logger` while another instance lists the logs in `dir` and looks at the lock file `probed`, a look that
/// takes that lock. The look ends once `call` waits for it or has returned.
#[cfg(not(target_arch = "wasm32"))]
fn during_a_look<T: Send>(logger: &AppLogger, dir: &Path, probed: &str, call: impl FnOnce(&AppLogger) -> T + Send) -> T {
    use craft_testkit::deadline::{Signal, wait_until};
    let listing = rotation_lock(dir).expect("the listing takes the rotation lock");
    let look = HeldFile(craft_atomic::open_lock_file(&dir.join(probed)).expect("open the lock"));
    assert!(try_hold(&look.0).expect("lock it"), "nobody holds the lock");
    std::thread::scope(|scope| {
        let caller = scope.spawn(|| call(logger));
        let again = Signal::new();
        wait_until(std::time::Duration::from_secs(60), "the call to wait or to return", &again, || {
            again.raise();
            std::thread::yield_now();
            // The call takes `attaching` before it waits for the listing.
            caller.is_finished() || logger.attaching.try_lock().is_err()
        });
        drop(look);
        drop(listing);
        caller.join().expect("the call returns")
    })
}

// A look at the owner lock by an instance that lists the logs is not a replacement that took it.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_log_is_taken_back_while_another_instance_lists_the_logs() {
    let dir = temp_dir("take-back-look");
    let first = AppLogger::new(NAMES, Filter::parse("info"), false);
    let path = first.attach_dir(&dir).expect("attach");
    first.hand_over();
    assert!(during_a_look(&first, &dir, &NAMES.owner_lock(), AppLogger::take_back), "no instance took the lock");
    assert_eq!(first.log_paths(), LogPaths { current: Some(path), earlier: Vec::new() });
    drop(first);
    let _ = std::fs::remove_dir_all(&dir);
}

// A look at the writer lock does not keep a run that hands its log over from marking it as still written.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_log_handed_over_while_another_instance_lists_the_logs_is_no_earlier_one() {
    let dir = temp_dir("hand-over-look");
    let first = AppLogger::new(NAMES, Filter::parse("info"), false);
    first.attach_dir(&dir).expect("attach");
    during_a_look(&first, &dir, &NAMES.writer_lock(0), AppLogger::hand_over);
    let next = AppLogger::new(NAMES, Filter::parse("info"), false);
    let path = next.attach_dir(&dir).expect("attach the next run");
    assert_eq!(path, dir.join(NAMES.file()));
    assert_eq!(next.log_paths(), LogPaths { current: Some(path), earlier: Vec::new() }, "the first run goes on");
    drop((first, next));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_poisoned_sink_still_logs() {
    use log::Log;
    let dir = temp_dir("poison");
    let logger = std::sync::Arc::new(AppLogger::new(NAMES, Filter::parse("info"), false));
    let l = std::sync::Arc::clone(&logger);
    let _ = std::thread::spawn(move || {
        let _guard = l.sink.lock().expect("lock");
        panic!("poison the sink");
    })
    .join();
    assert!(logger.sink.is_poisoned());
    let path = logger.attach_dir(&dir).expect("attach");
    logger.log(&log::Record::builder().level(log::Level::Warn).target("photocraft").args(format_args!("after the poison")).build());
    assert!(read(&path).contains("photocraft: after the poison"));
    let _ = std::fs::remove_dir_all(&dir);
}
