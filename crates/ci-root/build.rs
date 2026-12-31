//! Does nothing: Cargo builds the build-dependencies only for a package with a build script.
//!
//! Each build-dependency of the manifest has its line here, so that cargo counts it as used.

#[cfg(feature = "x-fastrand-2")]
use x_fastrand_2 as _;
#[cfg(feature = "x-serde-1")]
use x_serde_1 as _;
#[cfg(feature = "x-serde-core-1")]
use x_serde_core_1 as _;
#[cfg(feature = "x-syn-2")]
use x_syn_2 as _;

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
}
