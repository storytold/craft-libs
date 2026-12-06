//! Compile a pinned integration in its editor's own module scope.
//! The editor keeps its normal privacy, feature flags, and native command dispatch.
include!(concat!(env!("OUT_DIR"), "/bindings.rs"));
