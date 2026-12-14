//! The audio widgets: level meters, faders, pan controls, the mixer strip, the response plot, the load history, the pad
//! grid, the clip launcher, the step lane, the piano keys and the piano roll.

pub mod controls;
pub mod launcher;
pub mod load;
pub mod meter;
pub mod mixer;
pub mod pads;
pub mod panner;
pub mod piano_keys;
pub mod piano_roll;
pub mod response;
pub mod step_lane;

/// Runs `build`, a container's builder chain, in a frame of its own and returns the finished container. Each builder
/// call returns a new copy of the container (about 1.6 KB); built in the statement that shows it, those copies stay in
/// the caller's frame while the nested body runs, under every level below. Built here, only the finished value is.
#[inline(never)]
pub(crate) fn built_apart<T>(build: impl FnOnce() -> T) -> T {
    build()
}
