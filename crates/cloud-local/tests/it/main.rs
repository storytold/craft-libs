use std::time::Duration;

mod backend;
mod confinement_regressions;
mod save_path_regressions;

/// How long each module's `settle` sleeps between two pumps of the window.
const PUMP_PAUSE: Duration = Duration::from_millis(2);

/// How many pumps `settle` makes before it fails the test because the backend's worker thread
/// never answered. Each pump sleeps at least [`PUMP_PAUSE`], so the test waits at least a minute
/// before it fails, and a slow runner only makes that wait longer.
const PUMP_ROUNDS: u32 = 30_000;
