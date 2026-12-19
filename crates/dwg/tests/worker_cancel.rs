//! A cancellable conversion in a real worker. The worker setting is process-wide and the worker is
//! a copy of this test program, so there is no test harness: `main` turns the copy into a worker
//! first, then runs the cases one after another. It lists itself as one test for nextest.

#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
mod cases {
    use std::cell::{Cell, RefCell};
    use std::process::Command;
    use std::time::{Duration, Instant};

    use craft_dwg::{DecodeError, DecodeProgress, DecodeStage, Limits, decode, decode_with_cancel, encode_as};

    const MINIMAL_DXF: &str = "  0\nSECTION\n  2\nHEADER\n  9\n$ACADVER\n  1\nAC1032\n  0\nENDSEC\n  0\nEOF\n";

    /// Whether a process with this id is running, asked of the system the portable way.
    fn running(pid: u32) -> bool {
        if cfg!(windows) {
            let out = Command::new("tasklist").args(["/FI", &format!("PID eq {pid}"), "/NH"]).output().expect("tasklist runs");
            String::from_utf8_lossy(&out.stdout).split_whitespace().any(|w| w == pid.to_string())
        } else {
            Command::new("kill").args(["-0", &pid.to_string()]).output().expect("kill runs").status.success()
        }
    }

    fn a_dwg() -> Vec<u8> {
        encode_as(MINIMAL_DXF.as_bytes(), "AC1032").expect("the bridge writes a small DWG")
    }

    fn cancel_before_the_call_starts_no_worker() {
        let dwg = a_dwg();
        let pid = craft_dwg::last_worker_pid_for_test();
        let r = decode_with_cancel(&dwg, Limits::DEFAULT, &|| true, &mut |_| panic!("nothing is reported"));
        assert_eq!(r.unwrap_err(), DecodeError::Cancelled);
        assert_eq!(craft_dwg::last_worker_pid_for_test(), pid, "no worker was started for it");
    }

    fn cancel_kills_a_stalled_worker() {
        let seen = RefCell::new(Vec::new());
        let stop = Cell::new(false);
        let start = Instant::now();
        let r = craft_dwg::stall_worker_for_test(&|| stop.get(), &mut |p| {
            seen.borrow_mut().push(p);
            // From the worker's own first report on, not from the start of the call.
            stop.set(p.stage != DecodeStage::Starting);
        });
        assert_eq!(r.unwrap_err(), DecodeError::Cancelled);
        assert!(start.elapsed() < Duration::from_secs(20), "returned long before the worker's timeout"); // time-bound: allow(a prompt cancel is what is tested: the stalled worker never ends, so the bound is 20 s against a 30-minute timeout)
        assert!(!seen.borrow().is_empty(), "the worker's first report arrived before the cancel");
        let pid = craft_dwg::last_worker_pid_for_test().expect("a worker was started");
        assert!(!running(pid), "worker {pid} is gone");
        // The next file gets a new worker.
        assert!(decode(&a_dwg(), Limits::DEFAULT).is_ok());
    }

    fn a_callback_that_panics_does_not_leave_the_worker_running() {
        let start = Instant::now();
        let panicked = std::panic::catch_unwind(|| {
            let _ = craft_dwg::stall_worker_for_test(&|| false, &mut |p| {
                if p.stage != DecodeStage::Starting {
                    panic!("the sink gave up")
                }
            });
        });
        assert!(panicked.is_err(), "the panic is not swallowed");
        assert!(start.elapsed() < Duration::from_secs(20), "it did not wait for the stalled worker"); // time-bound: allow(the stalled worker never ends: a call that waited for it would end at the 30-minute timeout)
        let pid = craft_dwg::last_worker_pid_for_test().expect("a worker was started");
        assert!(!running(pid), "worker {pid} is gone");
    }

    fn progress_never_goes_back_and_ends_at_the_end() {
        let dwg = a_dwg();
        let reports = RefCell::new(Vec::<DecodeProgress>::new());
        let (dxf, notes) = decode_with_cancel(&dwg, Limits::DEFAULT, &|| false, &mut |p| reports.borrow_mut().push(p)).expect("decodes");
        let reports = reports.into_inner();
        assert!(reports.windows(2).all(|w| w[0].stage <= w[1].stage), "{reports:?}");
        let milles: Vec<u16> = reports.iter().filter_map(|p| p.per_mille).collect();
        assert!(milles.windows(2).all(|w| w[0] <= w[1]) && milles.iter().all(|&m| m <= 1000), "{milles:?}");
        assert!(reports.iter().all(|p| (p.stage == DecodeStage::Reading) == p.per_mille.is_some()), "{reports:?}");
        assert_eq!(reports.first().map(|p| p.stage), Some(DecodeStage::Starting), "the first report is the start: {reports:?}");
        assert_eq!(reports.last().map(|p| p.stage), Some(DecodeStage::Writing), "{reports:?}");
        // What it returns is what the plain call returns.
        assert_eq!((dxf, notes), decode(&dwg, Limits::DEFAULT).expect("decodes"));
    }

    fn a_cancel_after_the_last_stage_still_returns_no_drawing() {
        let ended = Cell::new(false);
        let r = decode_with_cancel(&a_dwg(), Limits::DEFAULT, &|| ended.get(), &mut |p| ended.set(p.stage == DecodeStage::Writing));
        assert_eq!(r.unwrap_err(), DecodeError::Cancelled, "no drawing comes back after the caller said stop");
    }

    fn a_failure_is_still_a_failure() {
        let e = decode_with_cancel(b"AC1032 not a drawing", Limits::DEFAULT, &|| false, &mut |_| {}).unwrap_err();
        assert!(matches!(e, DecodeError::Failed(_)), "{e:?}");
    }

    pub fn run() {
        craft_dwg::use_own_worker();
        let cases: [(&str, fn()); 6] = [
            ("a_callback_that_panics_does_not_leave_the_worker_running", a_callback_that_panics_does_not_leave_the_worker_running),
            ("cancel_before_the_call_starts_no_worker", cancel_before_the_call_starts_no_worker),
            ("cancel_kills_a_stalled_worker", cancel_kills_a_stalled_worker),
            ("progress_never_goes_back_and_ends_at_the_end", progress_never_goes_back_and_ends_at_the_end),
            ("a_cancel_after_the_last_stage_still_returns_no_drawing", a_cancel_after_the_last_stage_still_returns_no_drawing),
            ("a_failure_is_still_a_failure", a_failure_is_still_a_failure),
        ];
        let mut failed = 0;
        for (name, case) in cases {
            let ok = std::panic::catch_unwind(case).is_ok();
            println!("test {name} ... {}", if ok { "ok" } else { "FAILED" });
            failed += usize::from(!ok);
        }
        println!("\ntest result: {}. {} passed; {failed} failed", if failed == 0 { "ok" } else { "FAILED" }, cases.len() - failed);
        if failed > 0 {
            std::process::exit(1);
        }
    }
}

fn main() {
    #[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
    {
        if let Some(code) = craft_dwg::serve_if_asked() {
            std::process::exit(code);
        }
        // nextest lists a custom harness with `--list --format terse` (and again with `--ignored`) and runs
        // a test as `<name> --exact`; this binary is one test, the cases in order (they share the
        // process-wide worker setting).
        let args: Vec<String> = std::env::args().skip(1).collect();
        if args.iter().any(|a| a == "--list") {
            if !args.iter().any(|a| a == "--ignored") {
                println!("worker_cancel: test");
            }
            return;
        }
        cases::run();
    }
}
