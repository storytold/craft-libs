//! A child for the guard's tests. It never takes more than 250 MB, and never runs longer than a minute.
//!
//! `guard-probe grow` takes 250 MB and waits, `guard-probe wait` does nothing, `guard-probe watched` says
//! whether it has limits, `guard-probe chatter` prints without a pause, and `guard-probe echo` gives its
//! input of 100,000 bytes back in two records. `guard-probe cut-off` gives a good record and a cut-off
//! record. It does nothing on a system without processes.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

fn main() {
    #[cfg(any(unix, windows))]
    probe::main();
}

#[cfg(any(unix, windows))]
mod probe {
    use std::io::{self, Write as _};
    use std::time::{Duration, Instant};

    use craft_guard::Worker;

    const STEP: usize = 10_000_000;
    const STEPS: usize = 25;
    const LONGEST: Duration = Duration::from_secs(60);

    pub fn main() {
        let mode = std::env::args_os().nth(1).and_then(|mode| mode.into_string().ok()).unwrap_or_default();
        if mode == "echo" {
            let mut input = vec![0u8; 100_000];
            let entered = Worker::enter_with(|from| from.read_exact(&mut input));
            for (kind, half) in (1..).zip(input.chunks(50_000)) {
                let _ = entered.map(|(worker, ())| worker.give(kind, half));
            }
            return;
        }
        // `grow-alone` leaves the watching to the parent
        let worker = if mode == "grow-alone" { None } else { Worker::enter() };
        let start = Instant::now();
        match mode.as_str() {
            "grow" | "grow-alone" => {
                let mut held: Vec<Vec<u8>> = Vec::new();
                for _ in 0..STEPS {
                    held.push(vec![1; STEP]);
                }
                // it stays over the limit of the tests until it is ended
                std::thread::sleep(LONGEST);
                println!("holds {} blocks", held.len());
            }
            "wait" => std::thread::sleep(LONGEST),
            "cut-off" => {
                if let Some(worker) = worker
                    && worker.give(1, b"good").is_ok()
                {
                    let mut out = io::stdout().lock();
                    let _ = out.write_all(&[2, 3, 0, 0, 0, b'a']).and_then(|()| out.flush());
                }
            }
            "chatter" => {
                while start.elapsed() < LONGEST {
                    println!("still here");
                }
            }
            _ => println!("watched {}", worker.map_or(0, |w| w.device_bytes())),
        }
    }
}
