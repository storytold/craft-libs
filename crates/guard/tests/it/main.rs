//! Runs small children against small limits. The largest child takes 250 MB.

#[cfg(test)]
mod tests {
    use std::process::Command;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use sidecraft_guard::{End, Limits, Machine, run, work};

    const MB: u64 = 1_000_000;

    fn plenty() -> Option<Machine> {
        Some(Machine { total: 32_000 * MB, free: 16_000 * MB })
    }

    fn little() -> Option<Machine> {
        Some(Machine { total: 32_000 * MB, free: 3_000 * MB })
    }

    fn limits() -> Limits {
        let time = Duration::from_secs(30);
        Limits { time, quiet: time, process: 150 * MB, device: 7, computer: 1_000 * MB, machine: plenty }
    }

    #[test]
    fn a_worker_gets_its_input_and_gives_records() {
        let input: Vec<u8> = (0..100_000u32).map(|n| (n % 251) as u8).collect();
        let (sent, mut kinds, mut back) = (input.clone(), Vec::new(), Vec::new());
        let end = work(
            Command::new(env!("CARGO_BIN_EXE_guard-probe")).arg("echo"),
            &limits(),
            &AtomicBool::new(false),
            Box::new(move |to| to.write_all(&sent)),
            |record| {
                kinds.push(record.kind);
                back.extend(record.bytes);
            },
        );
        assert_eq!(end.unwrap(), End::Exit(Some(0)));
        assert_eq!(kinds, [1, 2]);
        assert!(back == input);
    }

    #[test]
    fn a_child_ends_when_it_is_stopped() {
        let stop = AtomicBool::new(true);
        let mut command = Command::new(env!("CARGO_BIN_EXE_guard-probe"));
        let end = work(command.arg("wait"), &limits(), &stop, Box::new(|_| Ok(())), |_| {}).unwrap();
        assert_eq!(end, End::Stopped);
        assert_eq!(end.reason(&limits()), None);
    }

    #[test]
    fn a_child_that_gives_nothing_ends() {
        let limits = Limits { quiet: Duration::from_secs(1), ..limits() };
        let (end, _) = probe("wait", &limits);
        assert_eq!(end, End::Quiet);
        assert_eq!(end.reason(&limits).unwrap(), "it did not move on for 1 s");
    }

    fn probe(mode: &str, limits: &Limits) -> (End, Vec<String>) {
        let mut lines = Vec::new();
        let mut command = Command::new(env!("CARGO_BIN_EXE_guard-probe"));
        let end = run(command.arg(mode), limits, |line| {
            if lines.len() < 1000 {
                lines.push(line.to_owned());
            }
        });
        (end.unwrap(), lines)
    }

    /// `grow-alone` leaves the watching to the parent, and `grow` watches itself too.
    #[test]
    fn a_child_that_grows_is_ended() {
        for mode in ["grow-alone", "grow"] {
            let (end, lines) = probe(mode, &limits());
            // on Windows the job object can refuse the memory first, and the child fails by itself
            let refused = cfg!(windows) && matches!(end, End::Exit(code) if code != Some(0));
            assert!(matches!(end, End::TooBig(_)) || refused, "{mode}: {end:?}");
            assert!(lines.is_empty(), "{lines:?}");
        }
    }

    #[test]
    fn a_child_within_its_limits_ends_by_itself() {
        let (end, lines) = probe("watched", &limits());
        assert_eq!(end, End::Exit(Some(0)));
        assert_eq!(lines, ["watched 7"]);
    }

    #[test]
    fn a_child_ends_when_the_computer_has_little_memory() {
        let (end, _) = probe("wait", &Limits { machine: little, ..limits() });
        assert_eq!(end, End::LittleFree(3_000 * MB));
    }

    /// The first look sees 16 GB of free memory, and each later one 14 GB.
    fn dropping() -> Option<Machine> {
        static LOOKED: AtomicBool = AtomicBool::new(false);
        let free = if LOOKED.swap(true, Ordering::Relaxed) { 14_000 * MB } else { 16_000 * MB };
        Some(Machine { total: 32_000 * MB, free })
    }

    #[test]
    fn a_child_ends_when_free_memory_drops() {
        let limits = Limits { machine: dropping, ..limits() };
        let (end, _) = probe("wait", &limits);
        assert_eq!(end, End::Dropped(2_000 * MB));
        assert_eq!(end.reason(&limits).unwrap(), "the computer's free memory dropped by 2.0 GB");
    }

    #[test]
    fn a_child_ends_after_its_time() {
        for mode in ["wait", "chatter"] {
            let (end, _) = probe(mode, &Limits { time: Duration::from_secs(1), ..limits() });
            assert_eq!(end, End::TimeUp, "{mode}");
        }
    }
}
