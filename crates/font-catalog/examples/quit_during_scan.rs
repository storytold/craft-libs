//! Counts how a process ends that quits while the installed fonts are scanned. Each run is a process of its own.
//!
//! ```text
//! cargo run --release -p craft-font-catalog --example quit_during_scan -- 2000
//! ```
//!
//! The number is how often each row runs, 100 without it. A run quits after 0 to 1500 ms, a little later each time.
//!
//! - `idle`: no scan.
//! - `scan`: a scan on a background thread, which still runs when `main` returns.
//! - `stop`: the same scan, with `app::stop` before `main` returns.
//!
//! The program prints each row's exit statuses with their counts. A run of `stop` in which `app::stop` reached its limit
//! exits with code 93, and its status is listed after `limit reached`.

use std::collections::BTreeMap;
use std::io::{Error, ErrorKind};
use std::process::{Command, ExitCode};
use std::time::Duration;

use craft_font_catalog::{Catalog, app};

const ROWS: [&str; 3] = ["idle", "scan", "stop"];
/// The latest a run quits after its start, in milliseconds.
const LATEST: u64 = 1500;
/// The exit code of a run in which `app::stop` reached its limit. A panic exits with 101, and an abort can exit with 3 on
/// Windows.
const LIMIT_REACHED: u8 = 93;

fn main() -> std::io::Result<ExitCode> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let number = |text: &String| text.parse::<u64>().map_err(|error| Error::new(ErrorKind::InvalidInput, format!("{text}: {error}")));
    match args.as_slice() {
        [row, delay] if ROWS.contains(&row.as_str()) => Ok(run(row, Duration::from_millis(number(delay)?))),
        [] => count(100),
        [runs] => count(number(runs)?),
        _ => Err(Error::new(ErrorKind::InvalidInput, "give the number of runs, or a row (idle, scan or stop) and a delay in milliseconds")),
    }
}

/// What one process does.
fn run(row: &str, delay: Duration) -> ExitCode {
    if row != "idle" {
        Catalog::global().scan_in_background();
    }
    std::thread::sleep(delay);
    if row == "stop" && !app::stop() { ExitCode::from(LIMIT_REACHED) } else { ExitCode::SUCCESS }
}

/// Runs each row `runs` times and prints how the processes ended.
fn count(runs: u64) -> std::io::Result<ExitCode> {
    let program = std::env::current_exe()?;
    for row in ROWS {
        let mut ends: BTreeMap<String, u64> = BTreeMap::new();
        for i in 0..runs {
            let delay = i * LATEST / runs.saturating_sub(1).max(1);
            let status = Command::new(&program).arg(row).arg(delay.to_string()).status()?;
            let limit_reached = row == "stop" && status.code() == Some(i32::from(LIMIT_REACHED));
            let end = if limit_reached { format!("limit reached, {status}") } else { status.to_string() };
            *ends.entry(end).or_default() += 1;
        }
        println!("{row}: {ends:?}");
    }
    Ok(ExitCode::SUCCESS)
}
